#!/bin/zsh
# Run on the HOST in a second terminal, after the VM is up. Waits for the VM bridge,
# renders the config for the current Softnet subnet and runs tinyproxy in the foreground.
# DEVFENCE_GW=go or DEVFENCE_GW=rust runs `devfence gw` with the development policy instead
# (build it first: just build-go or just build-rust).
set -euo pipefail
HERE="${0:A:h}"
for i in {1..60}; do
  line=$(/sbin/ifconfig bridge100 2>/dev/null | /usr/bin/awk '/inet /{print $2, $4}') && [[ -n "$line" ]] && break
  sleep 1
done
[[ -n "${line:-}" ]] || { echo "VM bridge (bridge100) not found; start the VM first" >&2; exit 1; }
ip=${line% *}; mask=${line#* }
net=$(/usr/bin/python3 -I -c 'import ipaddress,sys; print(ipaddress.ip_network(sys.argv[1]+"/"+str(bin(int(sys.argv[2],16)).count("1")),strict=False))' "$ip" "$mask")
case "${DEVFENCE_GW:-}" in
  go)   bin="$HERE/../go/bin/devfence" ;;
  rust) bin="$HERE/../rust/target/release/devfence" ;;
  "")   bin="" ;;
  *)    echo "DEVFENCE_GW must be go or rust" >&2; exit 1 ;;
esac
if [[ -n "$bin" ]]; then
  [[ -x "$bin" ]] || { echo "$bin not found; run just build-${DEVFENCE_GW}" >&2; exit 1 }
  echo "devfence gw ($DEVFENCE_GW) on $ip:3128 for $net" >&2
  exec "$bin" gw --listen "$ip:3128" --allow-from "$net" --no-verify-signature "$HERE/../spec/examples/dev-baseline.yaml"
fi
conf=$(/usr/bin/mktemp -t devfence-gw)
trap 'rm -f "$conf"' EXIT
sed -e "s|@BRIDGE_IP@|$ip|" -e "s|@VM_NET@|$net|" -e "s|@ALLOW_FILE@|$HERE/allow.dev.txt|" "$HERE/tinyproxy.dev.conf" > "$conf"
echo "gateway on $ip:3128 for $net" >&2
/opt/homebrew/opt/tinyproxy/bin/tinyproxy -d -c "$conf"
