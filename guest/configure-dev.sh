#!/bin/zsh
# Plan step 7 (development phase). Runs inside the guest as `admin`; started by
# provision-dev.sh on the host. Safe to re-run.
set -euo pipefail

HERE="${0:A:h}"
trap 'rm -f "$HERE/claude-token"' EXIT

[[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
[[ "$(id -un)" == admin ]] || { echo "Run as admin." >&2; exit 1; }
sudo -v

echo "== 1/4 devfence, policy, and what it renders: nono profiles and managed settings (root-owned)"
managed="/Library/Application Support/ClaudeCode"
policy=/Library/DevFence/policy/dev-baseline.yaml
sudo install -d -o root -g wheel -m 755 /usr/local/bin "$managed" /Library/DevFence /Library/DevFence/profiles /Library/DevFence/policy
sudo install -o root -g wheel -m 755 "$HERE/devfence" /usr/local/bin/devfence
sudo install -o root -g wheel -m 644 "$HERE/dev-baseline.yaml" "$policy"
# the development policy is not signed; a production policy cannot be used this way
render() { /usr/local/bin/devfence policy render --target "$1" --guest-home /Users/dev --no-verify-signature "$policy" > "$HERE/rendered"; sudo install -o root -g wheel -m 644 "$HERE/rendered" "$2"; rm -f "$HERE/rendered"; }
render nono-agent /Library/DevFence/profiles/nono-agent.json
render nono-test /Library/DevFence/profiles/nono-test.json
render claude "$managed/managed-settings.json"
# the names the gateway daemon points at the gateway: the hosts the policy allows
/usr/local/bin/devfence policy render --target gw --no-verify-signature "$policy" | /usr/bin/jq -r '.viaProxy[], .direct[].host' > "$HERE/rendered"
sudo install -o root -g wheel -m 644 "$HERE/rendered" /Library/DevFence/gateway-names
rm -f "$HERE/rendered"
sudo rm -f /Library/DevFence/profiles/company-claude.json /Library/DevFence/profiles/company-dev.json   # hand-written, before devfence
sudo install -o root -g wheel -m 755 "$HERE/claude-safe" /usr/local/bin/claude-safe
sudo install -o root -g wheel -m 755 "$HERE/devfence-test" /usr/local/bin/devfence-test
sudo install -o root -g wheel -m 755 "$HERE/devfence-sim" /usr/local/bin/devfence-sim
sudo install -o root -g wheel -m 755 "$HERE/devfence-sim-run" /usr/local/bin/devfence-sim-run

echo "== gateway name (Softnet picks a new subnet at every start)"
sudo install -d -o root -g wheel -m 755 /usr/local/libexec
sudo install -o root -g wheel -m 755 "$HERE/devfence-gw-hosts" /usr/local/libexec/devfence-gw-hosts
sudo install -o root -g wheel -m 644 "$HERE/com.devfence.gw-hosts.plist" /Library/LaunchDaemons/com.devfence.gw-hosts.plist
sudo launchctl bootout system/com.devfence.gw-hosts 2>/dev/null || true
sudo launchctl bootstrap system /Library/LaunchDaemons/com.devfence.gw-hosts.plist
# ends agent processes of dev that were not started under the sandbox (spec/watch.md)
sudo install -o root -g wheel -m 755 "$HERE/devfence-watch" /usr/local/libexec/devfence-watch
sudo install -o root -g wheel -m 644 "$HERE/com.devfence.watch.plist" /Library/LaunchDaemons/com.devfence.watch.plist
sudo launchctl bootout system/com.devfence.watch 2>/dev/null || true
sudo launchctl bootstrap system /Library/LaunchDaemons/com.devfence.watch.plist
sleep 2; grep gateway.devfence /etc/hosts || echo "warning: gateway.devfence not set yet"

echo "== 2/4 folders for dev"
for d in .config .claude work Library/Developer/Xcode/DerivedData; do
  sudo -u dev -H mkdir -p "/Users/dev/$d"
done
sudo -u dev -H mkdir -p -m 700 /Users/dev/.config/devfence
# devfence guard probes this folder; macOS only creates it at the first sign-in on the screen
sudo -u dev -H mkdir -p -m 700 /Users/dev/Library/Keychains

echo "== 3/4 development token (staged with --with-token; an installed one is kept)"
if [[ -s "$HERE/claude-token" ]]; then
  sudo install -o dev -g staff -m 600 "$HERE/claude-token" /Users/dev/.config/devfence/claude-token
else
  sudo test -s /Users/dev/.config/devfence/claude-token && echo "keeping the installed token" || echo "no token; run provision-dev.sh --with-token, or /login inside claude-safe"
fi

# Skip the first-run wizard; sign-in comes from the token (or /login).
sudo -u dev -H /bin/zsh -c '
  set -e; umask 077
  f=$HOME/.claude/.claude.json
  [[ -s $f ]] || print "{}" > $f
  t=$(mktemp)
  /usr/bin/jq ".hasCompletedOnboarding=true | .theme //= \"dark\"" $f > $t
  cat $t > $f; rm $t
'

echo "== 4/4 herdr: no Claude hook (it needs herdr's control socket, which the agent must not reach)"
(cd /Users/dev && sudo -u dev -H /opt/homebrew/bin/herdr integration uninstall claude 2>/dev/null) || true

echo "== result"
(cd /Users/dev && sudo -u dev -H /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/nono-agent.json && sudo -u dev -H /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/nono-test.json)
ls -l "$managed/managed-settings.json" /usr/local/bin/devfence /usr/local/bin/claude-safe /Library/DevFence/profiles/ /Library/DevFence/policy/
/usr/local/bin/devfence version
echo "== self-test (needs the gateway running on the host; as dev: devfence doctor --no-verify-signature $policy)"
(cd /Users/dev && sudo -u dev -H /usr/local/bin/devfence doctor --no-verify-signature "$policy") || echo "doctor reported a problem; see the report above"
sudo ls -l /Users/dev/.config/devfence/
