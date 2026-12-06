#!/bin/zsh
# FINAL product, host. Removes what the host package installed. Run as root:
#   sudo zsh /Library/DevFence/uninstall.sh
# The VM, its image and ~/Library/Logs/DevFence are left alone.
set -uo pipefail
(( EUID == 0 )) || { echo "run with sudo" >&2; exit 1; }
/bin/launchctl bootout system/com.devfence.pf-sync 2>/dev/null
/sbin/pfctl -a devfence -F rules 2>/dev/null
if /usr/bin/grep -qE '^anchor "devfence"' /etc/pf.conf; then
  /usr/bin/sed -i '' '/^anchor "devfence"$/d' /etc/pf.conf
  /sbin/pfctl -f /etc/pf.conf 2>/dev/null
fi
rm -f /Library/LaunchDaemons/com.devfence.pf-sync.plist /usr/local/bin/devfence /usr/local/bin/devfence-up \
  /var/run/devfence-pf.state /var/log/devfence-pf-sync.log
[[ -d /Library/DevFence ]] && rm -r /Library/DevFence
/usr/sbin/pkgutil --forget com.devfence.host >/dev/null 2>&1
echo "devfence host package removed"
