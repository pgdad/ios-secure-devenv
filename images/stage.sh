#!/bin/zsh
# FINAL product, image build. Run on the HOST. Gathers everything the guest image needs
# into images/build/stage (git-ignored), which Packer copies into the guest.
#   zsh images/stage.sh <policy name> <policy folder> <trusted keys> [<CA bundle>]
# The policy folder holds <name>.yaml and <name>.yaml.sig, and the baseline and its .sig
# if the policy extends one. The signatures are verified here, before anything is staged.
# CLAUDE_BIN names the Claude Code binary to ship (default: the one on PATH).
# DEVFENCE_IMPL=go (default) or rust picks the devfence binary.
# Nothing from guest/dev is staged.
set -euo pipefail
ROOT="${0:A:h:h}"
[[ $# == 3 || $# == 4 ]] || { echo "usage: zsh $0 <policy name> <policy folder> <trusted keys> [<CA bundle>]" >&2; exit 2; }
name=$1; policies=${2:A}; keys=${3:A}; ca=${4:-}
[[ "$name" =~ '^[a-z][a-z0-9-]{0,62}$' ]] || { echo "bad policy name" >&2; exit 2; }
case "${DEVFENCE_IMPL:-go}" in
  go)   BIN="$ROOT/go/bin/devfence" ;;
  rust) BIN="$ROOT/rust/target/release/devfence" ;;
  *)    echo "DEVFENCE_IMPL must be go or rust" >&2; exit 1 ;;
esac
[[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; exit 1; }
claude=${CLAUDE_BIN:-$(command -v claude || true)}
[[ -n "$claude" && -f "${claude:A}" ]] || { echo "no Claude Code binary; set CLAUDE_BIN" >&2; exit 1; }
claude=${claude:A}

# the policy must verify and must be a Bedrock policy before anything is staged
"$BIN" policy validate --trusted-keys "$keys" "$policies/$name.yaml"
settings=$("$BIN" policy render --target claude --trusted-keys "$keys" "$policies/$name.yaml")
[[ "$(print -r -- "$settings" | /usr/bin/jq -c .allowedProviders)" == '["bedrock"]' ]] || { echo "the policy is not Bedrock only" >&2; exit 1; }
needs_ca=$(print -r -- "$settings" | /usr/bin/jq -r '.env.NODE_EXTRA_CA_CERTS // empty')
if [[ -n "$needs_ca" ]]; then
  [[ -s "$ca" ]] || { echo "the policy names the CA bundle $needs_ca; give the PEM file as the fourth argument" >&2; exit 1; }
fi

stage="$ROOT/images/build/stage"
[[ -d "$stage" ]] && rm -r "$stage"
mkdir -p "$stage/policy"
cp "$BIN" "$stage/devfence"
cp "$claude" "$stage/claude"
cp "$keys" "$stage/trusted-keys"
cp "$policies"/*.yaml "$policies"/*.yaml.sig "$stage/policy/"
[[ -n "$needs_ca" ]] && cp "$ca" "$stage/ca.pem"
cp "$ROOT/guest/final/install.sh" "$ROOT/guest/final/claude-safe" "$ROOT/guest/final/devfence-test" "$ROOT/guest/final/devfence-sim" "$ROOT/guest/final/devfence-doctor" "$stage/"
cp "$ROOT/guest/common/devfence-sim-run" "$stage/"
cp "$ROOT/guest/common/devfence-gw-hosts" "$ROOT/guest/common/com.devfence.gw-hosts.plist" "$stage/"
cp "$ROOT/guest/common/devfence-watch" "$ROOT/guest/common/com.devfence.watch.plist" "$stage/"
cp "$ROOT/images/base.sh" "$ROOT/images/check-pins.sh" "$ROOT/images/pins" "$ROOT/images/finish.sh" "$stage/"
echo "staged for policy $name in $stage:"
ls -1 "$stage" "$stage/policy"
