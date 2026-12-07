#!/bin/zsh
# DEVELOPMENT setup. Run on the HOST. Gathers the audit records and writes one bundle of
# JSON lines (spec/audit.md):
#   - the gateway log that `just up` appends to ~/Library/Logs/DevFence/gateway.jsonl
#   - the nono sessions of user dev in the guest, fetched over SSH
#   - the watch daemon's log in the guest (agents it ended outside the sandbox), same way
# Usage: zsh tools/audit-collect.sh [--since <time>] [--until <time>]   (times as in spec/audit.md)
# The bundle path is printed at the end. DEVFENCE_IMPL=go (default) or rust picks the binary.
set -euo pipefail
ROOT="${0:A:h:h}"
VM=ios-dev
LOGS="$HOME/Library/Logs/DevFence"
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }

mkdir -p -m 700 "$LOGS"
sessions=$(mktemp -d "$LOGS/nono-sessions.XXXXXX")
trap '[[ -d "$sessions" ]] && rm -r "$sessions"' EXIT

# One SSH call: the guest writes every session as <id>.json into a temporary folder, adds
# the watch log in a subfolder, and sends it all back as a tar stream.
# The guest's host key is pinned to the VM's name, not to its address, which changes at
# every start (tools/pin-guest-key.sh). Only the pinned key is accepted.
PINS="$HOME/.ssh/devfence_known_hosts"
grep -q "^$VM " "$PINS" 2>/dev/null || { echo "The guest's SSH host key is not pinned yet; run: just pin-guest-key" >&2; exit 1; }
ip=$(tart ip "$VM")
ssh -i "$HOME/.ssh/ios-dev_ed25519" -o IdentitiesOnly=yes -o BatchMode=yes -o HostKeyAlias="$VM" -o UserKnownHostsFile="$PINS" -o StrictHostKeyChecking=yes "dev@$ip" /bin/zsh -s <<'REMOTE' | tar -C "$sessions" -xf -
set -euo pipefail
nono=/opt/homebrew/bin/nono
d=$(mktemp -d)
for id in $($nono -s audit list --json | /usr/bin/jq -r '.[].session_id'); do
  [[ "$id" =~ '^[0-9a-f]{1,64}$' ]] || continue
  $nono -s audit show "$id" --json > "$d/$id.json"
done
if [[ -r /var/log/devfence-watch.jsonl ]]; then
  mkdir "$d/watch"
  cp /var/log/devfence-watch.jsonl "$d/watch/watch.jsonl"
fi
tar -C "$d" -cf - .
[[ -d "$d" ]] && rm -r "$d"
REMOTE

inputs=(--nono-dir "$sessions")
if [[ -s "$LOGS/gateway.jsonl" ]]; then
  inputs=(--gateway-log "$LOGS/gateway.jsonl" "${inputs[@]}")
else
  echo "no gateway log at $LOGS/gateway.jsonl; exporting nono sessions only" >&2
fi
if [[ -s "$sessions/watch/watch.jsonl" ]]; then
  inputs+=(--watch-log "$sessions/watch/watch.jsonl")
fi
bundle="$LOGS/audit-$(date -u +%Y%m%dT%H%M%SZ).jsonl"
( umask 077; "$BIN" audit export "${inputs[@]}" "$@" > "$bundle" )
echo "$(wc -l < "$bundle" | tr -d ' ') records in $bundle ($(grep -c '^{"source":"watch"' "$bundle" || true) from the watch log)"
