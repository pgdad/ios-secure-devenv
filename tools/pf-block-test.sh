#!/bin/zsh
# DEVELOPMENT setup. Run on the HOST in a terminal. Tests the pf anchor's block rules for
# real. In normal use Softnet drops forbidden traffic before pf sees it, so the block
# rules never match a packet (see `just pf-status`). Softnet drops all IPv6 too, even when
# it is told to allow everything. This test takes Softnet out of the way:
#   1. starts a scratch VM without Softnet, on Tart's shared network; the guest reaches
#      the internet over IPv4 and the host over IPv4 and IPv6
#   2. probes from the guest: everything is reachable
#   3. adds the anchor rules rendered for that bridge to the devfence anchor (sudo)
#   4. probes again: only the gateway port may be reachable
#   5. restores the anchor exactly as it was (sudo) and probes once more: reachable again
#   6. deletes the scratch VM
# The rules already in the anchor (for a running ios-dev) stay loaded throughout, word for
# word; a running VM with Softnet and its gateway are not touched. Another VM that runs
# without Softnet is on the same shared network and loses its network during steps 3 to 5.
# Usage: zsh tools/pf-block-test.sh [--no-pf] [--image <local VM>] [--password-file <file>]
#   --no-pf          steps 1, 2 and 6 only; needs no Mac password
#   --image          the stopped local VM to clone, default ios-dev-final. It must accept
#                    SSH with a password for the user admin.
#   --password-file  a file holding that image's admin password. An image built from
#                    images/ has the one given as admin_new_password. Without the flag
#                    the public base image's password, admin, is tried.
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
VM=devfence-pf-test
IMAGE=ios-dev-final
GUEST_USER=admin
PWFILE=
POLICY="$ROOT/spec/examples/dev-baseline.yaml"
ANCHOR=devfence
use_pf=1
while (( $# )); do
  case "$1" in
    --no-pf) use_pf=0 ;;
    --image) IMAGE=${2:?--image needs a value}; shift ;;
    --password-file) PWFILE=${2:?--password-file needs a value}; shift ;;
    *) echo "usage: zsh tools/pf-block-test.sh [--no-pf] [--image <local VM>] [--password-file <file>]" >&2; exit 2 ;;
  esac
  shift
done
if [[ -n "$PWFILE" ]]; then
  [[ -s "$PWFILE" ]] || { echo "cannot read $PWFILE" >&2; exit 1; }
  PWFILE=${PWFILE:A}
fi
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

echo "== 1. scratch VM $VM from $IMAGE, without Softnet"
tart clone "$IMAGE" "$VM" || exit 1
tart run --no-graphics "$VM" > "$work/vm.log" 2>&1 &!
ip=
for i in {1..90}; do ip=$(tart ip "$VM" 2>/dev/null) && [[ -n "$ip" ]] && /usr/bin/nc -z -G 2 "$ip" 22 2>/dev/null && break; sleep 2; done
[[ -n "$ip" ]] || { echo "the scratch VM did not come up; its log:" >&2; cat "$work/vm.log" >&2; exit 1; }
# the bridge whose network holds the guest's address (gateway/bridge.sh finds only Softnet VMs),
# and the host's IPv6 addresses on it: link-local always, a local prefix (fd..) when vmnet gives one
iface= host_ip= vm_net= host_ll= host_ula=
for b in ${=$(/sbin/ifconfig -l)}; do
  [[ "$b" =~ '^bridge[0-9]{1,4}$' ]] || continue
  conf=$(/sbin/ifconfig "$b" 2>/dev/null) || continue
  read -r a m <<< "$(print -r -- "$conf" | /usr/bin/awk '/inet /{print $2, $4; exit}')"
  [[ -n "${m:-}" ]] || continue
  read -r h n <<< "$(zsh "$ROOT/host/libexec/bridge-net" --calc "$a" "$m" 2>/dev/null)"
  [[ -n "${n:-}" ]] || continue
  /usr/bin/python3 -I -c 'import ipaddress, sys; sys.exit(0 if ipaddress.ip_address(sys.argv[1]) in ipaddress.ip_network(sys.argv[2]) else 1)' "$ip" "$n" || continue
  iface=$b host_ip=$h vm_net=$n
  host_ll=$(print -r -- "$conf" | /usr/bin/awk '/inet6 fe80:/{sub(/%.*/, "", $2); print $2; exit}')
  host_ula=$(print -r -- "$conf" | /usr/bin/awk '/inet6 f[cd]/{print $2; exit}')
  break
done
[[ -n "$vm_net" ]] || { echo "no bridge holds the VM address $ip" >&2; exit 1; }
[[ -n "$host_ll" ]] || { echo "$iface has no IPv6 address, so the IPv6 rule cannot be tested" >&2; exit 1; }
echo "   guest $ip on $iface, host $host_ip, network $vm_net"
echo "   host IPv6 on $iface: $host_ll${host_ula:+ and $host_ula}"

# something to connect to on the host: the gateway port and one other port
/usr/bin/python3 -I -c '
import socket, sys, threading, time
def serve(s):
    while True:
        c, _ = s.accept(); c.close()
def listen(family, address):
    s = socket.socket(family); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(address); s.listen(8)
    threading.Thread(target=serve, args=(s,), daemon=True).start()
for p in (3128, 3129):
    listen(socket.AF_INET, (sys.argv[1], p))
# the gateway port over IPv6: must be blocked too, the gateway is reached over IPv4 only
listen(socket.AF_INET6, (sys.argv[2], 3128, 0, socket.if_nametoindex(sys.argv[3])))
time.sleep(900)
' "$host_ip" "$host_ll" "$iface" & listener=$!
sleep 1

# the password is read from the file when SSH asks; it is never an argument
print -r -- '#!/bin/sh' > "$work/askpass"
if [[ -n "$PWFILE" ]]; then print -r -- "/bin/cat '$PWFILE'"; else print -r -- "echo admin"; fi >> "$work/askpass"
chmod 700 "$work/askpass"
guest() {
  SSH_ASKPASS="$work/askpass" SSH_ASKPASS_REQUIRE=force ssh -o PubkeyAuthentication=no -o PreferredAuthentications=password \
    -o ConnectTimeout=10 -o UserKnownHostsFile="$work/known_hosts" -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR "$GUEST_USER@$ip" "$@"
}
# prints one line per probe: "<id> open" or "<id> blocked"
probe() {
  guest /bin/sh -s "$host_ip" "$host_ll" "$host_ula" <<'REMOTE'
host=$1 ll=$2 ula=$3
dev=$(route -n get default 2>/dev/null | awk '/interface:/{print $2}')
t() { id=$1; shift; if "$@" >/dev/null 2>&1; then echo "$id open"; else echo "$id blocked"; fi; }
t gateway-port   nc -z -G 3 "$host" 3128
t other-host-port nc -z -G 3 "$host" 3129
t internet-tcp   nc -z -G 3 1.1.1.1 443
t internet-ping  ping -c 1 -t 3 1.1.1.1
t dns-to-host    dig +time=2 +tries=1 "@$host" example.com
t dns-to-internet dig +time=2 +tries=1 @1.1.1.1 example.com
t ipv6-host-ping ping6 -c 1 "$ll%$dev"
t ipv6-host-tcp  nc -6 -z -G 3 "$ll%$dev" 3128
[ -n "$ula" ] && t ipv6-host-ping-local-prefix ping6 -c 1 "$ula"
REMOTE
}
fail=0
probes=8; [[ -n "$host_ula" ]] && probes=9
# judge <label> <results> <expected state of everything but the gateway port>
judge() {
  local id state
  print -r -- "$2" | while read -r id state; do
    want=$3; [[ "$id" == gateway-port ]] && want=open
    if [[ "$state" == "$want" ]]; then echo "   ok    $id: $state"; else echo "   WRONG $id: $state, expected $want"; fail=1; fi
  done
  [[ "$(print -r -- "$2" | grep -c .)" == $probes ]] || { echo "   WRONG: not all probes answered"; fail=1; }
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
echo "pf-block-test: ok (the block rules stop everything but the gateway port, IPv4 and IPv6)"
