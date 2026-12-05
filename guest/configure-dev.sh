#!/bin/zsh
# Plan step 7 (development phase). Runs inside the guest as `admin`; started by
# provision-dev.sh on the host. Safe to re-run.
set -euo pipefail

HERE="${0:A:h}"
trap 'rm -f "$HERE/claude-token"' EXIT

[[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
[[ "$(id -un)" == admin ]] || { echo "Run as admin." >&2; exit 1; }
sudo -v

echo "== 1/4 managed settings, launcher and agent profile (root-owned)"
managed="/Library/Application Support/ClaudeCode"
sudo install -o root -g wheel -m 644 "$HERE/managed-settings.dev.json" "$managed/managed-settings.json"
sudo install -o root -g wheel -m 755 "$HERE/claude-safe" /usr/local/bin/claude-safe
sudo install -d -o root -g wheel -m 755 /Library/DevFence /Library/DevFence/profiles
sudo install -o root -g wheel -m 644 "$HERE/bank-claude.json" /Library/DevFence/profiles/bank-claude.json
sudo install -o root -g wheel -m 644 "$HERE/bank-dev.json" /Library/DevFence/profiles/bank-dev.json
sudo install -o root -g wheel -m 755 "$HERE/devfence-test" /usr/local/bin/devfence-test

echo "== gateway name (Softnet picks a new subnet at every start)"
sudo install -d -o root -g wheel -m 755 /usr/local/libexec
sudo install -o root -g wheel -m 755 "$HERE/devfence-gw-hosts" /usr/local/libexec/devfence-gw-hosts
sudo install -o root -g wheel -m 644 "$HERE/com.devfence.gw-hosts.plist" /Library/LaunchDaemons/com.devfence.gw-hosts.plist
sudo launchctl bootout system/com.devfence.gw-hosts 2>/dev/null || true
sudo launchctl bootstrap system /Library/LaunchDaemons/com.devfence.gw-hosts.plist
sleep 2; grep gateway.devfence /etc/hosts || echo "warning: gateway.devfence not set yet"

echo "== 2/4 folders for dev"
for d in .config .claude work Library/Developer/Xcode/DerivedData; do
  sudo -u dev -H mkdir -p "/Users/dev/$d"
done
sudo -u dev -H mkdir -p -m 700 /Users/dev/.config/devfence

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
(cd /Users/dev && sudo -u dev -H /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/bank-claude.json && /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/bank-dev.json)
ls -l "$managed/managed-settings.json" /usr/local/bin/claude-safe /Library/DevFence/profiles/
sudo ls -l /Users/dev/.config/devfence/
