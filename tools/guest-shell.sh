#!/bin/zsh
# DEVELOPMENT setup. Run on the HOST. Opens a terminal session in the running guest as
# the developer user dev, over SSH with the VM key and the pinned host key
# (tools/pin-guest-key.sh). With arguments, runs them as one command instead.
# A session over SSH has no desktop: use the VM window for anything that shows a window.
# Usage: zsh tools/guest-shell.sh [<command>...]
set -euo pipefail
VM=ios-dev
PINS="$HOME/.ssh/devfence_known_hosts"
grep -q "^$VM " "$PINS" 2>/dev/null || { echo "The guest's SSH host key is not pinned yet; run: just pin-guest-key" >&2; exit 1; }
ip=$(tart ip "$VM" 2>/dev/null) || { echo "$VM is not running; start it with: just up" >&2; exit 1; }
tty=(); (( $# )) || tty=(-t)
exec ssh $tty -i "$HOME/.ssh/ios-dev_ed25519" -o IdentitiesOnly=yes -o HostKeyAlias="$VM" -o UserKnownHostsFile="$PINS" \
  -o StrictHostKeyChecking=yes "dev@$ip" "$@"
