#!/bin/zsh
# DEVELOPMENT phase. Run on the HOST in a terminal: one command for the whole stack,
# all of it driven by the development policy through devfence.
#   1. starts the VM with default-deny egress and the policy's shares (unless it is running)
#   2. loads the pf anchor rendered for the VM's current subnet (asks for your Mac password)
#   3. runs the gateway in the foreground and appends its log to
#      ~/Library/Logs/DevFence/gateway.jsonl; Ctrl-C stops the gateway only
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -euo pipefail
ROOT="${0:A:h}"
VM=ios-dev
POLICY="$ROOT/spec/examples/dev-baseline.yaml"
LOG="${TMPDIR:-/tmp}/devfence-vm.log"
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }
# the development policy is not signed
"$BIN" policy validate --no-verify-signature "$POLICY"

state=$("$BIN" vm status --name "$VM" | /usr/bin/jq -r .state)
case "$state" in
  running) echo "== VM $VM is already running" ;;
  missing) echo "there is no VM named $VM; see plan step 2" >&2; exit 1 ;;
  *)
    echo "== starting VM $VM"
    # devfence vm up does not create folders; the shares of the development policy are made here
    "$BIN" policy render --target vm --no-verify-signature "$POLICY" | /usr/bin/jq -r '.shares[].hostPath' | while read -r dir; do
      mkdir -p "${dir/#\~/$HOME}"
    done
    # dummy secret for the step 8 "denied file inside a writable folder" check
    secret="$HOME/dev/devfence-sample/Config/Secrets.xcconfig"
    mkdir -p "${secret:h}"
    [[ -e "$secret" ]] || echo "DUMMY_SECRET = not-a-real-secret" > "$secret"
    "$BIN" vm up --name "$VM" --no-verify-signature "$POLICY" > "$LOG" 2>&1 &!
    ;;
esac
for i in {1..90}; do ip=$(tart ip "$VM" 2>/dev/null) && [[ -n "$ip" ]] && break; sleep 2; done
[[ -n "${ip:-}" ]] || { echo "VM did not get an address; see $LOG" >&2; cat "$LOG" >&2 2>/dev/null; exit 1; }
echo "== VM address $ip"

# Softnet picks a new subnet at every start, and the bridge's name can differ, so both are read now
read -r bridge host_ip vm_net <<< "$(zsh "$ROOT/gateway/bridge.sh" "$VM")"

echo "== pf anchor for $vm_net on $bridge (sudo)"
rules=$(/usr/bin/mktemp -t devfence-pf)
trap 'rm -f "$rules"' EXIT
"$BIN" policy render --target pf --vm-net "$vm_net" --host-ip "$host_ip" --interface "$bridge" --no-verify-signature "$POLICY" > "$rules"
sudo zsh "$ROOT/gateway/pf-anchor.sh" up "$rules"
rm -f "$rules"; trap - EXIT

# the gateway's log lines are shown here and appended to a file for the audit export
log="$HOME/Library/Logs/DevFence/gateway.jsonl"
mkdir -p -m 700 "${log:h}"
( umask 077; touch "$log" )
echo "== gateway on $host_ip:3128 for $vm_net, log in $log (Ctrl-C to stop; the VM keeps running: $BIN vm down)"
"$BIN" gw --listen "$host_ip:3128" --allow-from "$vm_net" --no-verify-signature "$POLICY" | tee -a "$log"
