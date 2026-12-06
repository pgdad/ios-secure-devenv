#!/bin/zsh
# Prints "<host address> <VM network>" of the VM bridge, for example "10.1.2.1 10.1.2.0/29".
# Softnet picks a new /29 at every VM start; waits up to a minute for the bridge.
set -euo pipefail
IF=bridge100
for i in {1..60}; do
  line=$(/sbin/ifconfig $IF 2>/dev/null | /usr/bin/awk '/inet /{print $2, $4}') && [[ -n "$line" ]] && break
  sleep 1
done
[[ -n "${line:-}" ]] || { echo "VM bridge ($IF) not found; start the VM first" >&2; exit 1; }
ip=${line% *}; mask=${line#* }
net=$(/usr/bin/python3 -I -c 'import ipaddress,sys; print(ipaddress.ip_network(sys.argv[1]+"/"+str(bin(int(sys.argv[2],16)).count("1")),strict=False))' "$ip" "$mask")
print -r -- "$ip $net"
