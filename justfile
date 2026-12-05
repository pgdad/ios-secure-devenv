# Guard: the final product must never allow subscription use.
check-final:
    zsh guest/check-final.sh

check-profiles:
    zsh guest/check-profiles.sh

# Start the VM, the pf anchor and the gateway (development phase).
up:
    zsh dev-up.sh

pf-status:
    sudo zsh gateway/pf-anchor.sh status

# Spec and conformance cases agree with the schema (needs uv).
check-spec:
    uv run -q --with jsonschema --with pyyaml conformance/runner/check_spec.py
