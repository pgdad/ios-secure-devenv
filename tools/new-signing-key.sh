#!/bin/zsh
# Makes an Ed25519 policy signing key and prints its line for a trusted keys file
# (see Signature in spec/policy.md). Needs an openssl with Ed25519 (OpenSSL 3 or newer).
# Usage: tools/new-signing-key.sh <key id> <private-key.pem>
set -euo pipefail
[[ $# == 2 && "$1" =~ '^[a-z0-9][a-z0-9-]{0,62}$' ]] || { echo "usage: $0 <key id> <private-key.pem>" >&2; exit 2 }
[[ ! -e "$2" ]] || { echo "$2 exists; not overwriting" >&2; exit 1 }
( umask 077; openssl genpkey -algorithm ed25519 -out "$2" )
# the raw public key is the last 32 bytes of the DER encoding
print -r -- "$1 $(openssl pkey -in "$2" -pubout -outform DER | tail -c 32 | base64)"
