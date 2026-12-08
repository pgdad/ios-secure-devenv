#!/bin/zsh
# DEVELOPMENT phase only. Run on the HOST in a terminal.
# Copies the development guest files, the devfence binary and the development policy into
# the VM and runs configure-dev.sh there (asks for the guest admin password). The nono
# profiles and managed settings are rendered from the policy inside the guest.
# DEVFENCE_IMPL=go (default) or rust picks the binary; build it first (just build-go). Pass --with-token to install or replace the
# subscription token from .env.dev (never printed, never passed as an argument);
# without it an already installed token is kept.
set -euo pipefail

ROOT="${0:A:h:h}"
VM=ios-dev
IP="$(tart ip "$VM")"   # the VM must be running; Softnet picks its subnet at every start
# The guest's host key is pinned to the VM's name, not to its address, which changes at
# every start (tools/pin-guest-key.sh). Only the pinned key is accepted.
PINS="$HOME/.ssh/devfence_known_hosts"
grep -q "^$VM " "$PINS" 2>/dev/null || { echo "The guest's SSH host key is not pinned yet; run: just pin-guest-key" >&2; exit 1; }
SSH=(ssh -i "$HOME/.ssh/ios-dev_ed25519" -o IdentitiesOnly=yes -o HostKeyAlias="$VM" -o UserKnownHostsFile="$PINS" -o StrictHostKeyChecking=yes)
TARGET="admin@$IP"
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-go or just build-rust" >&2; exit 1; }
POLICY="$ROOT/spec/examples/dev-baseline.yaml"

"${SSH[@]}" "$TARGET" 'mkdir -p ~/devfence-setup && chmod 700 ~/devfence-setup'
COPYFILE_DISABLE=1 tar -cf - -C "$ROOT/guest" configure-dev.sh \
    -C "$ROOT/guest/common" devfence-gw-hosts com.devfence.gw-hosts.plist devfence-watch com.devfence.watch.plist devfence-sim-run \
    -C "$ROOT/guest/dev" claude-safe devfence-test devfence-sim \
    -C "${BIN:h}" devfence -C "${POLICY:h}" dev-baseline.yaml |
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
