#!/bin/zsh
# Signs a new version of a policy in a policy folder (policies/README.md has the workflow):
#   zsh tools/release-policy.sh <private-key.pem> <key id> <policy.yaml>
# The folder of the policy holds the trusted keys file `trusted-keys`. Before the
# signature file is written, all of this must hold; otherwise nothing is changed:
#   - the file is named after the policy: <metadata.name>.yaml
#   - the key id is in the trusted keys, and the private key is that key
#   - the policy passes `devfence policy validate` with the new signature (for an
#     overlay, its baseline must be signed and valid already)
#   - a production policy allows Bedrock only
#   - if the policy differs from the last committed version, its serial is higher
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
source "$ROOT/tools/policy-lib.zsh"
[[ $# == 3 && "$2" =~ '^[a-z0-9][a-z0-9-]{0,62}$' && "$3" == *.yaml ]] || { echo "usage: zsh $0 <private-key.pem> <key id> <policy.yaml>" >&2; exit 2; }
key=$1; id=$2; policy=${3:A}
dir=${policy:h}; name=${policy:t:r}
stop() { echo "release-policy: $*" >&2; exit 1 }
pick_devfence || exit 1
for d in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do [[ -x $d/openssl ]] && PATH="$d:$PATH"; done
[[ -f "$policy" ]] || stop "there is no $policy"
[[ -r "$key" ]] || stop "cannot read the private key $key"
[[ "${key:A:h}" != "$dir" ]] || stop "the private key is inside the policy folder; keep it out of the repository"
[[ -f "$dir/trusted-keys" ]] || stop "$dir has no trusted-keys file"

public=$(openssl pkey -in "$key" -pubout -outform DER 2>/dev/null | /usr/bin/tail -c 32 | /usr/bin/base64)
trusted=$(/usr/bin/awk -v k="$id" '$1 == k {print $2}' "$dir/trusted-keys")
[[ -n "$trusted" ]] || stop "key id $id is not in $dir/trusted-keys"
[[ -n "$public" && "$public" == "$trusted" ]] || stop "the private key is not the key that $dir/trusted-keys names $id"

# everything is judged in a copy of the folder, so a refusal leaves the folder as it was
work=$(/usr/bin/mktemp -d -t devfence-release) || exit 1
trap '/bin/rm -rf "$work"' EXIT
/bin/mkdir "$work/new"
/bin/cp "$dir"/*.yaml "$dir/trusted-keys" "$work/new/"
sigs=("$dir"/*.yaml.sig(N))
(( ${#sigs} )) && /bin/cp $sigs "$work/new/"
zsh "$ROOT/tools/sign-policy.sh" "$key" "$id" "$work/new/$name.yaml" || stop "signing failed"
if ! "$BIN" policy validate --trusted-keys "$work/new/trusted-keys" "$work/new/$name.yaml"; then
  stop "the policy does not pass; nothing was signed"
fi
serial=$(serial_of "$work/new" "$name") || stop "cannot read the policy's serial"
(( serial >= 1 )) || stop "the policy has no serial, or its file is not named after metadata.name ($name)"
# only a development policy passes without its signature being checked (DF-S003)
if ! "$BIN" policy validate --no-verify-signature "$work/new/$name.yaml" >/dev/null 2>&1; then
  providers=$("$BIN" policy render --target claude --trusted-keys "$work/new/trusted-keys" "$work/new/$name.yaml" 2>/dev/null | /usr/bin/jq -c '.allowedProviders // empty' 2>/dev/null)
  [[ -z "$providers" || "$providers" == '["bedrock"]' ]] || stop "a production policy must allow Bedrock only; this one allows $providers"
fi

# against the last committed version
if /usr/bin/git -C "$dir" rev-parse --verify -q HEAD >/dev/null 2>&1 && /usr/bin/git -C "$dir" cat-file -e "HEAD:./$name.yaml" 2>/dev/null; then
  folder_at HEAD "$dir" "$work/old"
  if ! /usr/bin/cmp -s "$work/old/$name.yaml" "$policy"; then
    if old=$(serial_of "$work/old" "$name"); then
      (( serial > old )) || stop "the policy changed but its serial is still $serial; the committed version has $old. Raise metadata.serial."
    else
      echo "release-policy: note: the committed version of $name does not pass with its signature, so its serial is not compared"
    fi
  fi
fi

/bin/cp "$work/new/$name.yaml.sig" "$policy.sig"
echo "release-policy: signed $name, serial $serial, with key $id"
echo "release-policy: next: zsh tools/check-policies.sh ${dir}, then commit $name.yaml and $name.yaml.sig together"
