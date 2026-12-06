#!/bin/zsh
# Checks the host package without root and without installing it: builds it from the
# example production policies (signed here with the test key), looks at what is in it, and
# runs its scripts in their test modes. DEVFENCE_IMPL picks the binary, as for build-pkg.sh.
set -uo pipefail
REPO="${0:A:h:h}"
fail=0
bad() { echo "FAIL: $*" >&2; fail=1 }
for d in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do [[ -x $d/openssl ]] && PATH="$d:$PATH"; done
work=$(mktemp -d)
trap '[[ -d "$work" ]] && rm -r "$work"' EXIT
K="$REPO/conformance/keys/trusted-keys"
DIGEST="registry.example-company.com/macos/ios-dev@sha256:$(printf '0123456789abcdef%.0s' {1..4})"
mkdir "$work/policy"
for p in company-baseline payments-ios-team; do
  cp "$REPO/spec/examples/$p.yaml" "$work/policy/"
  zsh "$REPO/tools/sign-policy.sh" "$REPO/conformance/keys/test-key-a.pem" test-key-a "$work/policy/$p.yaml" >/dev/null || bad "cannot sign $p"
done
build() { zsh "$REPO/host/build-pkg.sh" "$@" }

# --- the arithmetic for the VM network
calc() { zsh "$REPO/host/libexec/bridge-net" --calc "$1" "$2" 2>/dev/null }
[[ "$(calc 192.168.66.129 0xfffffff8)" == "192.168.66.129 192.168.66.128/29" ]] || bad "bridge-net /29"
[[ "$(calc 10.1.2.1 0xffffff00)" == "10.1.2.1 10.1.2.0/24" ]] || bad "bridge-net /24"
[[ "$(calc 10.0.0.9 0xffffffff)" == "10.0.0.9 10.0.0.9/32" ]] || bad "bridge-net /32"
calc 10.0.0.9 0xff00ff00 >/dev/null && bad "bridge-net accepted a mask that is not a prefix"
calc 10.0.0 0xffffff00 >/dev/null && bad "bridge-net accepted a bad address"

# --- refusals of the build
build payments-ios-team "$work/policy" "$K" "registry.example-company.com/macos/ios-dev:1.0" >/dev/null 2>&1 && bad "an image named by a tag was accepted"
build payments-ios-team "$work/policy" "$K" ios-dev >/dev/null 2>&1 && bad "an image equal to the VM name was accepted"
cp -R "$work/policy" "$work/tampered"; echo "# changed" >> "$work/tampered/company-baseline.yaml"
build payments-ios-team "$work/tampered" "$K" "$DIGEST" >/dev/null 2>&1 && bad "a tampered policy was packed"
mkdir "$work/dev"; cp "$REPO/spec/examples/dev-baseline.yaml" "$work/dev/"
zsh "$REPO/tools/sign-policy.sh" "$REPO/conformance/keys/test-key-a.pem" test-key-a "$work/dev/dev-baseline.yaml" >/dev/null
build dev-baseline "$work/dev" "$K" "$DIGEST" >/dev/null 2>&1 && bad "the development policy was packed"

# --- the package
build payments-ios-team "$work/policy" "$K" "$DIGEST" >/dev/null || bad "the package does not build"
pkg=("$REPO"/host/build/devfence-host-*.pkg(N))
if (( ${#pkg} == 1 )); then
  /usr/sbin/pkgutil --expand-full "$pkg[1]" "$work/expanded" || bad "the package does not expand"
  payload="$work/expanded/Payload"
  want="Library/DevFence/helpers/basic-from-keychain
Library/DevFence/helpers/negotiate
Library/DevFence/host.conf
Library/DevFence/libexec/bridge-net
Library/DevFence/libexec/pf-sync
Library/DevFence/policy/company-baseline.yaml
Library/DevFence/policy/company-baseline.yaml.sig
Library/DevFence/policy/payments-ios-team.yaml
Library/DevFence/policy/payments-ios-team.yaml.sig
Library/DevFence/trusted-keys
Library/DevFence/uninstall.sh
Library/LaunchDaemons/com.devfence.pf-sync.plist
usr/local/bin/devfence
usr/local/bin/devfence-up"
  got=$(cd "$payload" && /usr/bin/find . -type f | /usr/bin/sed 's|^\./||' | LC_ALL=C /usr/bin/sort)
  [[ "$got" == "$want" ]] || { bad "the package holds other files than expected"; diff <(print -r -- "$want") <(print -r -- "$got") >&2; }
  [[ -z "$(/usr/bin/find "$payload" -perm +022)" ]] || bad "a packed file is writable by group or others"
  [[ -x "$work/expanded/Scripts/postinstall" ]] || bad "no postinstall script"
  /usr/bin/plutil -lint -s "$payload/Library/LaunchDaemons/com.devfence.pf-sync.plist" || bad "the daemon plist is not valid"
  # nothing of the development setup or of a subscription may be packed
  if grep -rnEi 'anthropic\.com|claude\.ai|CLAUDE_CODE_OAUTH_TOKEN|ANTHROPIC_API_KEY|no-verify-signature|dev-baseline' "$payload/Library" "$payload/usr/local/bin/devfence-up" "$work/expanded/Scripts"; then
    bad "a development or subscription reference in the package"
  fi

  # --- the scripts, run from the package's own files
  staged="$payload/Library/DevFence"
  export DEVFENCE_BIN="$payload/usr/local/bin/devfence"
  rules=$(zsh "$staged/libexec/pf-sync" --print "$staged" 10.1.2.1 0xfffffff8) || bad "pf-sync --print fails"
  [[ "$rules" == *'vm_net = "10.1.2.0/29"'* && "$rules" == *'to $host_ip port 3128'* && "$rules" == *'block drop in quick on bridge100 inet from $vm_net to any'* ]] || bad "pf-sync prints unexpected rules"
  mkdir "$work/bin"
  printf '#!/bin/sh\n[ "$1" = list ] && echo "[]"\nexit 0\n' > "$work/bin/tart"; chmod 755 "$work/bin/tart"
  plan=$(PATH="$work/bin:$PATH" DEVFENCE_ROOT="$staged" zsh "$payload/usr/local/bin/devfence-up" --dry-run) || bad "devfence-up --dry-run fails"
  [[ "$plan" == *"VM ios-dev (missing)"* && "$plan" == *'"pull"'* && "$plan" == *"$DIGEST"* && "$plan" == *"--upstream-auth-helper $staged/helpers/negotiate"* ]] || bad "devfence-up --dry-run prints an unexpected plan"
  echo "# changed" >> "$staged/policy/company-baseline.yaml"
  zsh "$staged/libexec/pf-sync" --print "$staged" 10.1.2.1 0xfffffff8 >/dev/null 2>&1 && bad "pf-sync rendered rules from a tampered policy"
  PATH="$work/bin:$PATH" DEVFENCE_ROOT="$staged" zsh "$payload/usr/local/bin/devfence-up" --dry-run >/dev/null 2>&1 && bad "devfence-up went on with a tampered policy"
else
  bad "expected one package in host/build"
fi
(( fail )) && exit 1
echo "check-host: ok (package builds, holds the expected files, scripts refuse a tampered policy)"
