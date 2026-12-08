#!/bin/zsh
# FINAL product. Runs inside the guest as `admin` (the image build copies this folder in).
# Installs devfence, the signed policy and everything rendered from it. Safe to re-run.
#   zsh install.sh <policy name> [--image-build]
# With --image-build the guest has the build network, not the isolated one, and there is
# no gateway, so the self-test at the end only has to pass the checks that need no network.
# Expected next to this script:
#   devfence                      the binary
#   trusted-keys                  public keys the policy must be signed with
#   policy/<name>.yaml and .sig   the policy; its baseline and that .sig too, if it has one
#   claude-safe devfence-test devfence-sim devfence-sim-run devfence-doctor devfence-gw-hosts
#   com.devfence.gw-hosts.plist
#   devfence-watch com.devfence.watch.plist
#   ca.pem                        the CA bundle, when the policy names one
# Nothing here is rendered unless the signature checks pass.
set -euo pipefail
HERE="${0:A:h}"
name=${1:?usage: zsh install.sh <policy name> [--image-build]}
image_build=0
case "${2:-}" in
  "") ;;
  --image-build) image_build=1 ;;
  *) echo "usage: zsh install.sh <policy name> [--image-build]" >&2; exit 2 ;;
esac
[[ "$name" =~ '^[a-z][a-z0-9-]{0,62}$' ]] || { echo "bad policy name" >&2; exit 2; }
[[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
[[ "$(id -un)" == admin ]] || { echo "Run as admin." >&2; exit 1; }
for f in devfence trusted-keys "policy/$name.yaml" "policy/$name.yaml.sig" claude-safe devfence-test devfence-sim devfence-sim-run devfence-doctor devfence-gw-hosts com.devfence.gw-hosts.plist devfence-watch com.devfence.watch.plist; do
  [[ -s "$HERE/$f" ]] || { echo "missing $HERE/$f" >&2; exit 1; }
done
# sudo -v asks for a password even where sudo needs none, as in an image build
sudo -n true 2>/dev/null || sudo -v

managed="/Library/Application Support/ClaudeCode"
keys=/Library/DevFence/trusted-keys
policy="/Library/DevFence/policy/$name.yaml"
serials=/Library/DevFence/min-serials

echo "== 1/4 devfence, trusted keys and the signed policy (root-owned)"
sudo install -d -o root -g wheel -m 755 /usr/local/bin /usr/local/libexec "$managed" /Library/DevFence /Library/DevFence/profiles /Library/DevFence/policy
sudo install -o root -g wheel -m 755 "$HERE/devfence" /usr/local/bin/devfence
sudo install -o root -g wheel -m 644 "$HERE/trusted-keys" "$keys"
sudo rm -f /Library/DevFence/policy/*(N)
for f in "$HERE"/policy/*.yaml "$HERE"/policy/*.yaml.sig; do
  sudo install -o root -g wheel -m 644 "$f" "/Library/DevFence/policy/${f:t}"
done
# also refuses a policy older than one this guest has accepted (spec/policy.md, Rollback)
sudo /usr/local/bin/devfence policy accept --min-serials $serials --trusted-keys "$keys" "$policy"
# the launchers and devfence-doctor read the policy's name here and check the policy at every start
print -r -- "$name" > "$HERE/rendered"
sudo install -o root -g wheel -m 644 "$HERE/rendered" /Library/DevFence/policy-name
rm -f "$HERE/rendered"

echo "== 2/4 rendered from the policy: nono profiles, managed settings, gateway names"
render() {
  /usr/local/bin/devfence policy render --target "$1" --guest-home /Users/dev --trusted-keys "$keys" --min-serials $serials "$policy" > "$HERE/rendered"
  sudo install -o root -g wheel -m 644 "$HERE/rendered" "$2"
  rm -f "$HERE/rendered"
}
render nono-agent /Library/DevFence/profiles/nono-agent.json
render nono-test /Library/DevFence/profiles/nono-test.json
render claude "$managed/managed-settings.json"
# the CA bundle goes where the policy says Claude Code finds it
ca=$(/usr/bin/jq -r '.env.NODE_EXTRA_CA_CERTS // empty' "$managed/managed-settings.json")
if [[ -n "$ca" ]]; then
  [[ "$ca" == /Library/DevFence/* && -s "$HERE/ca.pem" ]] || { echo "the policy names the CA bundle $ca: it must be under /Library/DevFence, and ca.pem must be staged" >&2; exit 1; }
  sudo install -o root -g wheel -m 644 "$HERE/ca.pem" "$ca"
fi
/usr/local/bin/devfence policy render --target gw --trusted-keys "$keys" --min-serials $serials "$policy" | /usr/bin/jq -r '.viaProxy[], .direct[].host' > "$HERE/rendered"
sudo install -o root -g wheel -m 644 "$HERE/rendered" /Library/DevFence/gateway-names
rm -f "$HERE/rendered"
# only what the policy renders may be in the profile folder
for f in /Library/DevFence/profiles/*(N); do
  [[ "${f:t}" == nono-agent.json || "${f:t}" == nono-test.json ]] || sudo rm -f "$f"
done

echo "== 3/4 launchers and the gateway name daemon"
sudo install -o root -g wheel -m 755 "$HERE/claude-safe" /usr/local/bin/claude-safe
sudo install -o root -g wheel -m 755 "$HERE/devfence-test" /usr/local/bin/devfence-test
sudo install -o root -g wheel -m 755 "$HERE/devfence-sim" /usr/local/bin/devfence-sim
sudo install -o root -g wheel -m 755 "$HERE/devfence-sim-run" /usr/local/bin/devfence-sim-run
sudo install -o root -g wheel -m 755 "$HERE/devfence-doctor" /usr/local/bin/devfence-doctor
sudo install -o root -g wheel -m 755 "$HERE/devfence-gw-hosts" /usr/local/libexec/devfence-gw-hosts
sudo install -o root -g wheel -m 644 "$HERE/com.devfence.gw-hosts.plist" /Library/LaunchDaemons/com.devfence.gw-hosts.plist
sudo launchctl bootout system/com.devfence.gw-hosts 2>/dev/null || true
sudo launchctl bootstrap system /Library/LaunchDaemons/com.devfence.gw-hosts.plist
# ends agent processes of dev that were not started under the sandbox (spec/watch.md)
sudo install -o root -g wheel -m 755 "$HERE/devfence-watch" /usr/local/libexec/devfence-watch
sudo install -o root -g wheel -m 644 "$HERE/com.devfence.watch.plist" /Library/LaunchDaemons/com.devfence.watch.plist
sudo launchctl bootout system/com.devfence.watch 2>/dev/null || true
sudo launchctl bootstrap system /Library/LaunchDaemons/com.devfence.watch.plist
for d in .claude work Library/Developer/Xcode/DerivedData; do
  sudo -u dev -H mkdir -p "/Users/dev/$d"
done
# devfence guard probes this folder. macOS only creates it at the first sign-in on the
# screen, so a guest that is only reached over SSH would never have it.
sudo -u dev -H mkdir -p -m 700 /Users/dev/Library/Keychains
(cd /Users/dev && sudo -u dev -H /opt/homebrew/bin/herdr integration uninstall claude 2>/dev/null) || true

echo "== 4/4 self-test as dev (the gateway checks need the gateway running on the host)"
(cd /Users/dev && sudo -u dev -H /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/nono-agent.json && sudo -u dev -H /opt/homebrew/bin/nono profile validate /Library/DevFence/profiles/nono-test.json)
/usr/local/bin/devfence version
report=$(cd /Users/dev && sudo -u dev -H /usr/local/bin/devfence-doctor --timeout 1) || true
print -r -- "$report"
if (( image_build )); then
  failed=$(print -r -- "$report" | /usr/bin/jq -r '[.checks[] | select(.status == "fail" and (.id | IN("gateway-allows", "gateway-refuses", "direct-blocked", "dns-blocked") | not)) | .id] | join(" ")')
else
  failed=$(print -r -- "$report" | /usr/bin/jq -r '[.checks[] | select(.status == "fail") | .id] | join(" ")')
fi
[[ -n "$report" && -z "$failed" ]] || { echo "doctor failed: ${failed:-no report}" >&2; exit 1; }
