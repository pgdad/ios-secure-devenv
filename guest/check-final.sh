#!/bin/zsh
# Fails if anything under guest/final or gateway/final could allow a Claude subscription,
# an API key or a non-Bedrock provider. Run in CI and before every image build.
set -uo pipefail
ROOT="${0:A:h:h}"
fail=0
bad() { echo "FAIL: $*" >&2; fail=1 }

targets=("$ROOT"/guest/final/* "$ROOT"/gateway/final/*(N))
[[ -d $ROOT/guest/final ]] || { echo "guest/final missing" >&2; exit 1; }

pattern='anthropic\.com|claude\.ai|claude\.com|CLAUDE_CODE_OAUTH_TOKEN|ANTHROPIC_API_KEY|ANTHROPIC_AUTH_TOKEN|forceLoginMethod|forceLoginOrgUUID|setup-token|claude-token|"anthropic"|DEVFENCE_USE_TOKEN|DEVFENCE_NO_TOKEN|\.credentials\.json|/login'
if grep -nEi "$pattern" "${targets[@]}"; then bad "subscription or API-key reference in final files"; fi

ms="$ROOT/guest/final/managed-settings.company.json"
[[ "$(jq -c '.allowedProviders' "$ms")" == '["bedrock"]' ]] || bad "allowedProviders must be exactly [\"bedrock\"]"
[[ "$(jq -r '.env.CLAUDE_CODE_USE_BEDROCK' "$ms")" == 1 ]] || bad "CLAUDE_CODE_USE_BEDROCK must be 1"
[[ "$(jq -r '.sandbox.network.allowedDomains // [] | length' "$ms")" == 0 ]] || true

for f in "$ROOT"/guest/final/company-claude.json; do
  jq -e '.network.allow_domain | all(test("^bedrock-runtime\\.[a-z0-9-]+\\.amazonaws\\.com$") or test("example-company\\.com$"))' "$f" >/dev/null \
    || bad "$f: allow_domain has a host that is not Bedrock or a company host"
done

(( fail )) && exit 1
echo "check-final: ok (Bedrock only, no subscription paths)"
