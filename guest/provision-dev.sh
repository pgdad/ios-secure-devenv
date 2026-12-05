#!/bin/zsh
# DEVELOPMENT phase only. Run on the HOST in a terminal.
# Copies the development guest files into the VM and runs configure-dev.sh there
# (asks for the guest admin password). Subscription sign-in is done with /login
# inside claude-safe. Pass --with-token to also install the setup token from
# .env.dev (never printed, never passed as an argument).
set -euo pipefail

ROOT="${0:A:h:h}"
VM=ios-dev
IP="$(tart ip "$VM")"   # the VM must be running; Softnet picks its subnet at every start
SSH=(ssh -i "$HOME/.ssh/ios-dev_ed25519" -o IdentitiesOnly=yes)
TARGET="admin@$IP"

"${SSH[@]}" "$TARGET" 'mkdir -p ~/devfence-setup && chmod 700 ~/devfence-setup'
COPYFILE_DISABLE=1 tar -cf - -C "$ROOT/guest" configure-dev.sh \
    -C "$ROOT/guest/common" devfence-gw-hosts com.devfence.gw-hosts.plist \
    -C "$ROOT/guest/dev" claude-safe devfence-test bank-claude.json bank-dev.json managed-settings.dev.json |
  "${SSH[@]}" "$TARGET" 'tar -C ~/devfence-setup -xf -'

# remove any staged token even if something below fails
trap '"${SSH[@]}" "$TARGET" "rm -f ~/devfence-setup/claude-token"' EXIT
if [[ "${1:-}" == --with-token ]]; then
  (
    source "$ROOT/.env.dev"
    [[ -n "${CLAUDE_CODE_OAUTH_TOKEN:-}" ]] || { echo "CLAUDE_CODE_OAUTH_TOKEN missing in .env.dev" >&2; exit 1; }
    print -rn -- "$CLAUDE_CODE_OAUTH_TOKEN"
  ) | "${SSH[@]}" "$TARGET" 'umask 077; cat > ~/devfence-setup/claude-token'
fi

"${SSH[@]}" -t "$TARGET" 'zsh ~/devfence-setup/configure-dev.sh'
