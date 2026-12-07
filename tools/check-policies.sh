#!/bin/zsh
# Checks a folder of signed policies (policies/README.md):
#   zsh tools/check-policies.sh [<folder>] [--base <git ref>]
# The folder defaults to policies/. For the folder:
#   - trusted-keys exists and no private key is in the folder
#   - every <name>.yaml has its <name>.yaml.sig and passes `devfence policy validate`
#     against trusted-keys; no signature is without its policy
#   - every policy has a serial and its file is named after metadata.name
#   - a production policy allows Bedrock only; a development policy is not kept here
# With --base, also against the folder as it was at that commit:
#   - a policy that changed has a higher serial than it had there
#   - a policy that did not change kept its serial (nothing else could have changed)
# A folder without policies passes. Run in CI and before every package or image build.
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
source "$ROOT/tools/policy-lib.zsh"
dir="$ROOT/policies" base=
while (( $# )); do
  case "$1" in
    --base) base=${2:-}; [[ -n "$base" ]] || { echo "--base needs a value" >&2; exit 2; }; shift ;;
    -*) echo "usage: zsh $0 [<folder>] [--base <git ref>]" >&2; exit 2 ;;
    *) dir=${1:A} ;;
  esac
  shift
done
pick_devfence || exit 1
fail=0
bad() { echo "check-policies: $*" >&2; fail=1 }
[[ -d "$dir" ]] || { echo "check-policies: there is no folder $dir" >&2; exit 1; }
[[ -f "$dir/trusted-keys" ]] || { echo "check-policies: $dir has no trusted-keys file" >&2; exit 1; }
if /usr/bin/grep -rlE -e '-----BEGIN [A-Z ]*PRIVATE KEY-----' "$dir" >/dev/null 2>&1; then
  bad "a private key is in $dir: $(/usr/bin/grep -rlE -e '-----BEGIN [A-Z ]*PRIVATE KEY-----' "$dir" | /usr/bin/tr '\n' ' ')"
fi

policies=("$dir"/*.yaml(N))
for sig in "$dir"/*.yaml.sig(N); do
  [[ -f "${sig%.sig}" ]] || bad "${sig:t} has no policy"
done
typeset -A serials
for policy in $policies; do
  name=${policy:t:r}
  [[ -f "$policy.sig" ]] || { bad "$name: no signature file"; continue; }
  if ! out=$("$BIN" policy validate --trusted-keys "$dir/trusted-keys" "$policy" 2>&1); then
    bad "$name: does not pass:"; print -r -- "$out" | /usr/bin/sed 's/^/    /' >&2; continue
  fi
  # only a development policy passes without its signature being checked (DF-S003)
  if "$BIN" policy validate --no-verify-signature "$policy" >/dev/null 2>&1; then
    bad "$name: a development policy; this folder is for production policies"; continue
  fi
  serial=$(serial_of "$dir" "$name") || { bad "$name: cannot read the serial"; continue; }
  (( serial >= 1 )) || { bad "$name: no serial, or the file is not named after metadata.name"; continue; }
  serials[$name]=$serial
  # a baseline alone may name no agent; then there is nothing to lock
  providers=$("$BIN" policy render --target claude --trusted-keys "$dir/trusted-keys" "$policy" 2>/dev/null | /usr/bin/jq -c '.allowedProviders // empty' 2>/dev/null)
  [[ -z "$providers" || "$providers" == '["bedrock"]' ]] || bad "$name: allows $providers; a production policy must allow Bedrock only"
done

if [[ -n "$base" ]]; then
  /usr/bin/git -C "$dir" rev-parse --verify -q "$base^{commit}" >/dev/null 2>&1 || { echo "check-policies: $base is not a commit" >&2; exit 1; }
  work=$(/usr/bin/mktemp -d -t devfence-policies) || exit 1
  trap '/bin/rm -rf "$work"' EXIT
  folder_at "$base" "$dir" "$work/old"
  for name in ${(k)serials}; do
    [[ -f "$work/old/$name.yaml" ]] || continue          # new since the base
    old=$(serial_of "$work/old" "$name") || { echo "check-policies: note: $name did not pass at $base, so its serial is not compared"; continue; }
    if /usr/bin/cmp -s "$work/old/$name.yaml" "$dir/$name.yaml"; then
      (( serials[$name] == old )) || bad "$name: unchanged but its serial went from $old to $serials[$name]"
    else
      (( serials[$name] > old )) || bad "$name: changed since $base but its serial is $serials[$name], not higher than $old"
    fi
  done
  for old in "$work/old"/*.yaml(N); do
    [[ -f "$dir/${old:t}" ]] || echo "check-policies: note: ${old:t:r} was removed since $base; Macs that accepted it keep its serial on record"
  done
fi
(( fail )) && exit 1
echo "check-policies: ok (${#policies} policies in ${dir}${base:+, serials compared with $base})"
