#!/bin/zsh
# Tests tools/release-policy.sh and tools/check-policies.sh in a scratch git repository
# with the example policies and keys made on the spot. Changes nothing in this repository.
# DEVFENCE_IMPL=go (default) or rust picks the binary.
set -uo pipefail
ROOT="${0:A:h:h}"
for d in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do [[ -x $d/openssl ]] && PATH="$d:$PATH"; done
work=$(/usr/bin/mktemp -d -t devfence-policy-test) || exit 1
trap '/bin/rm -rf "$work"' EXIT
fail=0
bad() { echo "FAIL: $*" >&2; fail=1 }
release() { zsh "$ROOT/tools/release-policy.sh" "$@" >"$work/out" 2>&1 }
check() { zsh "$ROOT/tools/check-policies.sh" "$@" >"$work/out" 2>&1 }
yes() { "${@:2}" || { bad "$1"; /usr/bin/sed 's/^/    /' "$work/out" >&2; } }
no()  { "${@:2}" && bad "$1" }
said() { /usr/bin/grep -q -- "$1" "$work/out" || { bad "expected the message: $1"; /usr/bin/sed 's/^/    /' "$work/out" >&2; } }

R="$work/repo"; P="$R/policies"; K="$work/keys"
/bin/mkdir -p "$P" "$K"
git() { /usr/bin/git -C "$R" -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false "$@" }
git init -q
a=$(zsh "$ROOT/tools/new-signing-key.sh" signer-a "$K/a.pem") || exit 1
b=$(zsh "$ROOT/tools/new-signing-key.sh" signer-b "$K/b.pem") || exit 1
print -r -- "# trusted keys of the test" > "$P/trusted-keys"

# --- an empty folder passes
yes "an empty folder must pass" check "$P"

# --- first release
/bin/cp "$ROOT/spec/examples/company-baseline.yaml" "$ROOT/spec/examples/payments-ios-team.yaml" "$P/"
no "signed with a key id that is not trusted" release "$K/a.pem" signer-a "$P/company-baseline.yaml"; said "not in"
print -r -- "$a" >> "$P/trusted-keys"
no "signed with another private key than the trusted one" release "$K/b.pem" signer-a "$P/company-baseline.yaml"; said "is not the key"
no "an overlay was signed before its baseline" release "$K/a.pem" signer-a "$P/payments-ios-team.yaml"
[[ ! -e "$P/payments-ios-team.yaml.sig" ]] || bad "a refused release left a signature file"
yes "release of the baseline" release "$K/a.pem" signer-a "$P/company-baseline.yaml"
no "a folder with an unsigned policy passed" check "$P"; said "no signature file"
yes "release of the overlay" release "$K/a.pem" signer-a "$P/payments-ios-team.yaml"
yes "the signed folder must pass" check "$P"
git add -A; git commit -qm one
first=$(git rev-parse HEAD)
yes "an unchanged folder must pass against its own commit" check "$P" --base "$first"

# --- a change needs a higher serial
/usr/bin/sed -i '' '/host: github.example-company.com/d' "$P/payments-ios-team.yaml"
no "a changed policy with the old signature passed" check "$P"
no "a changed policy was signed without a higher serial" release "$K/a.pem" signer-a "$P/payments-ios-team.yaml"; said "Raise metadata.serial"
# signed by hand, around the release tool: the check against the base must notice
zsh "$ROOT/tools/sign-policy.sh" "$K/a.pem" signer-a "$P/payments-ios-team.yaml"
yes "the folder alone cannot see a serial that was not raised" check "$P"
no "a change without a higher serial passed against the base" check "$P" --base "$first"; said "not higher than 1"
/usr/bin/sed -i '' 's/^  serial: 1$/  serial: 2/' "$P/payments-ios-team.yaml"
yes "release with the raised serial" release "$K/a.pem" signer-a "$P/payments-ios-team.yaml"; said "serial 2"
yes "the new version must pass against the base" check "$P" --base "$first"
git add -A; git commit -qm two
second=$(git rev-parse HEAD)

# --- going back to the old version
git show "$first:policies/payments-ios-team.yaml" > "$P/payments-ios-team.yaml"
git show "$first:policies/payments-ios-team.yaml.sig" > "$P/payments-ios-team.yaml.sig"
yes "the old version still has a valid signature" check "$P"
no "a rollback to the old version passed against the base" check "$P" --base "$second"; said "not higher than 2"
git checkout -q -- policies

# --- what does not belong in the folder
/bin/cp "$K/a.pem" "$P/signer.pem"
no "a private key in the folder passed" check "$P"; said "private key"
/bin/rm "$P/signer.pem"
no "the private key was taken from the policy folder" release "$P/../policies/none.pem" signer-a "$P/company-baseline.yaml"
/bin/cp "$ROOT/spec/examples/dev-baseline.yaml" "$P/"
zsh "$ROOT/tools/sign-policy.sh" "$K/a.pem" signer-a "$P/dev-baseline.yaml"
no "a development policy in the folder passed" check "$P"; said "development policy"
/bin/rm "$P/dev-baseline.yaml"
no "a signature without its policy passed" check "$P"; said "has no policy"
/bin/rm "$P/dev-baseline.yaml.sig"
/bin/cp "$P/company-baseline.yaml" "$P/other-name.yaml"
zsh "$ROOT/tools/sign-policy.sh" "$K/a.pem" signer-a "$P/other-name.yaml"
no "a policy in a file of another name passed" check "$P"; said "not named after"
/bin/rm "$P/other-name.yaml" "$P/other-name.yaml.sig"

# --- a key that is no longer trusted
print -r -- "# trusted keys of the test"$'\n'"$b" > "$P/trusted-keys"
no "policies signed by a removed key passed" check "$P"
git checkout -q -- policies
yes "the folder must pass again at the end" check "$P" --base "$second"

(( fail )) && exit 1
echo "test-policy-tools: ok (release and check accept and refuse as intended)"
