#!/bin/zsh
# DEVELOPMENT setup. Run on the HOST, once per guest (again with --replace after the VM
# was recreated). Pins the guest's SSH host key to the VM's name, so that the scripts
# here can check it at whatever address Softnet gives the VM.
#
# The key is written to ~/.ssh/devfence_known_hosts under the name ios-dev. The scripts
# connect with HostKeyAlias=ios-dev, that file only, and strict checking: a guest with
# another key is refused, and nothing is ever accepted without this step.
#
# Where the trust comes from: the key the running VM presents is pinned without a
# question only when it is one you already accepted in ~/.ssh/known_hosts; otherwise its
# fingerprint is shown and you are asked.
# Usage: zsh tools/pin-guest-key.sh [--replace]
set -euo pipefail
VM=ios-dev
PINS="$HOME/.ssh/devfence_known_hosts"
replace=0
case "${1:-}" in
  "") ;;
  --replace) replace=1 ;;
  *) echo "usage: zsh tools/pin-guest-key.sh [--replace]" >&2; exit 2 ;;
esac
(( $# <= 1 )) || { echo "usage: zsh tools/pin-guest-key.sh [--replace]" >&2; exit 2; }

ip=$(tart ip "$VM") || { echo "$VM is not running" >&2; exit 1; }
scan=$(ssh-keyscan -T 5 -t ed25519 "$ip" 2>/dev/null | grep -v '^#' || true)
[[ "$(print -r -- "$scan" | grep -c .)" == 1 ]] || { echo "could not read one Ed25519 host key from $ip" >&2; exit 1; }
type=${${(z)scan}[2]}
key=${${(z)scan}[3]}
[[ "$type" == ssh-ed25519 && "$key" =~ '^[A-Za-z0-9+/=]{60,100}$' ]] || { echo "unexpected answer from $ip" >&2; exit 1; }
entry="$VM $type $key"
fingerprint=$(print -r -- "$entry" | ssh-keygen -lf - | awk '{print $2}')

old=$(grep "^$VM " "$PINS" 2>/dev/null || true)
if [[ "$old" == "$entry" ]]; then
  echo "already pinned: $VM $fingerprint"
  exit 0
fi
if [[ -n "$old" && $replace == 0 ]]; then
  echo "A different key is pinned for $VM. If the VM was recreated, run this again with --replace." >&2
  exit 1
fi
if grep -qF -- " $key" "$HOME/.ssh/known_hosts" 2>/dev/null; then
  echo "The guest at $ip presents a key you accepted before."
else
  echo "The guest at $ip presents a key that is not in ~/.ssh/known_hosts:"
  echo "  $fingerprint"
  echo "Compare it with the guest's own:  ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"
  [[ -t 0 ]] || { echo "Not a terminal; run this yourself to confirm the key." >&2; exit 1; }
  read -r "answer?Pin this key for $VM? [y/N] "
  [[ "$answer" == y || "$answer" == Y ]] || { echo "nothing pinned" >&2; exit 1; }
fi
mkdir -p -m 700 "$HOME/.ssh"
tmp=$(mktemp "$HOME/.ssh/.devfence_known_hosts.XXXXXX")
{ grep -v "^$VM " "$PINS" 2>/dev/null || true; print -r -- "$entry"; } > "$tmp"
chmod 600 "$tmp"
mv "$tmp" "$PINS"
echo "pinned: $VM $fingerprint in $PINS"
