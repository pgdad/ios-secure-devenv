#!/bin/zsh
# DEVELOPMENT phase. Run on the HOST in a terminal: one command for the whole stack.
#   1. starts the VM with default-deny egress (unless it is already running)
#   2. loads the pf anchor for the VM's current subnet (asks for your Mac password)
#   3. runs the stand-in gateway in the foreground; Ctrl-C stops the gateway only
set -euo pipefail
ROOT="${0:A:h}"
VM=ios-dev

if tart list --format json | /usr/bin/jq -e --arg n "$VM" '.[] | select(.Name==$n and .State=="running")' >/dev/null; then
  echo "== VM $VM is already running"
else
  echo "== starting VM $VM"
  zsh "$ROOT/guest/run-vm.sh" > "${TMPDIR:-/tmp}/devfence-vm.log" 2>&1 &!
fi
for i in {1..90}; do ip=$(tart ip "$VM" 2>/dev/null) && [[ -n "$ip" ]] && break; sleep 2; done
[[ -n "${ip:-}" ]] || { echo "VM did not get an address; see ${TMPDIR:-/tmp}/devfence-vm.log" >&2; exit 1; }
echo "== VM address $ip"

echo "== pf anchor (sudo)"
sudo zsh "$ROOT/gateway/pf-anchor.sh" up

echo "== gateway (Ctrl-C to stop; the VM keeps running: tart stop $VM)"
exec zsh "$ROOT/gateway/run-dev.sh"
