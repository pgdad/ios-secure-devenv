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
Ed25519 (`tools/sign-policy.sh`) and verified against a trusted keys file; `policies/` is
where the production policies and their keys live, with the workflow to change, sign and
release one (`policies/README.md`).
A policy carries a `serial`, and a Mac refuses one older than the newest it has accepted
(`devfence policy accept`, rollback protection). `devfence vm reset` recreates the VM from the image the signed policy names (`vm.image`, a
registry image pinned by digest), or from `--image` for a local image. `devfence vm up|status|down` starts the Tart VM with the policy's isolation and shares,
and `devfence run -- <command>` is the guest launcher that starts a command under nono.
`devfence watch` reports agent processes that were not started under the sandbox; a root
daemon in the guest runs it every 5 seconds and ends them. `devfence doctor` is the guest self-test: installed files match the policy, the gateway
allows and refuses the right hosts, and direct connections and DNS are blocked. Both have been run inside the guest with the real nono.
`devfence audit export` merges the gateway log, nono's session records and the watch
daemon's log into JSON lines
for a SIEM; `just audit` collects both in the development setup.
`just up` runs the whole host side through `devfence`: `vm up`, the rendered pf anchor and
`gw`. `DEVFENCE_IMPL=rust just up` uses the Rust binary instead of the Go one.
Host names for the final product are placeholders.

## Architecture

### What runs where

The agent runs in a VM that has one way out: a gateway on the host. Inside the VM the
agent is confined once more by the nono sandbox.

```mermaid
flowchart LR
  subgraph HOST["Host Mac"]
    direction TB
    UP["devfence vm up<br/>starts the VM with Softnet<br/>and the policy's shares"]
    PF["pf anchor<br/>second wall for the VM subnet"]
    GW["devfence gw<br/>allow-list proxy, port 3128<br/>logs every decision"]
    HELPER["credential helper<br/>Kerberos or keychain"]
    AUDIT["devfence audit export<br/>gateway log + nono sessions"]
    subgraph VM["Tart macOS VM (guest)"]
      direction TB
      HERDR["herdr panes, user dev"]
      LAUNCH["claude-safe / devfence-sim / devfence-test<br/>devfence run"]
      subgraph NONO["nono sandbox"]
        CLAUDE["Claude Code<br/>managed settings + guard hook"]
        XCODE["xcodebuild, Simulator tests"]
      end
      WATCH["watch daemon (root)<br/>ends agents outside nono"]
      NAMES["gateway name daemon (root)<br/>gateway.devfence in /etc/hosts"]
      WORK["~/work and VM shares<br/>project folders"]
    end
  end
  IDP["Company identity proxy"]
  BEDROCK["Amazon Bedrock,<br/>company Git and mirrors"]
  OCSP["Direct hosts<br/>for example Apple OCSP"]
  SIEM["SIEM"]

  UP --> VM
  HERDR --> LAUNCH --> NONO
  CLAUDE --> WORK
  XCODE --> WORK
  NONO -- "only network path" --> GW
  PF -. "blocks everything else" .- VM
  GW --> HELPER
  GW -- "viaProxy hosts, TLS or mTLS" --> IDP --> BEDROCK
  GW -- "direct hosts, listed ports" --> OCSP
  GW --> AUDIT --> SIEM
```

| Boundary | What enforces it | What it stops |
| --- | --- | --- |
| VM network | Softnet (default deny) and the host pf anchor | Any connection from the guest except to the gateway port |
| Gateway | `devfence gw` with the policy's allow-list | Hosts and ports the policy does not name; idle tunnels are closed |
| Sandbox | nono with the rendered `nono-agent` or `nono-test` profile | Reading keychains and other denied paths, writing outside the project folder, other network targets |
| Agent settings | Claude Code managed settings, root-owned | Other providers, unmanaged hooks, denied tools; the `devfence guard` hook refuses to work outside nono |
| Process watch | Root daemon running `devfence watch` every 5 seconds | A `claude` process that was started without the launcher |

### From one signed policy to every setting

Nothing above is configured by hand. One signed policy (a company baseline and a team
overlay that can only narrow it) is the source, and `devfence` renders each setting from it.

```mermaid
flowchart TB
  POLICY["Signed policy<br/>company baseline + team overlay<br/>Ed25519 signature, serial"]
  KEYS["Trusted keys"]
  RECORD["Serial record<br/>newest accepted serials"]
  CHECK{"devfence<br/>signature, rollback,<br/>content checks"}
  POLICY --> CHECK
  KEYS --> CHECK
  RECORD --> CHECK

  subgraph HOSTSIDE["Host: installer package (host/)"]
    direction TB
    R_VM["target vm<br/>image by digest, isolation, shares"]
    R_PF["target pf<br/>anchor for the VM subnet"]
    R_GW["target gw<br/>allow-list, identity proxy"]
  end
  subgraph GUESTSIDE["Guest: image build (images/, guest/final/)"]
    direction TB
    R_AGENT["target nono-agent<br/>profile for Claude Code"]
    R_TEST["target nono-test<br/>profile for Simulator tests"]
    R_CLAUDE["target claude<br/>managed settings"]
  end
  CHECK --> HOSTSIDE
  CHECK --> GUESTSIDE

  R_VM --> A1["devfence vm reset / vm up"]
  R_PF --> A2["pf-sync daemon"]
  R_GW --> A3["devfence gw"]
  R_AGENT --> A4["claude-safe"]
  R_TEST --> A5["devfence-sim / devfence-test"]
  R_CLAUDE --> A6["Claude Code"]
```

- **Checked every time, not once.** The host commands, the guest install and the final
  launchers each verify the signature and compare the serial with the record before they
  act. A policy that is unsigned, changed or older than one already accepted stops them.
  The final launchers also refuse to start when the nono profile or Claude Code's managed
  settings are not what the policy renders.
- **Self-test.** `devfence doctor` in the guest compares the installed files with what
  the policy renders and probes the boundary: allowed hosts pass, forbidden hosts are
  refused, and direct connections and DNS are blocked.
- **Two implementations, one contract.** `spec/` defines the behaviour. The Go and Rust
  binaries must pass the same cases in `conformance/`, and random policies must give
  identical results from both.

### A session, step by step

1. On the host, `devfence-up` (or `just up` in development) checks the policy, starts
   the VM with Softnet, loads the pf anchor and starts the gateway.
2. In the guest, the developer opens a herdr pane and runs `claude-safe` from a project
   folder under `~/work` or a VM share.
3. `devfence run` checks the folder, the policy, the profile and the managed settings, removes credentials of
   other providers from the environment, and starts Claude Code under nono.
4. Claude Code reads its managed settings; before every prompt and tool call the guard
   hook confirms that the process is inside the sandbox.
5. Every network request leaves through nono's proxy setting to the gateway, which allows
   or refuses it by the policy and writes a log line.
6. Allowed requests to company and Bedrock hosts go on through the identity proxy with
   the developer's credential; the few direct hosts are connected directly.
7. `devfence audit export` merges the gateway log and nono's session records for the SIEM.

## Layers

| Layer | What it does | Where |
| --- | --- | --- |
| Tart VM with Softnet | Default-deny egress; the guest can reach only the gateway port on the host | `devfence vm up` |
| Host pf anchor | Second wall behind Softnet, generated for the VM's current subnet | `gateway/pf-anchor.sh` |
| Gateway | Allow-list proxy on the host, the only address the VM can reach | `devfence gw` |
| nono profiles | `nono-agent` for the agent (edit, build); `nono-test` for Simulator tests. Both are rendered in the guest from the policy: `spec/examples/dev-baseline.yaml` in development, the signed company policy in the final product | `guest/configure-dev.sh`, `guest/final/install.sh` |
| Launchers | `claude-safe` (agent), `devfence-sim` (run an app in the Simulator) and `devfence-test` (Simulator tests), root-owned in the guest. The final ones start through `devfence run --policy`, which checks the installed policy's signature and serial, the profile and the managed settings at every start | `guest/dev/`, `guest/final/` |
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
one command `devfence-up` (`host/README.md`); `just host-install-test` installs it, uses
it with a scratch VM and removes it again.
A test image build with the example policy and a test key works; a real one needs Bedrock
access and a real signing key.

## Requirements

A Mac with an M4 or newer chip, with Tart, Softnet, `jq`, `just`, Go or Rust, and Xcode. See step 1 of
the plan; `host-admin-steps.sh` holds the steps that need a password.

## Use (development phase)

One-time, after creating the `ios-dev` VM and its `admin` user (plan steps 2 and 3):

```sh
# in the guest, as admin: dev user, Xcode, nono, herdr, Claude Code. The folder holds
# guest/prepare-guest.sh, images/check-pins.sh, images/pins, the host's public key for
# the VM as authorized_key.pub and the host's Claude Code binary as claude. nono and
# herdr must be builds listed in images/pins, or the script stops.
zsh prepare-guest.sh
# on the host: pin the guest's SSH host key to the VM's name (its address changes at every start)
just pin-guest-key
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
devfence-sim <scheme>        # build the app and run it in the Simulator, under the wider profile
devfence-test <scheme>       # Simulator tests, under the wider profile
```

[Getting started](docs/getting-started.md) walks a new developer through a first session:
Claude creates a small app, and it runs in the Simulator. `just guest` opens a terminal in
the guest as `dev` from the host.

## Checks

```sh
just check-final      # final files are Bedrock only
just check-policies   # policies/ is signed, valid and Bedrock only; also tests the signing tools
just check-spec       # spec, examples and conformance cases agree (needs uv)
just conformance      # build both binaries; run the policy, render and gateway cases against each
just parity           # random policies must give identical results from both binaries
just pf-status        # pf rules and counters (sudo)
just pf-block-test --password-file <file>   # prove the pf block rules, IPv4 and IPv6, with a scratch VM without Softnet (sudo)
just host-install-test --image <final image> --password-file <file>   # install, use and remove the host package (sudo)
```

## Secrets

`.env.dev` holds the development token and is git-ignored. Never commit it, and never share
the repository root into a VM while it exists.

## Licence

[Apache-2.0](LICENSE).
