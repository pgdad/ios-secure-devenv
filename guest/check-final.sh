#!/bin/zsh
# Fails if the final product could allow a Claude subscription, an API key or a
# non-Bedrock provider. It checks the files under guest/final and gateway/final, and what
# devfence renders from the production example policies (signed here with a test key).
# Run in CI and before every image build. DEVFENCE_BIN picks the binary (default: Go build).
set -uo pipefail
ROOT="${0:A:h:h}"
BIN="${DEVFENCE_BIN:-$ROOT/go/bin/devfence}"
fail=0
bad() { echo "FAIL: $*" >&2; fail=1 }
[[ -d $ROOT/guest/final ]] || { echo "guest/final missing" >&2; exit 1; }
[[ -x $BIN ]] || { echo "$BIN is not built; run just build-go" >&2; exit 1; }

# signing needs an openssl with Ed25519; the system LibreSSL is too old
for d in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do [[ -x $d/openssl ]] && PATH="$d:$PATH"; done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/policy" "$work/out"
for p in company-baseline payments-ios-team; do
  cp "$ROOT/spec/examples/$p.yaml" "$work/policy/"
  zsh "$ROOT/tools/sign-policy.sh" "$ROOT/conformance/keys/test-key-a.pem" test-key-a "$work/policy/$p.yaml" || bad "cannot sign $p"
  for t in nono-agent nono-test claude gw; do
    "$BIN" policy render --target $t --trusted-keys "$ROOT/conformance/keys/trusted-keys" "$work/policy/$p.yaml" > "$work/out/$p.$t.json" \
      || bad "cannot render $t from $p"
  done
  [[ "$(jq -c '.allowedProviders' "$work/out/$p.claude.json")" == '["bedrock"]' ]] || bad "$p: allowedProviders must be exactly [\"bedrock\"]"
  [[ "$(jq -r '.env.CLAUDE_CODE_USE_BEDROCK' "$work/out/$p.claude.json")" == 1 ]] || bad "$p: CLAUDE_CODE_USE_BEDROCK must be 1"
  host_ok='test("^bedrock-runtime\\.[a-z0-9-]+\\.amazonaws\\.com$") or test("example-company\\.com$") or . == "ocsp.apple.com"'
  for t in nono-agent nono-test; do
    jq -e ".network.allow_domain | all($host_ok)" "$work/out/$p.$t.json" >/dev/null || bad "$p $t: allow_domain has a host that is not Bedrock, Apple OCSP or a company host"
  done
  jq -e "[.viaProxy[], .direct[].host] | all($host_ok)" "$work/out/$p.gw.json" >/dev/null || bad "$p gw: a host is not Bedrock, Apple OCSP or a company host"
done

targets=("$ROOT"/guest/final/* "$ROOT"/gateway/final/*(N) "$ROOT"/guest/common/* "$work"/out/*)
pattern='anthropic\.com|claude\.ai|claude\.com|CLAUDE_CODE_OAUTH_TOKEN|ANTHROPIC_API_KEY|ANTHROPIC_AUTH_TOKEN|forceLoginMethod|forceLoginOrgUUID|setup-token|claude-token|"anthropic"|DEVFENCE_USE_TOKEN|DEVFENCE_NO_TOKEN|\.credentials\.json|/login'
if grep -nEi "$pattern" "${targets[@]}"; then bad "subscription or API-key reference in final files or rendered output"; fi

# the development policy must not be usable as a production policy
cp "$ROOT/spec/examples/dev-baseline.yaml" "$work/policy/"
sed -i '' 's/environment: development/environment: production/' "$work/policy/dev-baseline.yaml"
zsh "$ROOT/tools/sign-policy.sh" "$ROOT/conformance/keys/test-key-a.pem" test-key-a "$work/policy/dev-baseline.yaml"
if "$BIN" policy validate --trusted-keys "$ROOT/conformance/keys/trusted-keys" "$work/policy/dev-baseline.yaml" >/dev/null 2>&1; then
  bad "a production policy with provider subscription was accepted"
fi

(( fail )) && exit 1
echo "check-final: ok (Bedrock only, no subscription paths)"
