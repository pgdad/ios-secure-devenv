#!/bin/zsh
# Signs a policy file: writes <policy>.sig in the devfence-signature-v1 format
# (see Signature in spec/policy.md). Needs an openssl with Ed25519 (OpenSSL 3 or newer).
# Usage: tools/sign-policy.sh <private-key.pem> <key id> <policy.yaml>
set -euo pipefail
[[ $# == 3 && "$2" =~ '^[a-z0-9][a-z0-9-]{0,62}$' ]] || { echo "usage: $0 <private-key.pem> <key id> <policy.yaml>" >&2; exit 2 }
message=$(mktemp)
trap 'rm -f "$message"' EXIT
{ printf 'devfence-policy-v1\n'; cat "$3" } > "$message"
signature=$(openssl pkeyutl -sign -rawin -inkey "$1" -in "$message" | base64 | tr -d '\n')
[[ ${#signature} == 88 ]] || { echo "signing failed" >&2; exit 1 }
printf 'devfence-signature-v1\nkey: %s\nsignature: %s\n' "$2" "$signature" > "$3.sig"
