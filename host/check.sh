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
DIGEST="registry.example-company.com/macos/ios-dev@sha256:$(printf '0123456789abcdef%.0s' {1..4})"   # as in the example baseline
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

# --- finding the VM's bridge
T="$work/vmb"; mkdir "$T"
cat > "$T/ps" <<'END'
  100     1 /sbin/launchd
  200   150 /opt/homebrew/Cellar/tart/2.42.0/libexec/tart.app/Contents/MacOS/tart run other --net-softnet
  201   200 /opt/homebrew/bin/softnet --vm-fd 0 --vm-mac-address 0A:C0:BF:74:67:94 --block 0.0.0.0/0
  300   150 /opt/homebrew/Cellar/tart/2.42.0/libexec/tart.app/Contents/MacOS/tart run ios-dev --net-softnet-block=0.0.0.0/0
  301   300 /opt/homebrew/bin/softnet --vm-fd 0 --vm-mac-address 76:d8:5d:31:eb:05 --block 0.0.0.0/0
  400   150 /opt/homebrew/Cellar/tart/2.42.0/libexec/tart.app/Contents/MacOS/tart run --no-graphics --net-softnet leased
  401   400 /opt/homebrew/bin/softnet --vm-fd 0 --vm-mac-address 6e:0e:fe:95:7e:e8
  500   150 /usr/bin/ssh run ios-dev2
  501   150 /opt/homebrew/bin/softnet --vm-fd 0 --vm-mac-address 11:11:11:11:11:11
END
printf '%%%%\nvm1 1 a:c0:bf:74:67:94 10.9.9.2\nvm2 1 76:d8:5d:31:eb:05 10.1.2.2\n' > "$T/reserved"
cat > "$T/leases" <<'END'
{
	name=old
	ip_address=10.1.2.3
	hw_address=1,6e:e:fe:95:7e:e8
	identifier=1,6e:e:fe:95:7e:e8
	lease=0x10
}
{
	name=new
	ip_address=10.9.9.3
	hw_address=1,6e:e:fe:95:7e:e8
	identifier=1,6e:e:fe:95:7e:e8
	lease=0x20
}
{
	name=stale
	ip_address=192.168.64.2
	hw_address=1,76:d8:5d:31:eb:5
	identifier=1,76:d8:5d:31:eb:5
	lease=0x99
}
END
printf 'bridge100 10.1.2.1 0xfffffff8\nbridge101 10.9.9.1 0xfffffff8\n' > "$T/bridges"
vmb() { zsh "$REPO/host/libexec/vm-bridge" --from "$T/ps" "$T/reserved" "$T/leases" "${2:-$T/bridges}" "$1" 2>/dev/null }
[[ "$(vmb ios-dev)" == "bridge100 10.1.2.1 10.1.2.0/29" ]] || bad "vm-bridge: reserved address on the first bridge"
[[ "$(vmb other)" == "bridge101 10.9.9.1 10.9.9.0/29" ]] || bad "vm-bridge: second VM on the second bridge"
[[ "$(vmb leased)" == "bridge101 10.9.9.1 10.9.9.0/29" ]] || bad "vm-bridge: the newest lease must win"
vmb ios-dev2 >/dev/null && bad "vm-bridge found a VM that is not a tart process"
vmb missing >/dev/null && bad "vm-bridge found a VM that does not run"
printf 'bridge101 10.9.9.1 0xfffffff8\n' > "$T/one"
vmb ios-dev "$T/one" >/dev/null && bad "vm-bridge named a bridge that does not hold the VM's address"
vmb 'bad name' >/dev/null && bad "vm-bridge accepted a bad VM name"

# --- refusals of the build
mkdir "$work/noimage"
/usr/bin/sed -e '/^vm:$/d' -e '/^  image: /d' "$REPO/spec/examples/company-baseline.yaml" > "$work/noimage/company-baseline.yaml"
cp "$REPO/spec/examples/payments-ios-team.yaml" "$work/noimage/"
for p in company-baseline payments-ios-team; do zsh "$REPO/tools/sign-policy.sh" "$REPO/conformance/keys/test-key-a.pem" test-key-a "$work/noimage/$p.yaml" >/dev/null; done
build payments-ios-team "$work/noimage" "$K" >/dev/null 2>&1 && bad "a policy that names no image was packed"
cp -R "$work/policy" "$work/tampered"; echo "# changed" >> "$work/tampered/company-baseline.yaml"
build payments-ios-team "$work/tampered" "$K" >/dev/null 2>&1 && bad "a tampered policy was packed"
mkdir "$work/dev"; cp "$REPO/spec/examples/dev-baseline.yaml" "$work/dev/"
zsh "$REPO/tools/sign-policy.sh" "$REPO/conformance/keys/test-key-a.pem" test-key-a "$work/dev/dev-baseline.yaml" >/dev/null
build dev-baseline "$work/dev" "$K" >/dev/null 2>&1 && bad "the development policy was packed"

# --- the package
build payments-ios-team "$work/policy" "$K" >/dev/null || bad "the package does not build"
pkg=("$REPO"/host/build/devfence-host-*.pkg(N))
if (( ${#pkg} == 1 )); then
  /usr/sbin/pkgutil --expand-full "$pkg[1]" "$work/expanded" || bad "the package does not expand"
  payload="$work/expanded/Payload"
  want="Library/DevFence/helpers/basic-from-keychain
Library/DevFence/helpers/negotiate
Library/DevFence/host.conf
Library/DevFence/libexec/bridge-net
Library/DevFence/libexec/pf-sync
Library/DevFence/libexec/vm-bridge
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
  /usr/bin/grep -q bridge "$payload/Library/DevFence/host.conf" && bad "host.conf names a bridge; it is looked up at run time"
  /usr/bin/grep -q image "$payload/Library/DevFence/host.conf" && bad "host.conf names an image; only the signed policy may"
  [[ -x "$work/expanded/Scripts/postinstall" ]] || bad "no postinstall script"
  /usr/bin/plutil -lint -s "$payload/Library/LaunchDaemons/com.devfence.pf-sync.plist" || bad "the daemon plist is not valid"
  # nothing of the development setup or of a subscription may be packed
  if grep -rnEi 'anthropic\.com|claude\.ai|CLAUDE_CODE_OAUTH_TOKEN|ANTHROPIC_API_KEY|no-verify-signature|dev-baseline' "$payload/Library" "$payload/usr/local/bin/devfence-up" "$work/expanded/Scripts"; then
    bad "a development or subscription reference in the package"
  fi

  # --- the scripts, run from the package's own files
  staged="$payload/Library/DevFence"
  export DEVFENCE_BIN="$payload/usr/local/bin/devfence"
  # what postinstall does: accept the packed policy into the serial record
  [[ -e "$staged/state" ]] && bad "the package holds the serial record; an old package could then lower it"
  grep -q 'policy accept --min-serials "$ROOT/state/min-serials"' "$work/expanded/Scripts/postinstall" || bad "postinstall does not accept the policy into the serial record"
  zsh "$staged/libexec/pf-sync" --print "$staged" bridge101 10.1.2.1 0xfffffff8 >/dev/null 2>&1 && bad "pf-sync rendered rules without a serial record"
  mkdir "$staged/state"
  "$DEVFENCE_BIN" policy accept --min-serials "$staged/state/min-serials" --trusted-keys "$staged/trusted-keys" "$staged/policy/payments-ios-team.yaml" || bad "the packed policy is not accepted"
  [[ "$(<"$staged/state/min-serials")" == $'company-baseline 1\npayments-ios-team 1' ]] || bad "unexpected serial record"
  rules=$(zsh "$staged/libexec/pf-sync" --print "$staged" bridge101 10.1.2.1 0xfffffff8) || bad "pf-sync --print fails"
  [[ "$rules" == *'vm_net = "10.1.2.0/29"'* && "$rules" == *'to $host_ip port 3128'* && "$rules" == *'block drop in quick on bridge101 inet from $vm_net to any'* ]] || bad "pf-sync prints unexpected rules"
  mkdir "$work/bin"
  printf '#!/bin/sh\n[ "$1" = list ] && echo "[]"\nexit 0\n' > "$work/bin/tart"; chmod 755 "$work/bin/tart"
  plan=$(PATH="$work/bin:$PATH" DEVFENCE_ROOT="$staged" zsh "$payload/usr/local/bin/devfence-up" --dry-run) || bad "devfence-up --dry-run fails"
  [[ "$plan" == *"VM ios-dev (missing)"* && "$plan" == *'"pull"'* && "$plan" == *"$DIGEST"* && "$plan" == *"--upstream-auth-helper $staged/helpers/negotiate"* ]] || bad "devfence-up --dry-run prints an unexpected plan"
  # rollback: this Mac has already accepted a newer baseline
  print -r -- $'company-baseline 2\npayments-ios-team 1' > "$staged/state/min-serials"
  zsh "$staged/libexec/pf-sync" --print "$staged" bridge101 10.1.2.1 0xfffffff8 >/dev/null 2>&1 && bad "pf-sync rendered rules from a rolled-back policy"
  PATH="$work/bin:$PATH" DEVFENCE_ROOT="$staged" zsh "$payload/usr/local/bin/devfence-up" --dry-run >/dev/null 2>&1 && bad "devfence-up went on with a rolled-back policy"
  "$DEVFENCE_BIN" policy accept --min-serials "$staged/state/min-serials" --trusted-keys "$staged/trusted-keys" "$staged/policy/payments-ios-team.yaml" >/dev/null 2>&1 && bad "a rolled-back policy was accepted"
  print -r -- $'company-baseline 1\npayments-ios-team 1' > "$staged/state/min-serials"
  echo "# changed" >> "$staged/policy/company-baseline.yaml"
  zsh "$staged/libexec/pf-sync" --print "$staged" bridge101 10.1.2.1 0xfffffff8 >/dev/null 2>&1 && bad "pf-sync rendered rules from a tampered policy"
  PATH="$work/bin:$PATH" DEVFENCE_ROOT="$staged" zsh "$payload/usr/local/bin/devfence-up" --dry-run >/dev/null 2>&1 && bad "devfence-up went on with a tampered policy"
else
  bad "expected one package in host/build"
fi
(( fail )) && exit 1
echo "check-host: ok (package builds, holds the expected files, scripts refuse a tampered or rolled-back policy)"
