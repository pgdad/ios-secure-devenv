#!/bin/zsh
# Plan step 5: host pf anchor, a second wall behind Softnet. Run on the HOST as root:
#   sudo zsh gateway/pf-anchor.sh up|down|status|print
# Softnet picks a new subnet at every VM start, so `up` reads it from bridge100 and
# replaces the rules in the "devfence" anchor. Run it again after each VM start.
# pf is not an Apple-supported API; treat this as defence in depth only.
set -euo pipefail
ANCHOR=devfence
IF=bridge100
CONF=/etc/pf.conf
PORT=3128

rules() {
  local line ip mask net
  line=$(/sbin/ifconfig $IF 2>/dev/null | /usr/bin/awk '/inet /{print $2, $4}')
  [[ -n "$line" ]] || { echo "VM bridge ($IF) not found; start the VM first" >&2; return 1; }
  ip=${line% *}; mask=${line#* }
  net=$(/usr/bin/python3 -I -c 'import ipaddress,sys; print(ipaddress.ip_network(sys.argv[1]+"/"+str(bin(int(sys.argv[2],16)).count("1")),strict=False))' "$ip" "$mask")
  cat <<RULES
# generated $(date -u +%FT%TZ) for $net on $IF
vm_net = "$net"
host_ip = "$ip"
# the VM may reach the gateway port on the host
pass in quick on $IF inet proto tcp from \$vm_net to \$host_ip port $PORT keep state
# the host may open SSH to the VM; state lets the replies back in
pass out quick on $IF inet proto tcp from \$host_ip to \$vm_net port 22 keep state
# DHCP, so the VM can get its address
pass in quick on $IF inet proto udp from any port 68 to any port 67
# everything else from the VM is dropped, including traffic routed through the host
block drop in quick on $IF inet from \$vm_net to any
block drop in quick on $IF inet6 all
RULES
}

need_root() { [[ $EUID -eq 0 ]] || { echo "run with sudo" >&2; exit 1; } }

case "${1:-}" in
  print) rules ;;
  up)
    need_root
    r=$(rules)
    print -r -- "$r" | /sbin/pfctl -vnf - >/dev/null      # syntax check before touching anything
    if ! /usr/bin/grep -qE "^anchor \"$ANCHOR\"" $CONF; then
      cp -p $CONF "$CONF.devfence-backup"
      print -r -- "anchor \"$ANCHOR\"" >> $CONF
      /sbin/pfctl -nf $CONF
      /sbin/pfctl -f $CONF 2>/dev/null
      echo "added anchor \"$ANCHOR\" to $CONF (backup: $CONF.devfence-backup)"
    fi
    print -r -- "$r" | /sbin/pfctl -a $ANCHOR -f - 2>/dev/null
    /sbin/pfctl -s info 2>/dev/null | /usr/bin/grep -q "Status: Enabled" || /sbin/pfctl -E 2>/dev/null
    /sbin/pfctl -a $ANCHOR -sr 2>/dev/null
    ;;
  down)
    need_root
    /sbin/pfctl -a $ANCHOR -F rules 2>/dev/null
    echo "anchor $ANCHOR flushed (the anchor line stays in $CONF)"
    ;;
  status)
    need_root
    /sbin/pfctl -s info 2>/dev/null | /usr/bin/head -1
    /usr/bin/grep -nE "^anchor \"$ANCHOR\"" $CONF || echo "no anchor line in $CONF"
    /sbin/pfctl -a $ANCHOR -vsr 2>/dev/null
    ;;
  *) echo "usage: sudo zsh $0 up|down|status|print" >&2; exit 2 ;;
esac
