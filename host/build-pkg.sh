#!/bin/zsh
# FINAL product. Builds the host package that MDM installs on a developer Mac:
#   zsh host/build-pkg.sh <policy name> <policy folder> <trusted keys> [<upstream CA>]
# The policy folder is as for images/stage.sh; the signatures are verified before anything
# is packed. The policy must name the VM image (vm.image), pinned by digest.
# Environment: DEVFENCE_IMPL=go (default) or rust; VM_NAME (ios-dev); BRIDGE (bridge100);
# PKG_SIGN_IDENTITY, a "Developer ID Installer" identity (without it the package is unsigned).
# Result: host/build/devfence-host-<version>.pkg
set -euo pipefail
REPO="${0:A:h:h}"
[[ $# == 3 || $# == 4 ]] || { echo "usage: zsh $0 <policy name> <policy folder> <trusted keys> [<upstream CA>]" >&2; exit 2; }
name=$1; policies=${2:A}; keys=${3:A}; ca=${4:-}
vm=${VM_NAME:-ios-dev}; bridge=${BRIDGE:-bridge100}
[[ "$name" =~ '^[a-z][a-z0-9-]{0,62}$' ]] || { echo "bad policy name" >&2; exit 2; }
[[ "$bridge" =~ '^bridge[0-9]{1,4}$' ]] || { echo "bad bridge" >&2; exit 2; }
[[ "$vm" =~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$' ]] || { echo "bad VM name" >&2; exit 2; }
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$REPO/go/bin/devfence" ;;
  rust) BIN="$REPO/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }

# the policy must verify and be Bedrock only before anything is packed
"$BIN" policy validate --trusted-keys "$keys" "$policies/$name.yaml"
[[ "$("$BIN" policy render --target claude --trusted-keys "$keys" "$policies/$name.yaml" | /usr/bin/jq -c .allowedProviders)" == '["bedrock"]' ]] || { echo "the policy is not Bedrock only" >&2; exit 1; }
image=$("$BIN" policy render --target vm --trusted-keys "$keys" "$policies/$name.yaml" | /usr/bin/jq -r '.image // empty')
[[ -n "$image" ]] || { echo "the policy names no VM image (vm.image in the baseline)" >&2; exit 1; }
upstream=$("$BIN" policy render --target gw --trusted-keys "$keys" "$policies/$name.yaml" | /usr/bin/jq -c '.upstream // {}')
auth=$(print -r -- "$upstream" | /usr/bin/jq -r '.authType // "none"')
url=$(print -r -- "$upstream" | /usr/bin/jq -r '.url // ""')
if [[ "$url" == https://* ]]; then
  [[ -s "$ca" ]] || { echo "the identity proxy uses https; give its CA (PEM) as the fourth argument" >&2; exit 1; }
fi
if [[ "$auth" == kerberos ]]; then
  [[ -x "$REPO/gateway/helpers/negotiate" ]] || { echo "the policy uses Kerberos; run just build-helpers first" >&2; exit 1; }
fi

build="$REPO/host/build"
[[ -d "$build" ]] && rm -r "$build"
root="$build/root"; lib="$root/Library/DevFence"
mkdir -p "$root/usr/local/bin" "$lib/policy" "$lib/helpers" "$lib/libexec" "$root/Library/LaunchDaemons" "$build/scripts"
install -m 755 "$BIN" "$root/usr/local/bin/devfence"
install -m 755 "$REPO/host/bin/devfence-up" "$root/usr/local/bin/devfence-up"
install -m 755 "$REPO/host/libexec/pf-sync" "$REPO/host/libexec/bridge-net" "$lib/libexec/"
install -m 755 "$REPO/host/uninstall.sh" "$lib/uninstall.sh"
install -m 644 "$keys" "$lib/trusted-keys"
install -m 644 "$policies"/*.yaml "$policies"/*.yaml.sig "$lib/policy/"
install -m 755 "$REPO/gateway/helpers/basic-from-keychain" "$lib/helpers/"
[[ -x "$REPO/gateway/helpers/negotiate" ]] && install -m 755 "$REPO/gateway/helpers/negotiate" "$lib/helpers/"
[[ "$url" == https://* ]] && install -m 644 "$ca" "$lib/upstream-ca.pem"
install -m 644 "$REPO/host/com.devfence.pf-sync.plist" "$root/Library/LaunchDaemons/"
install -m 755 "$REPO/host/scripts/postinstall" "$build/scripts/postinstall"
printf 'policy=%s\nvm=%s\nbridge=%s\n' "$name" "$vm" "$bridge" > "$lib/host.conf"
chmod 644 "$lib/host.conf"
/usr/bin/xattr -cr "$root"

version=$("$BIN" version | /usr/bin/awk '{print $2}')
pkg="$build/devfence-host-$version.pkg"
sign=()
[[ -n "${PKG_SIGN_IDENTITY:-}" ]] && sign=(--sign "$PKG_SIGN_IDENTITY")
/usr/bin/pkgbuild --quiet --root "$root" --scripts "$build/scripts" --identifier com.devfence.host --version "$version" \
  --ownership recommended --install-location / "${sign[@]}" "$pkg"
echo "built $pkg for policy $name (VM $vm from $image, identity proxy auth $auth${sign:+, signed})"
