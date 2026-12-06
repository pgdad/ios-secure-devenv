# ios-secure-devenv

A locked-down environment for Claude-assisted iOS development: Claude Code and herdr run
inside a Tart macOS VM whose only network path is a host-side gateway, and every agent
process is confined by the nono sandbox.

The design, threat model, phased plan and setup steps are in
[the plan](Secure%20Claude-assisted%20iOS%20dev%20environment%20plan%20and%20instructions.md).

**Status: Phase 1 prototype, Phase 2 started.** The scripts here build the stack by hand on
one Mac. The `devfence` tool that will replace them is written twice, in Go (`go/`) and Rust
(`rust/`), against one contract in `spec/`. So far both implement `devfence policy validate`,
`devfence policy render` and the egress gateway `devfence gw` (CONNECT tunnels, plain HTTP
forwarding, TLS and mTLS to the identity proxy with PEM files, and Kerberos or keychain
credentials through a helper program in `gateway/helpers`). A tunnel with no traffic
for 15 minutes is closed (`--idle-timeout`). Policies are signed with
Ed25519 (`tools/sign-policy.sh`) and verified against a trusted keys file.
A policy carries a `serial`, and a Mac refuses one older than the newest it has accepted
(`devfence policy accept`, rollback protection). `devfence vm reset` recreates the VM from the image the signed policy names (`vm.image`, a
registry image pinned by digest), or from `--image` for a local image. `devfence vm up|status|down` starts the Tart VM with the policy's isolation and shares,
and `devfence run -- <command>` is the guest launcher that starts a command under nono.
`devfence watch` reports agent processes that were not started under the sandbox; a root
daemon in the guest runs it every 5 seconds and ends them. `devfence doctor` is the guest self-test: installed files match the policy, the gateway
allows and refuses the right hosts, and direct connections and DNS are blocked. Both have been run inside the guest with the real nono.
`devfence audit export` merges the gateway log and nono's session records into JSON lines
for a SIEM; `just audit` collects both in the development setup.
`just up` runs the whole host side through `devfence`: `vm up`, the rendered pf anchor and
`gw`. `DEVFENCE_IMPL=rust just up` uses the Rust binary instead of the Go one.
Host names for the final product are placeholders.

## Layers

| Layer | What it does | Where |
| --- | --- | --- |
| Tart VM with Softnet | Default-deny egress; the guest can reach only the gateway port on the host | `devfence vm up` |
| Host pf anchor | Second wall behind Softnet, generated for the VM's current subnet | `gateway/pf-anchor.sh` |
| Gateway | Allow-list proxy on the host, the only address the VM can reach | `devfence gw` |
| nono profiles | `nono-agent` for the agent (edit, build); `nono-test` for Simulator tests. Both are rendered in the guest from the policy: `spec/examples/dev-baseline.yaml` in development, the signed company policy in the final product | `guest/configure-dev.sh`, `guest/final/install.sh` |
| Launchers | `claude-safe` (agent) and `devfence-test` (Simulator tests), root-owned in the guest. The final ones start through `devfence run --policy`, which checks the installed policy's signature and serial and the profile at every start | `guest/dev/`, `guest/final/` |
| Managed settings | Provider lock, permission deny rules, managed hooks only, and a hook that runs `devfence guard` so Claude Code refuses to work outside the sandbox; rendered from the policy | `guest/configure-dev.sh`, `guest/final/install.sh` |

## Development and final variants

While this tooling is being built, the agent in the VM signs in with a Claude subscription
(`guest/dev/`). The final product allows Bedrock only (`guest/final/`), and
`just check-final` fails if anything in the final files, or in what `devfence` renders from
the production example policies, could allow a subscription or an API key.
`guest/final/install.sh <policy name>` installs the final product in a guest from a signed
policy, and `images/` holds the Packer template that builds the final guest image with it
(`images/README.md`). `host/` builds the installer package for the host side: the tool, the
signed policy, a root daemon that keeps the pf anchor in step with the VM network, and the
one command `devfence-up` (`host/README.md`); it has not been installed yet.
A test image build with the example policy and a test key works; a real one needs Bedrock
access and a real signing key.

## Requirements

A Mac with an M4 or newer chip, with Tart, Softnet, `jq`, `just`, Go or Rust, and Xcode. See step 1 of
the plan; `host-admin-steps.sh` holds the steps that need a password.

## Use (development phase)

One-time, after creating the `ios-dev` VM and its `admin` user (plan steps 2 and 3):

```sh
# in the guest, as admin: dev user, Xcode, nono, herdr, Claude Code
zsh guest/prepare-guest.sh
# on the host: install devfence, the policy, launchers, and the profiles and settings rendered from the policy
just build-go
zsh guest/provision-dev.sh --with-token   # token from .env.dev; see the plan, "Signing in"
```

Each session, on the host:

```sh
just up          # build devfence, start the VM, load the pf anchor (asks for your password), run the gateway
```

Then, in the guest as `dev`, from `~/work` or a VM share:

```sh
claude-safe                  # the agent, sandboxed
devfence-test <scheme>       # Simulator tests, under the wider profile
```

## Checks

```sh
just check-final      # final files are Bedrock only
just check-spec       # spec, examples and conformance cases agree (needs uv)
just conformance      # build both binaries; run the policy, render and gateway cases against each
just parity           # random policies must give identical results from both binaries
just pf-status        # pf rules and counters (sudo)
```

## Secrets

`.env.dev` holds the development token and is git-ignored. Never commit it, and never share
the repository root into a VM while it exists.

## Licence

[Apache-2.0](LICENSE).
