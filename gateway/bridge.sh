#!/bin/zsh
# Prints "<bridge> <host address> <VM network>" of a running VM's bridge, for example
# "bridge100 10.1.2.1 10.1.2.0/29":  zsh gateway/bridge.sh <vm>
# Softnet picks a new /29 at every VM start, and only the first VM on the Mac gets
# bridge100, so the bridge is looked up (host/libexec/vm-bridge). Waits up to a minute.
set -euo pipefail
ROOT="${0:A:h:h}"
vm=${1:?usage: zsh gateway/bridge.sh <vm>}
for i in {1..60}; do
  found=$(zsh "$ROOT/host/libexec/vm-bridge" "$vm") && break
  found=""; sleep 1
done
[[ -n "$found" ]] || { echo "the bridge of VM $vm was not found; start the VM first" >&2; exit 1; }
print -r -- "$found"
