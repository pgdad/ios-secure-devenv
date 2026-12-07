#!/bin/zsh
# Run on the HOST in a terminal. Installs the host package for real, uses it, and removes
# it again (sudo for the install, the pf checks and the uninstall):
#   1. builds the package from the example production policies, signed with the test key,
#      for a scratch VM cloned from a final guest image
#   2. installs it; checks the installed files, the serial record and the root daemon
#   3. runs devfence-up as you, without sudo: the VM starts, the daemon loads the pf
#      anchor for the VM's bridge, the gateway starts
#   4. runs devfence-doctor in the guest: the boundary checks must pass
#   5. stops the VM: the daemon must flush the anchor
#   6. uninstalls; checks that nothing is left; puts back the anchor rules that were
#      loaded before the test (those of `just up`); deletes the scratch VM
# While the test runs, the anchor holds the scratch VM's rules and not those of a running
# ios-dev; Softnet still confines ios-dev, and its gateway is not touched.
# The gateway's log lines of the test are appended to ~/Library/Logs/DevFence/gateway.jsonl.
# Usage: zsh tools/host-install-test.sh --image <local VM> --password-file <file>
#   --image          a stopped final guest image, built by images/ with the example policy
#                    payments-ios-team signed by the test key
#   --password-file  a file holding that image's admin password
# It refuses to run when a host package is installed already.
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
VM=devfence-host-test
POLICY=payments-ios-team
GUEST_USER=admin
ANCHOR=devfence
D=/Library/DevFence
IMAGE= PWFILE=
usage() { echo "usage: zsh tools/host-install-test.sh --image <local VM> --password-file <file>" >&2; exit 2 }
while (( $# )); do
  case "$1" in
    --image) IMAGE=${2:-}; shift ;;
    --password-file) PWFILE=${2:-}; shift ;;
    *) usage ;;
  esac
  shift
done
[[ -n "$IMAGE" && -n "$PWFILE" ]] || usage
[[ -s "$PWFILE" ]] || { echo "cannot read $PWFILE" >&2; exit 1; }
PWFILE=${PWFILE:A}
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }
[[ -x "$ROOT/gateway/helpers/negotiate" ]] || { echo "run just build-helpers first" >&2; exit 1; }
for d in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do [[ -x $d/openssl ]] && PATH="$d:$PATH"; done
for f in $D /usr/local/bin/devfence /usr/local/bin/devfence-up /Library/LaunchDaemons/com.devfence.pf-sync.plist; do
  [[ ! -e $f ]] || { echo "$f exists: a host package is installed already; this test would remove it. Stop here." >&2; exit 1; }
done
vms=$(tart list --format json)
print -r -- "$vms" | /usr/bin/jq -e --arg n "$IMAGE" 'any(.[]; .Source == "local" and .Name == $n and .State == "stopped")' >/dev/null \
  || { echo "there is no stopped local VM named $IMAGE to clone" >&2; exit 1; }
print -r -- "$vms" | /usr/bin/jq -e --arg n "$VM" 'any(.[]; .Source == "local" and .Name == $n)' >/dev/null \
  && { echo "a VM named $VM exists already; delete it first: tart delete $VM" >&2; exit 1; }

work=$(/usr/bin/mktemp -d -t devfence-host-test)
installed=0 restore=0 up_pid= cloned=0
fail=0
ok()  { echo "   ok    $*" }
bad() { echo "   WRONG $*"; fail=1 }
check() { local label=$1; shift; if "$@" >/dev/null 2>&1; then ok "$label"; else bad "$label"; fi }
stop_vm() {
  [[ -n "$up_pid" ]] && { kill "$up_pid" 2>/dev/null; pkill -f "devfence gw .*$D/policy/$POLICY.yaml" 2>/dev/null; up_pid=; }
  tart stop "$VM" >/dev/null 2>&1
  for i in {1..30}; do tart list --format json | /usr/bin/jq -e --arg n "$VM" 'any(.[]; .Name == $n and .State == "running")' >/dev/null || break; sleep 1; done
}
cleanup() {
  stop_vm
  if (( installed )); then
    echo "== removing the host package"
    sudo /bin/zsh $D/uninstall.sh || echo "COULD NOT UNINSTALL; run: sudo zsh $D/uninstall.sh" >&2
    installed=0
  fi
  if (( restore )); then
    echo "== putting back the anchor rules of before the test"
    sudo /bin/zsh "$ROOT/gateway/pf-anchor.sh" up "$work/live.rules" >/dev/null || echo "COULD NOT RESTORE the anchor; run: just up (it loads the anchor again)" >&2
    restore=0
  fi
  (( cloned )) && tart delete "$VM" >/dev/null 2>&1 && echo "== scratch VM deleted"
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

echo "== 1. package for scratch VM $VM (clone of $IMAGE), policy $POLICY signed with the test key"
mkdir "$work/policy"
for p in company-baseline $POLICY; do
  cp "$ROOT/spec/examples/$p.yaml" "$work/policy/"
  zsh "$ROOT/tools/sign-policy.sh" "$ROOT/conformance/keys/test-key-a.pem" test-key-a "$work/policy/$p.yaml" >/dev/null || exit 1
done
VM_NAME=$VM zsh "$ROOT/host/build-pkg.sh" $POLICY "$work/policy" "$ROOT/conformance/keys/trusted-keys" || exit 1
pkg=("$ROOT"/host/build/devfence-host-*.pkg(N))
(( ${#pkg} == 1 )) || { echo "expected one package in host/build" >&2; exit 1; }
tart clone "$IMAGE" "$VM" || exit 1
cloned=1

echo "== 2. install (sudo)"
sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null > "$work/live.rules" || { echo "cannot read the anchor" >&2; exit 1; }
[[ -s "$work/live.rules" ]] && restore=1
installed=1 wrong=0
sudo /usr/sbin/installer -pkg "$pkg[1]" -target / >/dev/null || { echo "the installer failed" >&2; exit 1; }
for f in /usr/local/bin/devfence /usr/local/bin/devfence-up $D/host.conf $D/trusted-keys $D/policy/$POLICY.yaml $D/policy/$POLICY.yaml.sig \
         $D/libexec/pf-sync $D/libexec/vm-bridge $D/libexec/bridge-net $D/helpers/negotiate $D/uninstall.sh $D/state/min-serials \
         /Library/LaunchDaemons/com.devfence.pf-sync.plist; do
  [[ -f $f && "$(/usr/bin/stat -f '%Su' $f)" == root && -z "$(/usr/bin/find $f -perm +022)" ]] || { bad "$f is missing, not root's, or writable by others"; wrong=1; }
done
(( wrong )) || ok "installed files are root's and not writable by others"
[[ "$(<$D/state/min-serials)" == $'company-baseline 1\n'"$POLICY 1" ]] && ok "the install accepted the policy into the serial record" || bad "unexpected serial record"
[[ "$(<$D/host.conf)" == "policy=$POLICY"$'\n'"vm=$VM" ]] && ok "host.conf names the policy and the VM" || bad "unexpected host.conf"
check "the root daemon com.devfence.pf-sync is loaded" sudo /bin/launchctl print system/com.devfence.pf-sync
check "the package is registered" /usr/sbin/pkgutil --pkg-info com.devfence.host
( print -r -- x >> $D/host.conf ) 2>/dev/null && bad "host.conf can be changed without sudo" || ok "host.conf cannot be changed without sudo"
plan=$(/usr/local/bin/devfence-up --dry-run 2>&1) && [[ "$plan" == *"VM $VM (stopped)"* ]] && ok "devfence-up --dry-run sees the stopped VM" || bad "devfence-up --dry-run: $plan"

echo "== 3. devfence-up, as you, without sudo"
/usr/local/bin/devfence-up > "$work/up.log" 2>&1 &
up_pid=$!
for i in {1..150}; do /usr/bin/grep -q "^== gateway on" "$work/up.log" && break; kill -0 $up_pid 2>/dev/null || break; sleep 2; done
if /usr/bin/grep -q "^== gateway on" "$work/up.log"; then
  ok "$(/usr/bin/grep "^== gateway on" "$work/up.log" | /usr/bin/sed -e 's/^== //' -e 's/, log in.*//')"
else
  bad "devfence-up did not get to the gateway:"; /usr/bin/sed 's/^/         /' "$work/up.log"
  exit 1
fi
read -r bridge host_ip vm_net <<< "$(zsh $D/libexec/vm-bridge "$VM")"
[[ -n "${vm_net:-}" ]] && ok "VM bridge $bridge, host $host_ip, network $vm_net" || { bad "the VM's bridge was not found"; exit 1; }
rules=$(sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null)
[[ "$rules" == *"pass in quick on $bridge inet proto tcp from $vm_net to $host_ip port = 3128"* && "$rules" == *"block drop in quick on $bridge inet from $vm_net to any"* ]] \
  && ok "the daemon loaded the anchor for $vm_net on $bridge" || { bad "the anchor does not hold the VM's rules:"; print -r -- "$rules" | /usr/bin/sed 's/^/         /'; }
[[ -z "$(print -r -- "$rules" | /usr/bin/grep " on " | /usr/bin/grep -v " on $bridge ")" ]] && ok "the anchor holds rules for no other interface" || bad "the anchor holds rules for another interface"
[[ "$(</var/run/devfence-pf.state)" == "$host_ip $vm_net $POLICY $bridge "* ]] && ok "the daemon's state file names this network" || bad "unexpected state file"

echo "== 4. devfence-doctor in the guest"
ip=
for i in {1..60}; do ip=$(tart ip "$VM" 2>/dev/null) && [[ -n "$ip" ]] && /usr/bin/nc -z -G 2 "$ip" 22 2>/dev/null && break; sleep 2; done
print -r -- '#!/bin/sh' > "$work/askpass"; print -r -- "/bin/cat '$PWFILE'" >> "$work/askpass"; chmod 700 "$work/askpass"
guest() {
  SSH_ASKPASS="$work/askpass" SSH_ASKPASS_REQUIRE=force ssh -o PubkeyAuthentication=no -o PreferredAuthentications=password \
    -o ConnectTimeout=10 -o UserKnownHostsFile="$work/known_hosts" -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR "$GUEST_USER@$ip" "$@"
}
# The guest's name daemon writes the gateway's address into /etc/hosts every 15 seconds;
# just after the start the file can still hold the address of the image build.
named=0
for i in {1..20}; do
  [[ "$(guest "/usr/bin/awk '/ gateway\\.devfence( |\$)/ {print \$1; exit}' /etc/hosts" 2>/dev/null)" == "$host_ip" ]] && { named=1; break; }
  sleep 3
done
(( named )) && ok "the guest names $host_ip as gateway.devfence" || bad "the guest does not name $host_ip as gateway.devfence"
report=$(guest "sudo -u dev -H /usr/local/bin/devfence-doctor --timeout 5" 2>"$work/doctor.err")
if print -r -- "$report" | /usr/bin/jq -e '.checks | length == 8' >/dev/null 2>&1; then
  for id in profiles managed-settings no-subscription gateway-refuses direct-blocked dns-blocked; do
    s=$(print -r -- "$report" | /usr/bin/jq -r --arg i $id '.checks[] | select(.id == $i) | .status')
    [[ "$s" == pass ]] && ok "doctor $id: pass" || bad "doctor $id: $s ($(print -r -- "$report" | /usr/bin/jq -r --arg i $id '.checks[] | select(.id == $i) | .detail'))"
  done
  s=$(print -r -- "$report" | /usr/bin/jq -r '.checks[] | select(.id == "gateway-allows") | .status')
  echo "   note  doctor gateway-allows: $s (the example policy's company hosts and identity proxy do not exist)"
else
  bad "no doctor report from the guest:"; /usr/bin/sed 's/^/         /' "$work/doctor.err"
fi
n=$(/usr/bin/grep -c . "$work/up.log")
(( n > 2 )) && ok "the gateway logged $(( n - 2 )) line(s) for the doctor's requests" || bad "the gateway logged nothing"

echo "== 5. VM stopped: the daemon must flush the anchor"
stop_vm
flushed=0
for i in {1..30}; do [[ -z "$(sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null)" ]] && { flushed=1; break; }; sleep 1; done
(( flushed )) && ok "the anchor is empty" || bad "the anchor still holds rules"
[[ ! -e /var/run/devfence-pf.state ]] && ok "the state file is gone" || bad "the state file is still there"
echo "   the daemon's log:"; /usr/bin/tail -4 /var/log/devfence-pf-sync.log 2>/dev/null | /usr/bin/sed 's/^/     /'

echo "== 6. uninstall (sudo)"
sudo /bin/zsh $D/uninstall.sh >/dev/null && installed=0 || bad "uninstall.sh failed"
left=0
for f in $D /usr/local/bin/devfence /usr/local/bin/devfence-up /Library/LaunchDaemons/com.devfence.pf-sync.plist /var/run/devfence-pf.state /var/log/devfence-pf-sync.log; do
  [[ ! -e $f ]] || { bad "$f is still there"; left=1; }
done
(( left )) || ok "the installed files are gone"
sudo /bin/launchctl print system/com.devfence.pf-sync >/dev/null 2>&1 && bad "the daemon is still loaded" || ok "the daemon is gone"
/usr/sbin/pkgutil --pkg-info com.devfence.host >/dev/null 2>&1 && bad "the package is still registered" || ok "the package is forgotten"
/usr/bin/grep -qE "^anchor \"$ANCHOR\"" /etc/pf.conf && bad "/etc/pf.conf still has the anchor line" || ok "/etc/pf.conf has no anchor line"
if (( restore )); then
  # pfctl always warns about -f on stderr; it is shown only when the restore fails
  sudo /bin/zsh "$ROOT/gateway/pf-anchor.sh" up "$work/live.rules" >/dev/null 2>"$work/restore.err" && restore=0 || /bin/cat "$work/restore.err" >&2
  sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null > "$work/after.rules"
  /usr/bin/diff -q "$work/live.rules" "$work/after.rules" >/dev/null && ok "the anchor rules of before the test are loaded again" || bad "the anchor differs from before the test; run: just up"
fi

if (( fail )); then echo "host-install-test: FAILED"; exit 1; fi
echo "host-install-test: ok (install, devfence-up without sudo, pf anchor by the daemon, doctor in the guest, uninstall)"
