#!/bin/zsh
# Plan step 5: host pf anchor, a second wall behind Softnet. Run on the HOST as root:
#   sudo zsh gateway/pf-anchor.sh up <rules file> | down | status
# The rules come from `devfence policy render --target pf`, rendered for the VM's current
# subnet by dev-up.sh (Softnet picks a new one at every start, so load them again after
# each VM start). pf is not an Apple-supported API; treat this as defence in depth only.
set -euo pipefail
ANCHOR=devfence
CONF=/etc/pf.conf

need_root() { [[ $EUID -eq 0 ]] || { echo "run with sudo" >&2; exit 1; } }

case "${1:-}" in
  up)
    need_root
    [[ -s "${2:-}" ]] || { echo "usage: sudo zsh $0 up <rules file>" >&2; exit 2; }
    r=$(<"$2")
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
  *) echo "usage: sudo zsh $0 up <rules file> | down | status" >&2; exit 2 ;;
esac
