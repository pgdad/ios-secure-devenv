# Guard: the final product must never allow subscription use.
check-final: build-go
    zsh guest/check-final.sh


# Start the VM, the pf anchor and the gateway through devfence (development phase).
# DEVFENCE_IMPL=go (default) or rust picks the binary.
up:
    just build-${DEVFENCE_IMPL:-go}
    zsh dev-up.sh

pf-status:
    sudo zsh gateway/pf-anchor.sh status

# Test the pf block rules, IPv4 and IPv6, with a scratch VM that runs without Softnet (sudo; see tools/pf-block-test.sh).
pf-block-test *args:
    zsh tools/pf-block-test.sh {{args}}

# Install the host package for real, use it with a scratch VM, and remove it (sudo; see tools/host-install-test.sh).
host-install-test *args: build-go build-helpers
    zsh tools/host-install-test.sh {{args}}

# Spec and conformance cases agree with the schema (needs uv).
# Signed production policies (policies/README.md): check the folder, and test the tools themselves.
check-policies *args: build-go
    zsh tools/check-policies.sh {{args}}
    zsh tools/test-policy-tools.sh

# Sign a new version of a policy: just policy-release <private-key.pem> <key id> policies/<name>.yaml
policy-release key id policy: build-go
    zsh tools/release-policy.sh {{key}} {{id}} {{policy}}

check-spec:
    uv run -q --with jsonschema --with pyyaml conformance/runner/check_spec.py

# devfence, both implementations
build-go:
    go build -o go/bin/devfence ./go/cmd/devfence

build-rust:
    cd rust && cargo build --release

# Run every conformance case against both binaries (needs uv).
conformance: build-go build-rust
    DEVFENCE_BIN=go/bin/devfence uv run -q --with pyyaml conformance/runner/run_cases.py
    DEVFENCE_BIN=rust/target/release/devfence uv run -q --with pyyaml conformance/runner/run_cases.py
    DEVFENCE_BIN=go/bin/devfence uv run -q --with pyyaml conformance/runner/run_gw.py
    DEVFENCE_BIN=rust/target/release/devfence uv run -q --with pyyaml conformance/runner/run_gw.py

# Differential test: random policies must give identical results from both binaries.
parity count="400" seed="1": build-go build-rust
    python3 -I conformance/runner/diff_fuzz.py go/bin/devfence rust/target/release/devfence --count {{count}} --seed {{seed}}

# Kerberos credential helper for `devfence gw` (see spec/gw.md).
build-helpers:
    cc -O2 -Wall -o gateway/helpers/negotiate gateway/helpers/negotiate.c -framework GSS

# A terminal session in the running guest as dev (development setup); with arguments, one command.
guest *args:
    zsh tools/guest-shell.sh {{args}}

# Pin the guest's SSH host key to the VM's name; once per guest (--replace after the VM was recreated).
pin-guest-key *args:
    zsh tools/pin-guest-key.sh {{args}}

# Bundle the gateway log and the guest's nono sessions and watch log as JSON lines (see spec/audit.md).
audit *args:
    just build-${DEVFENCE_IMPL:-go}
    zsh tools/audit-collect.sh {{args}}

# Final guest image (see images/README.md). Staging verifies the policy's signatures first.
image-stage policy policies keys ca="":
    just build-${DEVFENCE_IMPL:-go}
    zsh images/stage.sh {{policy}} {{policies}} {{keys}} {{ca}}

image-validate:
    mkdir -p images/build/stage
    packer init images
    packer validate -var policy=example -var base_image=example -var dev_password=example -var admin_new_password=example images

# Host package for MDM (see host/README.md). The signatures are verified before packing.
host-pkg policy policies keys ca="":
    just build-${DEVFENCE_IMPL:-go}
    zsh host/build-pkg.sh {{policy}} {{policies}} {{keys}} {{ca}}

check-host: build-go build-helpers
    zsh host/check.sh
