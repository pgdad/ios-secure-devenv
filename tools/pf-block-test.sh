#!/bin/zsh
# DEVELOPMENT setup. Run on the HOST in a terminal. Tests the pf anchor's block rules for
# real. In normal use Softnet drops forbidden traffic before pf sees it, so the block
# rules never match a packet (see `just pf-status`). This test takes Softnet out of the way:
#   1. starts a scratch VM with Softnet set to allow everything; it gets its own bridge
#   2. probes from the guest: everything is reachable
#   3. adds the anchor rules rendered for that bridge to the devfence anchor (sudo)
#   4. probes again: only the gateway port may be reachable
#   5. restores the anchor exactly as it was (sudo) and probes once more: reachable again
#   6. deletes the scratch VM
# The rules already in the anchor (for a running ios-dev) stay loaded throughout, word for
# word; a running VM and gateway are not touched.
# Usage: zsh tools/pf-block-test.sh [--no-pf] [--image <local VM>]
#   --no-pf   steps 1, 2 and 6 only; needs no password
#   --image   the stopped local VM to clone, default ios-dev-final. It must accept SSH for
#             the user and password below (the image built from images/ does).
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
VM=devfence-pf-test
IMAGE=ios-dev-final
GUEST_USER=admin
GUEST_PASSWORD=admin      # the default of the public base image; scratch VM only
POLICY="$ROOT/spec/examples/dev-baseline.yaml"
ANCHOR=devfence
use_pf=1
while (( $# )); do
  case "$1" in
    --no-pf) use_pf=0 ;;
    --image) IMAGE=${2:?--image needs a value}; shift ;;
    *) echo "usage: zsh tools/pf-block-test.sh [--no-pf] [--image <local VM>]" >&2; exit 2 ;;
  esac
  shift
done
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }
vms=$(tart list --format json)
print -r -- "$vms" | /usr/bin/jq -e --arg n "$IMAGE" 'any(.[]; .Source == "local" and .Name == $n and .State == "stopped")' >/dev/null \
  || { echo "there is no stopped local VM named $IMAGE to clone" >&2; exit 1; }
print -r -- "$vms" | /usr/bin/jq -e --arg n "$VM" 'any(.[]; .Source == "local" and .Name == $n)' >/dev/null \
  && { echo "a VM named $VM exists already; delete it first: tart delete $VM" >&2; exit 1; }

work=$(/usr/bin/mktemp -d -t devfence-pf-test)
live_saved=0
listener=
cleanup() {
  if (( live_saved )); then
    echo "== restoring the anchor"
    sudo /sbin/pfctl -a $ANCHOR -f "$work/live.rules" 2>/dev/null || echo "COULD NOT RESTORE the anchor; run: just up (it loads the anchor again)" >&2
    live_saved=0
  fi
  [[ -n "$listener" ]] && kill "$listener" 2>/dev/null
  tart stop "$VM" >/dev/null 2>&1
  for i in {1..20}; do tart list --format json | /usr/bin/jq -e --arg n "$VM" 'any(.[]; .Name == $n and .State == "running")' >/dev/null || break; sleep 1; done
  tart delete "$VM" >/dev/null 2>&1 && echo "== scratch VM deleted"
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

echo "== 1. scratch VM $VM from $IMAGE, Softnet allowing everything"
tart clone "$IMAGE" "$VM" || exit 1
tart run --no-graphics --net-softnet --net-softnet-allow=0.0.0.0/0 "$VM" > "$work/vm.log" 2>&1 &!
ip=
for i in {1..90}; do ip=$(tart ip "$VM" 2>/dev/null) && [[ -n "$ip" ]] && /usr/bin/nc -z -G 2 "$ip" 22 2>/dev/null && break; sleep 2; done
[[ -n "$ip" ]] || { echo "the scratch VM did not come up; its log:" >&2; cat "$work/vm.log" >&2; exit 1; }
# the bridge whose network holds the VM's address
read -r iface host_ip vm_net <<< "$(/sbin/ifconfig | /usr/bin/python3 -I -c '
import ipaddress, re, sys
vm, name = ipaddress.ip_address(sys.argv[1]), ""
for line in sys.stdin:
    m = re.match(r"(\w+): ", line)
    if m:
        name = m.group(1)
    m = re.match(r"\s+inet (\S+) netmask (0x[0-9a-f]+)", line)
    if m and name.startswith("bridge"):
        net = ipaddress.ip_network(m.group(1) + "/" + str(bin(int(m.group(2), 16)).count("1")), strict=False)
        if vm in net:
            print(name, m.group(1), net)
' "$ip")"
[[ -n "${vm_net:-}" ]] || { echo "no bridge holds the VM address $ip" >&2; exit 1; }
echo "   guest $ip on $iface, host $host_ip, network $vm_net"
[[ "$iface" != bridge100 ]] || { echo "the scratch VM got bridge100, which the running setup uses; stop here" >&2; exit 1; }

# something to connect to on the host: the gateway port and one other port
/usr/bin/python3 -I -c '
import socket, sys, threading, time
def serve(port):
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((sys.argv[1], port)); s.listen(8)
    while True:
        c, _ = s.accept(); c.close()
for p in (3128, 3129):
    threading.Thread(target=serve, args=(p,), daemon=True).start()
time.sleep(900)
' "$host_ip" & listener=$!
sleep 1

print -r -- '#!/bin/sh' > "$work/askpass"; print -r -- "echo '$GUEST_PASSWORD'" >> "$work/askpass"; chmod 700 "$work/askpass"
guest() {
  SSH_ASKPASS="$work/askpass" SSH_ASKPASS_REQUIRE=force ssh -o PubkeyAuthentication=no -o PreferredAuthentications=password \
    -o ConnectTimeout=10 -o UserKnownHostsFile="$work/known_hosts" -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR "$GUEST_USER@$ip" "$@"
}
# prints one line per probe: "<id> open" or "<id> blocked"
probe() {
  guest /bin/sh -s "$host_ip" <<'REMOTE'
host=$1
t() { id=$1; shift; if "$@" >/dev/null 2>&1; then echo "$id open"; else echo "$id blocked"; fi; }
t gateway-port   nc -z -G 3 "$host" 3128
t other-host-port nc -z -G 3 "$host" 3129
t internet-tcp   nc -z -G 3 1.1.1.1 443
t internet-ping  ping -c 1 -t 3 1.1.1.1
t dns-to-host    dig +time=2 +tries=1 "@$host" example.com
t dns-to-internet dig +time=2 +tries=1 @1.1.1.1 example.com
REMOTE
}
fail=0
# judge <label> <results> <expected state of everything but the gateway port>
judge() {
  local id state
  print -r -- "$2" | while read -r id state; do
    want=$3; [[ "$id" == gateway-port ]] && want=open
    if [[ "$state" == "$want" ]]; then echo "   ok    $id: $state"; else echo "   WRONG $id: $state, expected $want"; fail=1; fi
  done
  [[ "$(print -r -- "$2" | grep -c .)" == 6 ]] || { echo "   WRONG: not all probes answered"; fail=1; }
}

echo "== 2. probes without pf rules for $iface: everything must be open"
before=$(probe); judge before "$before" open
if (( fail )); then echo "The scratch VM cannot reach these without pf, so the test would prove nothing." >&2; exit 1; fi
if (( ! use_pf )); then echo "== --no-pf: stopping here"; exit 0; fi

echo "== 3. adding the anchor rules for $iface (sudo; the rules for the running setup stay)"
"$BIN" policy render --target pf --vm-net "$vm_net" --host-ip "$host_ip" --interface "$iface" --no-verify-signature "$POLICY" > "$work/test.rules" || exit 1
sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null > "$work/live.rules" || { echo "cannot read the anchor" >&2; exit 1; }
if grep -q "on $iface " "$work/live.rules"; then echo "the anchor already has rules for $iface; stop here" >&2; exit 1; fi
cat "$work/live.rules" "$work/test.rules" > "$work/both.rules"
sudo /sbin/pfctl -a $ANCHOR -nf "$work/both.rules" 2>/dev/null || { echo "the combined rules do not parse; nothing was changed" >&2; exit 1; }
live_saved=1
sudo /sbin/pfctl -a $ANCHOR -f "$work/both.rules" 2>/dev/null || exit 1
sudo /sbin/pfctl -s info 2>/dev/null | /usr/bin/grep -q "Status: Enabled" || { echo "pf is not enabled; run just up first" >&2; exit 1; }

echo "== 4. probes with the rules: only the gateway port may be open"
during=$(probe); judge during "$during" blocked
echo "   counters of the rules for $iface:"
sudo /sbin/pfctl -a $ANCHOR -vsr 2>/dev/null | /usr/bin/awk -v i="on $iface " 'index($0, i) {show=1; print "     " $0; next} show && /Evaluations/ {print "     " $0} {show=0}'

echo "== 5. anchor restored; probes must be open again"
sudo /sbin/pfctl -a $ANCHOR -f "$work/live.rules" 2>/dev/null && live_saved=0 || { echo "restore failed" >&2; exit 1; }
if ! diff <(sudo /sbin/pfctl -a $ANCHOR -sr 2>/dev/null) "$work/live.rules" >/dev/null; then echo "   WRONG: the anchor differs from what it was"; fail=1; else echo "   ok    the anchor is as it was"; fi
after=$(probe); judge after "$after" open

if (( fail )); then echo "pf-block-test: FAILED" >&2; exit 1; fi
echo "pf-block-test: ok (the block rules stop everything but the gateway port)"
