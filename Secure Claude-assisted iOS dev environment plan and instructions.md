# Secure Claude-assisted iOS dev environment: plan and instructions

Dec 4, 2026 · @Developer

## Summary

The recommended build runs Claude Code and herdr inside a Tart macOS VM whose only network path is a host-side gateway that chains to the identity proxy, with nono confining every agent process inside the VM. Everything in it works on M4 and later Macs with macOS 15 or later, and the custom glue, a policy compiler and egress gateway called `devfence`, is written in both Rust and Go against one shared conformance suite.

- **Network.** Four walls: Softnet default-deny on the VM, the host gateway (only reachable address, holds the proxy credential, adds per-host direct egress exceptions), nono's domain allow-list in the guest, and the identity proxy itself. A host pf anchor is a fifth, best-effort wall.
- **Files.** VM shares give read-only or read-write at folder level; nono rules inside the guest go down to single files, including denying one secret file inside a writable folder.
- **Claude Code.** Bedrock only, through the proxy, locked by a root-owned managed settings file; credentials from a company LLM gateway or short-lived STS, never long-lived keys.
- **iOS.** Builds, unit tests and Simulator run in the VM; phone installs happen on the host from the built app, since iPhone passthrough into a VM is not proven.

Decisions worth the Developer's attention:

1. **Tart's licence** changed hands this year (FSL-1.1-ALv2, OpenAI copyright); legal review decides between Tart and the Lume-plus-pf fallback.
2. **nono and Claude Code's own sandbox overlap.** nono advises turning Claude Code's sandbox off under nono, and Phase 1 showed that macOS refuses a second Seatbelt sandbox inside an existing one, so exactly one layer (nono) wraps each agent.
3. **nono's stock Claude profile grants Keychain access**; the company profile is a copy with that removed.
4. **The identity proxy's auth method** shapes the gateway and is the likeliest place the Rust and Go builds diverge.
5. **GitHub must be limited to the company's org at the proxy**, or it becomes the easiest exfiltration path.

## Requirements

The environment has to satisfy eight requirements taken from the original ask, plus the assumptions below them.

| # | Requirement | How this plan meets it |
| --- | --- | --- |
| R1 | All network access from the dev environment goes through the company's identity proxy | Guest VM on an isolated network whose only route out is the proxy; host pf rules as a second wall |
| R2 | Individual extra egress rules can be added beside the proxy | Policy file lists `egress.direct` entries (host, port, protocol); the policy tool renders them into VM network and sandbox rules |
| R3 | Filesystem access configurable read-only or read-write, per directory and per file | nono capability rules inside the VM, plus read-only or read-write VM shares on the host |
| R4 | Agentic environment built on herdr and Claude Code CLI | herdr and Claude Code run inside the VM, each agent launched through the sandbox wrapper |
| R5 | nono for access restrictions, other open source welcome | nono is the per-process layer; Claude Code's own sandbox and managed settings are defence in depth |
| R6 | A macOS VM ties it together | One macOS guest per developer workspace on Apple Virtualization framework |
| R7 | Custom tooling in both Rust and Go, one repo, identical features | One GitHub monorepo, shared JSON Schema and conformance tests that both binaries must pass |
| R8 | Runs on MacBook M5; M4 is the minimum | Only Virtualization framework features available on M4 with macOS 15 or later are required. M1, M2 and M3 Macs are not supported |

Assumptions, to be checked by the Developer:

- The identity proxy is an HTTP(S) forward proxy (CONNECT) that may inspect TLS with a company CA and authenticates the user or device (Kerberos, mTLS or token).
- Developer Macs are managed by the company's MDM, so configuration profiles and a managed Claude Code settings file can be pushed.
- Claude models are reached through AWS Bedrock, reachable through the identity proxy or a private endpoint.
- Source code lives on the company's GitHub (github.com Enterprise Cloud or GitHub Enterprise Server), reached through the proxy.
- No production data or customer data is placed in the dev VM.

## Component research and choices

Both preferred tools fit: nono can chain all agent traffic to an upstream corporate proxy and grant files one by one, and herdr runs Claude Code sessions side by side and already documents running agents under nono. The VM layer is Tart with its Softnet packet filter, which gives default-deny egress per VM. Facts below were read from each project's own pages on 4 Dec 2026.

### Chosen components

| Component | What it is today | Role here | Watch out for |
| --- | --- | --- | --- |
| [nono](https://github.com/nolabs-ai/nono) | Rust, Apache-2.0, kernel-enforced sandbox for agents; nono-cli 0.83.0 released 3 Dec 2026, pre-1.0 | Per-process filesystem and network rules for Claude Code and everything it starts, inside the VM | On macOS it uses Seatbelt (`sandbox_init`), so network is all-or-nothing at the kernel; domain filtering goes through its own supervisor proxy. Fast-moving, several security advisories in recent releases. Its stock Claude profile grants `~/Library/Keychains` read-write, so copy it rather than extend it |
| [herdr](https://github.com/ogulcancelik/herdr) | Rust, Apache-2.0 (earlier crates were AGPL), terminal workspace manager for coding agents; TUI v0.9.5 | Runs several Claude Code sessions in panes and workspaces, persistent across detach | No sandbox of its own and no git worktree feature found; agents must be launched through nono. A separate "Herdr app" product shares the name |
| [Claude Code CLI](https://code.claude.com/docs/en/setup.md) | Native binary, signed and notarized, signed release manifest | The agent; Bedrock only, managed settings locked | Its own Seatbelt sandbox overlaps nono's (see the Bedrock section) |
| [Tart](https://github.com/cirruslabs/tart) + [Softnet](https://github.com/cirruslabs/softnet) | Swift VM manager on Apple Virtualization framework, 2.41.1; Softnet 0.25.0 packet filter. License file: FSL-1.1-ALv2, copyright OpenAI | Runs the macOS guest; `--net-softnet-block=0.0.0.0/0` plus one allow for the host gateway gives default-deny egress; `--dir name:path:ro` gives read-only shares | Licensing changed in 2026 (Cirrus Labs joined OpenAI; the tart.run licensing page is stale). Company legal must review. Softnet needs SUID or passwordless sudo |
| devfence (to build, Rust and Go) | Policy compiler and host egress gateway | Keeps every layer in sync and holds the proxy credential on the host | New code; this is what the monorepo is for |

### Alternatives considered

| Option | Verdict | Why |
| --- | --- | --- |
| [Lume](https://github.com/trycua/cua/blob/main/libs/lume/README.md) | Fallback VM manager | macOS guests, read-only shares, OCI images, an HTTP and MCP API; but no egress filter, so pf must do that job, and telemetry is on by default |
| [UTM](https://github.com/utmapp/UTM) / [VirtualBuddy](https://github.com/insidegui/VirtualBuddy) | Not chosen | Good desktop apps, weak headless automation and no egress filtering |
| Anka, Parallels | Not chosen | Commercial; Parallels states iPhones cannot be passed through ([KB 128867](https://kb.parallels.com/128867)) |
| [Apple container](https://github.com/apple/container) | Not suitable | Linux containers only, so no Xcode; useful later for Linux-side tools |
| [Claude Code sandbox / sandbox-runtime](https://code.claude.com/docs/en/sandboxing.md) | Kept as fallback layer | Same Seatbelt mechanism as nono, covers only Bash and its children, not Read, Edit or MCP |
| Host pf firewall | Second wall only | Apple says pf is not a supported API ([Apple DTS on the forums](https://developer.apple.com/forums/thread/776914)), and one report shows `block all` leaking system traffic on macOS 15.0 to 15.3.1 |
| Network Extension filter (for example LuLu) | Not chosen | Per-app filtering on the host does not see inside the VM cleanly; unverified for VM traffic |

### Platform limits that shape the design

- Apple's macOS licence allows two extra macOS instances per Mac for development and testing, and macOS enforces it, so each Mac runs at most two dev VMs ([Eclectic Light](https://eclecticlight.co/2026/04/29/virtualisation-on-apple-silicon-macs-is-different/)).
- macOS guests cannot run nested VMs on any Mac, and nested virtualization works for Linux guests only, so nothing in the design may depend on it ([Apple forums](https://developer.apple.com/forums/thread/845455)).
- `sandbox-exec` is marked deprecated in its man page but still underpins Claude Code, Codex, Bazel and Chromium; behaviour on the newest macOS release must be tested in Phase 1.

## Architecture

Each layer assumes the one inside it is compromised: nono confines the agent, Softnet confines the VM, the host gateway confines Softnet's single allowed address, and the identity proxy confines the gateway.

&#91;embedded content: architecture · VM, sandbox, gateway, proxy\]

The agent's traffic leaves nono through its proxy, leaves the VM only towards the gateway, and the gateway sends it on through the identity proxy or, for a listed exception, directly. Files reach the agent only through VM shares and only where nono's per-path rules allow.

| Layer | Enforces | Configured by |
| --- | --- | --- |
| Identity proxy | Who the user is, which sites, TLS inspection | Company network team |
| Host gateway (`devfence gw`) | Proxy or direct per host, credential stays on host, connection log | Signed policy |
| Host pf anchor | Drops VM traffic to anything but the gateway | `devfence policy render --target pf` |
| Softnet | VM may send only to the gateway address | `devfence vm up` |
| VM shares | Which host folders exist in the guest, read-only or read-write | `devfence vm up` |
| nono | Per-file and per-folder access, domain allow-list, audit chain | `devfence policy render --target nono` |
| Claude Code managed settings | Bedrock only, permission deny rules, hooks, telemetry | `devfence policy render --target claude` |
| herdr | Runs several agents side by side, each through `claude-safe` | Guest image |

## Threat model

The main threat is an agent that has been steered by hostile text (prompt injection) or a malicious dependency, then tries to send code or secrets somewhere the company does not control. Every control below assumes the agent process is untrusted and the host Mac is trusted.

Assets to protect: company source code, the developer's proxy identity, AWS credentials for Bedrock, GitHub tokens, Apple signing identities and provisioning profiles, and the integrity of the host Mac.

| Threat | Example path | Primary control | Second control |
| --- | --- | --- | --- |
| Exfiltration over the network | Injected instruction makes the agent `curl` code to a paste site | VM has no route except the identity proxy; proxy allow-list and logs | nono / Claude Code sandbox network rules inside the VM |
| Exfiltration through an allowed host | Code pushed to a personal GitHub repo or gist | Identity proxy restricts GitHub to the company org (tenant restrictions header or org allow-list) | Claude Code deny rules on `git push` to unknown remotes; PreToolUse hook |
| DNS tunnelling | Data encoded in DNS lookups | Guest gets no direct DNS; names resolve at the proxy (CONNECT by hostname) | Host pf blocks UDP/TCP 53 from the VM network |
| Credential theft | Agent reads `~/.aws`, keychain, `.netrc`, signing keys | Secrets are not mounted into the agent sandbox; nono denies the paths | Short-lived Bedrock credentials via a helper; signing keys stay on host or in a separate VM user |
| Malicious dependency | A Swift package build plugin or CocoaPods script runs at build time | Builds run in the same sandbox as the agent, same egress limits | Dependencies only through an internal mirror (Artifactory or similar) behind the proxy |
| Sandbox escape to host | Exploit in the guest reaches host files | VM boundary; host shares limited to the workspace, read-only where possible | Host pf rules and MDM-managed host; VM images rebuilt, not patched in place |
| Tampering with guardrails | Agent edits its own policy, settings or hooks | Policy and managed settings live outside writable paths and are owned by root in the guest | Policy files signed; the launcher refuses an unsigned or changed policy |
| Developer bypasses nono | Developer starts `claude` without nono, or nono with a looser profile, from a plain shell or a GUI app | The VM boundary: Softnet, the host gateway and read-only shares hold whatever runs in the guest. Sandboxes cannot nest, so there is no wrapped shell; root-owned launchers (`claude-safe`, `devfence-test`) are the supported entry points | Files the developer must not see are never shared into the VM; managed settings still apply to an unsandboxed `claude`; a root check flags unsandboxed agent processes (see Developer bypass) |
| Unreviewed changes reaching main | Agent commits straight to a protected branch | GitHub branch protection, required reviews, CODEOWNERS | Agent's GitHub token can only open pull requests |
| Loss of audit trail | No record of what the agent did | Proxy logs plus OpenTelemetry from Claude Code, shipped off the VM | nono and launcher audit logs, kept on the host |

Out of scope for this plan: a compromised host Mac, a compromised identity proxy, and Apple or GitHub platform compromise. The plan reduces, but cannot remove, the risk that the agent misuses an allowed destination, so the proxy's own allow-list is the control that matters most.

### Developer bypass

The VM boundary is the only control a developer cannot step around, so treat it as the control for people and nono as the control for agents. Inside the VM, a developer with a shell can start `claude` without nono or run nono with a looser profile. The design accepts that and limits what it reaches.

What holds whatever the developer does in the VM: Softnet and the host gateway, so the network stays limited to the allow-list, and read-only shares, which are enforced from the host. What a bypass would reach: nono's per-file rules and its narrower domain list.

**Sandboxes do not nest (tested 5 Dec 2026, macOS 27.2, nono 0.83.0).** The first design wrapped every shell in a wider nono profile so that `claude-safe` inside it could only narrow access. It cannot work:

- A process that is already sandboxed cannot apply a second Seatbelt profile. `nono wrap` inside `nono run` fails with "sandbox initialization failed: Operation not permitted". Swift's macro plugin sandbox fails inside nono for the same reason.
- `nono run` inside `nono run` fails earlier: the inner supervisor cannot bind its proxy port or write nono's protected state directory, and nono refuses any grant that overlaps that directory.
- The same limit rules out the earlier fallback, Claude Code's own sandbox inside a nono-wrapped shell.

So each process tree gets exactly one sandbox layer, chosen at its entry point.

1. **Sibling entry points, one layer each.** Root-owned launchers start nono with a root-owned profile:

   | Launcher | Profile | For |
   | --- | --- | --- |
   | `claude-safe` | `nono-agent` | The agent: edit, build, fast checks. No Simulator, no sockets, no signals, no Keychain |
   | `devfence-test` | `nono-test` | Simulator test runs started by the developer |

   Both profiles are rendered from the policy by `devfence policy render`; they are not written by hand. The developer's own shell is not sandboxed.

2. **Nothing the developer can rewrite.** `dev` is not an admin and has no sudo. The nono binary, the profiles, the launchers, the herdr config and Claude Code's managed settings are owned by root and not writable by `dev`.
3. **An unsandboxed `claude` is still limited.** Managed settings apply with or without nono: the provider lock, the permission deny rules and managed-only hooks. The network is still the gateway allow-list. What is lost is nono's per-file denial (the secrets file, the Keychain) for that process.
4. **Keep secrets out of reach of the guest.** Anything a developer must not read stays out of the VM shares entirely. A file that is in a share is protected from agents by nono, not from people.
5. **Detect, since prevention is not possible.** Options, to try in order:
   - A managed `UserPromptSubmit` hook that probes a path nono denies (for example `~/Library/Keychains`) and blocks the prompt when the probe succeeds, so Claude Code refuses to work outside `claude-safe`. Built: `devfence guard` (`spec/run.md`) is the probe, and the rendered managed settings run it as a managed hook before every prompt and every tool call.
   - A root launchd daemon in the guest that lists `claude` processes owned by `dev` whose parent is not nono, and alerts or kills them. macOS has no public API to ask whether a process is sandboxed (`sandbox_check` is private), so the check goes by process ancestry. Built: `devfence watch` (`spec/watch.md`) judges the process list, and the root daemon `com.devfence.watch` in the guest runs it every 5 seconds, ends what it reports and logs each event to `/var/log/devfence-watch.jsonl`.
6. **GUI apps are outside all of this.** Apps launched from the Dock or Finder, Xcode above all, run unsandboxed, and Xcode build-phase scripts run with them. Accept it for people and rely on the VM boundary; for the strictest teams, use a headless VM reached only over SSH with `xcodebuild` and no Xcode window.

Add these to the step 8 checks: as `dev`, `nono run --profile <a wider profile> -- curl -sS https://example.com` still fails; a plain `curl` and a plain `claude` reach nothing outside the allow-list; `xcodebuild test` under `company-claude` fails while `devfence-test` passes; and herdr's socket cannot be reached from inside `claude-safe`.

## Policy and config model

One signed policy file per workspace describes network and filesystem access once; `devfence` compiles it into each layer's own config, so nono, Claude Code, the VM and the host firewall can never disagree. People edit the policy, never the generated files.

### Policy file

The contract lives in `spec/`: `policy.schema.json` (shape), `policy.md` (rules a schema cannot express), `render.md` (the output of every target, byte for byte) and `cli.md` (commands, exit codes, diagnostic codes). Where this section and `spec/` differ, `spec/` applies. A team overlay looks like this; full examples are in `spec/examples/`.

```yaml
apiVersion: devfence/v1
kind: Policy
metadata:
  name: payments-ios-team
  environment: production           # production | development
  extends: [company-baseline]          # one baseline; overlays may only narrow

egress:
  viaProxy:                         # a subset of the baseline's hosts
    - host: bedrock-runtime.us-east-1.amazonaws.com
    - host: github.example-company.com

filesystem:
  shares:                           # the baseline fixes names and widest modes; the team supplies folders
    - { name: app, hostPath: ~/dev/payments-ios, mode: rw }
    - { name: specs, hostPath: ~/dev/api-specs, mode: ro }
  rules:                            # per-process rules inside the VM (nono)
    - { path: /Volumes/My Shared Files/app, kind: dir, access: rw }
    - { path: /Volumes/My Shared Files/specs, kind: dir, access: ro }
    - { path: /Volumes/My Shared Files/app/Config/Signing.xcconfig, kind: file, access: ro }
    - { path: ~/Library/Developer/Xcode/DerivedData, kind: dir, access: rw }

agents:
  claude:
    provider: bedrock               # subscription only in a development environment
    model: <approved inference profile>
    denyTools: [WebFetch, WebSearch, "Bash(curl:*)"]
```

The baseline also holds what overlays cannot touch: `constraints` (`forbidSubscription`, `allowDirectEgressOverlays`), `identityProxy`, `vm.image`, `egress.direct` exceptions with `reason`, `approvedBy` and `expires`, `audit`, and whether herdr and the Simulator test grants are on.

### Rules the spec enforces

- **Default deny.** Anything not listed is blocked, for network and for files.
- **Most specific path wins.** A file rule beats its directory rule, so a read-write folder can hide one secret file (`access: none`) or protect one file (`access: ro`). nono's grants only add up, so a read-only path inside a read-write folder is rendered as a Seatbelt write denial; tested on 5 Dec 2026, it blocks write, delete, move and replace.
- **Overlays only narrow.** A team overlay can remove hosts, paths or rights from the baseline, never add them; a baseline denial carries over even when the overlay does not mention it. The one exception is `egress.direct`, which an overlay can add only if the baseline sets `allowDirectEgressOverlays: true`.
- **Expired exceptions drop out.** A direct egress entry past its `expires` date is omitted with a warning.
- **Subscription is fenced in.** `provider: subscription` is an error outside a development environment or under a baseline with `forbidSubscription: true`; a Bedrock policy cannot list an Anthropic or Claude host.
- **Two sandbox profiles.** One policy renders an `agent` profile and a wider `test` profile for Simulator runs; rules carry a `scope`. The agent profile never gets socket or signal grants.
- **No credentials in the policy.** The schema has no field for a secret; proxy auth material comes from the host keychain or Kerberos ticket at gateway start-up.
- **Signed.** `devfence` refuses an unsigned or altered policy; skipping the check is allowed for development policies only. The signature is a detached Ed25519 signature checked against a trusted keys file (`spec/policy.md`).

### What each part compiles to

| Policy part | `nono-agent`, `nono-test` (guest) | `claude` managed settings (guest) | `vm` (host) | `gw` and `pf` (host) |
| --- | --- | --- | --- | --- |
| `identityProxy` | none; the profile always points at the host gateway | `NODE_EXTRA_CA_CERTS` from `caBundle` | none | `gw`: upstream proxy and auth type |
| `egress.viaProxy` | `network.allow_domain` | none | none | `gw`: allow-list, proxied |
| `egress.direct` | `network.allow_domain` | none | none | `gw`: allow-list with ports, direct connect |
| `filesystem.shares` | none | none | Shared folder, read-only flag when `mode: ro` | none |
| `filesystem.rules` | `allow`, `read`, `allow_file`, `read_file`, `deny`, or a write denial | none | none | none |
| `agents.claude` | none | `allowedProviders`, `permissions.deny`, Bedrock `env`, minimum version | none | none |
| `testRunner.simulator` | `nono-test` only: CoreSimulator, launchd sockets, signals | none | none | none |
| `audit` | none | OpenTelemetry `env` | none | none |
| `vm.image` | none | none | none | `vm`: the image `devfence vm reset` creates the VM from; baseline only, pinned by digest |

`pf` takes the VM subnet and host address as arguments, because Softnet changes them at every start. Claude Code's own sandbox is off in the rendered settings, since macOS does not allow it inside nono.

The guest only ever sees one proxy address, the host gateway. The gateway decides per connection whether to send it through the identity proxy or straight out, which is what lets individual direct egress rules sit beside the proxy without giving the VM a general route to the internet.

## Rust and Go monorepo design

One repository holds a language-neutral spec, a Rust implementation and a Go implementation of the same tool, called `devfence` here, and one conformance suite that both must pass byte for byte. The spec is the source of truth; neither implementation is the reference.

### What devfence does

The glue nobody ships off the shelf is policy compilation and the host-side egress gateway, so that is what gets written twice.

| Command | Purpose |
| --- | --- |
| `devfence policy validate <file>` | Check a policy against `spec/policy.schema.json`, resolve overlays, verify its signature |
| `devfence policy render --target <t>` | Compile one policy into each enforcement layer's native config: `nono-agent`, `nono-test`, `claude` (managed settings), `gw` (gateway), `vm` (Tart run arguments and shares), `pf` (host anchor) |
| `devfence gw` | Host-side egress gateway: the only address the VM can reach. Chains HTTP CONNECT to the identity proxy, opens the listed direct egress routes, denies and logs everything else |
| `devfence vm up / down / status / reset` | Create the VM from a pinned image, attach shares read-only or read-write, start it on the isolated network, apply the pf anchor |
| `devfence run -- <cmd>` | Inside the guest: start `claude` or `herdr` under nono with the rendered profile, proxy variables and CA bundle set |
| `devfence doctor` | Self-test: proxy reachable, direct internet blocked, DNS blocked, denied paths unreadable, policy signature valid |
| `devfence audit export` | Merge the gateway log and nono's session records into JSON lines for the company's SIEM (`spec/audit.md`). Claude Code's telemetry goes out over OTLP and is not part of it |

Why the gateway matters: it keeps the identity proxy credential on the host, so the guest and the agent never hold it, and it gives one log of every connection the VM attempted.

### Repository layout

```text
ios-secure-devenv/
  spec/
    policy.schema.json        # JSON Schema 2020-12, the policy contract
    cli.md                    # commands, flags, exit codes, log line format
    features.yaml             # feature ids and their status per language
    examples/                 # sample policies (baseline, team overlay)
  conformance/
    render/<case>/            # case.yaml, policies/, expected/ with one file per target
    cli/<case>.yaml           # args, stdin, expected stdout, stderr, exit code
    gw/<case>.yaml            # scripted connections and expected allow, deny, log lines
    runner/                   # small harness, runs any binary via DEVFENCE_BIN
  rust/                       # cargo workspace
    crates/devfence-core/     # policy model, overlay merge, renderers
    crates/devfence-gw/       # tokio + hyper gateway
    crates/devfence-cli/      # clap front end
  go/                         # one Go module
    cmd/devfence/
    internal/policy/  internal/render/  internal/gw/  internal/vm/
  images/                     # Packer template, staging and base scripts for the final guest image
  host/                       # installer package for the host: devfence, signed policy, pf daemon, devfence-up
  policies/                   # company baseline + team overlays, signed
  .github/
    workflows/ci.yml  workflows/release.yml
    CODEOWNERS  pull_request_template.md
  justfile                    # just build-rust, build-go, conformance, parity
  docs/
```

### How parity is enforced

1. **Spec first.** A feature starts as a change to `spec/` and a new conformance case, with its id in `features.yaml` marked `pending` for both languages.
2. **Golden renders.** Renderers write canonical output (sorted keys, LF endings), so both binaries must produce identical bytes for every case in `conformance/render`.
3. **Black-box CLI tests.** The runner calls the binary named in `DEVFENCE_BIN`, so the same cases run against `rust/target/release/devfence` and `go/bin/devfence`.
4. **Differential fuzzing.** A nightly job generates random valid policies from the schema and fails if the two renderers disagree on any of them.
5. **Gateway conformance.** Each language's gateway runs against the same fake identity proxy and fake direct hosts; allow, deny and the JSON log lines must match.
6. **Feature gate.** CI fails if `features.yaml` marks a feature `done` in one language and not the other on `main`. Work can land on branches one language at a time.

### CI on GitHub Actions

- `lint-and-unit`: matrix over `rust` and `go` on `ubuntu-latest` (fast, cheap): `cargo clippy`, `cargo test`, `go vet`, `go test -race`, plus `cargo deny` and `govulncheck`.
- `conformance`: both binaries built, then the full render, CLI and gateway suites against each.
- `macos-e2e`: on a GitHub-hosted macOS arm64 runner, runs pf rendering checks and the Seatbelt-dependent nono tests. Full VM tests need nested virtualization, so they run on a self-hosted Mac mini runner inside the company (see Phased plan).
- `release`: on tag, builds arm64 macOS binaries for both languages, signs them with the company's Developer ID, notarizes, and publishes checksums and SLSA provenance.

## Xcode and the iOS toolchain inside the VM

Building, unit testing and Simulator runs work inside a macOS guest; deploying to a physical iPhone does not, so device installs happen on the host from a build artifact. Signing keys never enter the agent's reach.

| Activity | Inside the VM | Notes |
| --- | --- | --- |
| `xcodebuild` build and unit tests | Yes | Guests get a paravirtualized Metal GPU close to host speed |
| iOS Simulator and UI tests | Yes, with one gap | Push notification device tokens are never delivered in VMs ([FB19629940 thread](https://developer.apple.com/forums/thread/796868)); test push with `xcrun simctl push` |
| Apple Account sign-in (Xcode Accounts) | Yes, if host and guest both run macOS 15 or later and the VM was built from a 15+ restore image | A cloned VM must sign in again; App Store sign-in is not supported ([Eclectic Light](https://eclecticlight.co/2024/06/17/how-sequoia-changes-virtualisation-on-apple-silicon/)) |
| Development signing | Yes, automatic signing with a development certificate | Keep distribution certificates out of the VM; release signing runs in the company's CI |
| Install on a physical iPhone | No | USB passthrough arrived only as a restricted-entitlement API (`VZUSBPassthroughDevice`) and iPhone support is unverified; Wi-Fi debugging across the VM's NAT is unreliable |
| Swift Package Manager and CocoaPods | Yes, through the internal mirror | Point SPM at the internal Git host and Artifactory; block `github.com` unless the company proxies it |

Device testing flow: the agent builds in the VM into a read-write share, the developer reviews, then on the host runs `xcrun devicectl device install app --device <udid> <path>.app` against the built app. This keeps the USB-attached phone, the Apple Account with device rights and any distribution profile outside the sandboxed agent.

Xcode itself is installed in the image build from an internal mirror of the `.xip` (or a pinned Tart `-xcode` image mirrored into the company's registry), never downloaded by the agent. Hosts are M4 or newer with macOS 15 or later; the plan relies on nothing that needs a newer chip.

## Claude Code via Bedrock through the identity proxy

Claude Code should talk only to Bedrock, only through the proxy, with its own sandbox on and locked by a managed settings file that the agent cannot edit. Claude Code supports a corporate HTTP(S) proxy and custom CAs, but not NTLM, Kerberos or SOCKS for its own traffic, so proxy authentication belongs in the host gateway, not in the guest ([network config](https://code.claude.com/docs/en/network-config.md)).

### Traffic path

1. Claude Code's own API calls go to `bedrock-runtime.<region>.amazonaws.com` (or a private gateway URL) through `HTTPS_PROXY`, which points at the host gateway.
2. Commands the agent runs (Bash, builds, `git`) run inside Claude Code's Seatbelt sandbox. Seatbelt blocks every connection except to a local filtering proxy that Claude Code runs; that proxy checks the hostname against `allowedDomains`, then tunnels allowed connections to the upstream named in `HTTPS_PROXY` ([sandboxing](https://code.claude.com/docs/en/sandboxing.md)).
3. The host gateway applies the company policy again and chains to the identity proxy, adding the user's proxy credential there.

The filtering proxy only sees hostnames and does not inspect TLS, so hostname filtering is a convenience layer; the identity proxy's TLS inspection and allow-list are the real control.

### Managed settings (inside the guest)

Place this at `/Library/Application Support/ClaudeCode/managed-settings.json`, owned by root, or push it as a configuration profile in the `com.anthropic.claudecode` domain ([managed settings](https://code.claude.com/docs/en/managed-settings.md)). `devfence policy render --target claude` generates it from the policy, so the allow-lists never drift from the other layers.

```json
{
  "allowedProviders": ["bedrock"],
  "allowManagedPermissionRulesOnly": true,
  "allowManagedHooksOnly": true,
  "allowManagedMcpServersOnly": true,
  "requiredMinimumVersion": "<company-approved version>",
  "permissions": {
    "disableBypassPermissionsMode": "disable",
    "deny": ["Bash(curl *)", "Bash(wget *)", "Read(~/.aws/**)", "Read(~/.ssh/**)"]
  },
  "sandbox": {
    "enabled": true,
    "failIfUnavailable": true,
    "allowUnsandboxedCommands": false,
    "network": {
      "allowManagedDomainsOnly": true,
      "allowedDomains": ["github.example-company.com", "artifactory.example-company.com"]
    },
    "filesystem": {
      "denyRead": ["~/"],
      "allowRead": ["~/work"],
      "allowWrite": ["~/work", "~/Library/Developer/Xcode/DerivedData"]
    }
  },
  "env": {
    "CLAUDE_CODE_USE_BEDROCK": "1",
    "AWS_REGION": "us-east-1",
    "ANTHROPIC_MODEL": "<approved inference profile id or ARN>",
    "HTTPS_PROXY": "http://gateway.devfence:3128",
    "HTTP_PROXY": "http://gateway.devfence:3128",
    "NO_PROXY": "localhost,127.0.0.1",
    "NODE_EXTRA_CA_CERTS": "/Library/DevFence/company-ca.pem",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
    "DISABLE_AUTOUPDATER": "1",
    "CLAUDE_CODE_SUBPROCESS_ENV_SCRUB": "1",
    "CLAUDE_CODE_ENABLE_TELEMETRY": "1",
    "OTEL_EXPORTER_OTLP_ENDPOINT": "https://otel.example-company.com"
  }
}
```

Host names, the gateway address and the model id above are placeholders. Notes on the choices:

- `allowManagedDomainsOnly` and `allowUnsandboxedCommands: false` make the sandbox admin-required, so repository settings cannot widen it.
- `failIfUnavailable` stops Claude Code from starting unsandboxed if Seatbelt is not available.
- Behind a TLS-inspecting proxy, Go tools such as `gh` may need `enableWeakerNetworkIsolation` to reach the macOS trust daemon; the docs flag it as a possible exfiltration path, so leave it off and give Go tools the CA file instead (`SSL_CERT_FILE`).
- The sandbox does not cover the Read, Edit and Write tools, hooks or MCP servers, which is why nono wraps the whole Claude Code process as well (see Architecture).
- Git over SSH does not work through the sandbox on macOS; use HTTPS remotes.

**Nesting with nono.** nono's Claude Code guide advises turning Claude Code's own sandbox off when nono wraps it, because both apply Seatbelt profiles to the same commands ([nono Claude guide](https://nono.sh/docs/cli/clients/claude.md)). So the default build ships two variants of this file: with nono (the recommended stack), `sandbox.enabled` is false and nono enforces network and files for the whole Claude Code process; without nono (fallback), the sandbox block above is used as written. Permissions, hooks, provider lock and `env` stay the same in both. Phase 1 showed the two cannot be combined: macOS refuses a second Seatbelt sandbox inside nono (see Developer bypass), so with nono `sandbox.enabled` must be false.

### Bedrock credentials

Keep long-lived AWS keys out of the guest. Two workable options, best first:

1. **Company LLM gateway.** Set `ANTHROPIC_BEDROCK_BASE_URL` to the gateway and `CLAUDE_CODE_SKIP_BEDROCK_AUTH=1`; the gateway signs Bedrock calls and applies per-user quotas and logging ([LLM gateway](https://code.claude.com/docs/en/llm-gateway.md)).
2. **Short-lived STS credentials.** Use `awsCredentialExport` (runs at session start, prints STS-shaped JSON) to fetch credentials from a company broker. Avoid the SSO browser refresh loop behind TLS inspection by running `aws sso login` on the host, not through `awsAuthRefresh` ([Bedrock](https://code.claude.com/docs/en/amazon-bedrock.md)).

The IAM role needs `bedrock:InvokeModel`, `bedrock:InvokeModelWithResponseStream`, `bedrock:ListInferenceProfiles` and `bedrock:GetInferenceProfile`. WebSearch is not available on Bedrock, and WebFetch makes a preflight call to `api.anthropic.com` unless `skipWebFetchPreflight` is set; deny WebFetch outright unless a use case needs it.

### Install and pin

Install a pinned version with the native installer, `curl -fsSL https://claude.ai/install.sh | bash -s <version>`, or from the company's internal mirror of the signed release ([setup](https://code.claude.com/docs/en/setup.md)). Each release has a GPG-signed `manifest.json` with SHA-256 checksums, so the image build verifies it before baking Claude Code into the guest image. Set `DISABLE_AUTOUPDATER` and update by rebuilding the image.

## Phased implementation plan

Six phases, each closed by an exit check rather than a date; Phase 1 proves the stack by hand on one MacBook M5 before any code is written, and Phases 2 and 3 build the Rust and Go tool in parallel.

| Phase | Work | Exit check |
| --- | --- | --- |
| 0. Approvals | Legal review of Tart and Softnet (FSL, OpenAI ownership), nono and herdr (Apache-2.0); security review of this design; identity proxy details (auth type, CA, allow-list process); Bedrock access and model ids; internal mirrors for Homebrew, Xcode, Claude Code, nono, herdr | Written sign-off; mirror URLs and proxy details known |
| 1. Manual prototype | Follow the setup instructions below on one M5 and one M4 Mac (the minimum supported), first with a stand-in gateway, later `devfence gw`; run a sample iOS app build, Simulator tests and a host-side device install | Every check in step 8 of the instructions passes on both Macs |
| 2. Spec and policy compiler | Write `spec/policy.schema.json`, `cli.md`, conformance cases; implement `policy validate` and `policy render` in Rust and Go side by side | Both binaries pass all render and CLI cases; differential fuzzing finds no disagreement |
| 3. Gateway and VM control | Implement `gw`, `vm`, `run`, `doctor` in both languages; pf anchor; Kerberos or mTLS upstream auth | Gateway conformance passes in both; `devfence doctor` green on M4 and M5 |
| 4. Image and packaging | Packer template for the guest image (Xcode, Claude Code, nono, herdr, managed settings, CA, non-admin dev user); signed policies; MDM package for the host; logs to the SIEM | Fresh Mac goes from MDM enrolment to a working workspace with one command |
| 5. Pilot and red team | One iOS team uses it daily; security runs prompt-injection exfiltration tests (paste sites, personal GitHub, DNS tunnelling, reading secrets, editing policy) | No successful exfiltration; developer friction issues triaged |
| 6. Rollout | Wider teams; version pinning and monthly image rebuilds; pick Rust or Go as the shipped binary, or keep both | Ops runbook and owner in place |

The Rust and Go work runs as two streams from Phase 2 on, gated by `spec/features.yaml`, so each feature lands in both before it is marked done.

## Development phase

Two rules apply to this project:

1. **Development may use a Claude subscription.** While the tooling is built, Claude Code in the development VM can sign in with a Claude subscription instead of Bedrock.
2. **The final tooling must never allow subscription use.** Bedrock is the only provider the product permits, and the product enforces that itself; it is not left to convention.

Where this section and the setup instructions differ, this section applies in the development phase only.

### What changes

| Area | Final product | Development phase |
| --- | --- | --- |
| Provider | Bedrock through the proxy | Claude subscription |
| Credentials in the guest | Company LLM gateway or short-lived STS | A subscription token in a file the agent cannot read; `/login` as the fallback |
| Model egress (nono `allow_domain`, gateway allow-list) | Bedrock endpoint | `api.anthropic.com`, `platform.claude.com`, `claude.ai` |
| Managed settings | `allowedProviders: ["bedrock"]` | `allowedProviders: ["anthropic"]`, `forceLoginMethod: "claudeai"` |
| Managed `env` | Bedrock variables | No Bedrock variables |
| Files in this repository | `guest/final/` | `guest/dev/` |

Everything else stays as designed: default-deny egress, the host gateway, nono, the Keychain denial, permission deny rules and the verification checks.

### Signing in

The default is a subscription token, because it needs neither the Keychain nor a credentials file the agent can read.

- **Create it** with `claude setup-token` on the host (Pro, Max, Ultra, Team or Enterprise; valid one year) and put it in `.env.dev` at the repository root as `CLAUDE_CODE_OAUTH_TOKEN=...`, mode 600. The file is listed in `.gitignore`. Never commit the token or put it in a policy file, managed settings, a VM share or a guest image, and do not share this repository's root folder into a VM while `.env.dev` exists.
- **Install it** with `guest/provision-dev.sh --with-token`, which copies it to `~dev/.config/devfence/claude-token` (mode 600) without printing it. The agent profile denies that folder.
- **Use.** `claude-safe` exports the token whenever that file exists; the token overrides any `/login` session. Set `DEVFENCE_NO_TOKEN=1` to skip it.
- **Tested 5 Dec 2026:** with the `/login` credentials removed, `claude-safe -p` and an interactive session both answer; no `~/.claude/.credentials.json` is created and nothing is written to the Keychain.
- **History.** Two earlier tokens from the same account worked for `claude -p` but failed every interactive request with "Credit balance is too low" (API error 400). The cause was not established; a newly issued token works.
- **Fallback: `/login`.** Without a token, run `claude-safe`, then `/login`, open the printed URL in the host's browser and paste the code back. It needs `claude.ai` and `platform.claude.com` from the guest. The Keychain is denied, so Claude Code stores the login in `~/.claude/.credentials.json` (mode 600) ([authentication](https://code.claude.com/docs/en/authentication.md)), which the agent can read because its profile must allow `~/.claude`. Prefer the token for that reason.

### Network

During development the guest allow-list is `api.anthropic.com`, `platform.claude.com` and `claude.ai` ([network config](https://code.claude.com/docs/en/network-config.md)). If no identity proxy is available, the gateway connects to the listed hosts directly and still denies everything else.

### Guardrails: the final tooling never uses a subscription

1. **Separate files.** `guest/final/` holds only the final launchers and `install.sh`, which installs `devfence`, the signed policy and the trusted keys, and renders the nono profiles, managed settings and gateway names from that policy; it stops if a signature does not verify or `devfence doctor` fails. The final launchers start through `devfence run --policy`, which at every start checks the installed policy again (signature, serial against the record, and that the profile and the managed settings are what the policy renders); `devfence-doctor` runs the self-test with the same checks. Development variants live in `guest/dev/` and are never installed by the image build.
2. **A failing check.** `just check-final` (`guest/check-final.sh`) renders the production example policies (signed with a test key) and fails if the rendered files, or anything under `guest/final/`, `guest/common/` or `gateway/final/`, mention an Anthropic or Claude host, an OAuth token, an API key, a forced login method or `/login`, if `allowedProviders` is not exactly `["bedrock"]`, if a profile or the gateway configuration allows a host that is not Bedrock, Apple OCSP or a company host, or if a production policy with provider `subscription` validates. It runs in CI on every pull request and before every image build.
3. **Policy schema.** `agents.claude.provider` takes `bedrock` or `subscription`. `subscription` is valid only when `metadata.environment` is `development` and the baseline does not set `forbidSubscription: true`. The company baseline sets it, and overlays can only narrow, so no overlay can turn it off. Rendering a `bedrock` policy always emits `allowedProviders: ["bedrock"]` and no Anthropic or Claude hosts. Conformance cases cover a `subscription` policy under the company baseline, which must fail validation with a stable error code, in both the Rust and Go binaries.
4. **Runtime checks.** `devfence doctor` and the image build verify the guest's managed settings allow only Bedrock, no `~/.claude/.credentials.json` or token file exists, and the gateway refuses `api.anthropic.com`, `claude.ai` and `platform.claude.com`.
5. **Gateway.** The final gateway allow-list contains no Anthropic or Claude host, and the gateway conformance suite tests that they are denied.
6. **Leaving development.** Log out, delete the credentials files and token, revoke the token, install with `guest/final/install.sh <policy name>` (or rebuild the guest image with it), and pass `just check-final`, `devfence doctor` and step 8 as written.

### Changes to the setup instructions

- **Step 6:** the managed settings are rendered from `spec/examples/dev-baseline.yaml` (target `claude`) by step 7.
- **Step 7:** `guest/provision-dev.sh` installs, all root-owned: `devfence` in `/usr/local/bin/`; the development policy in `/Library/DevFence/policy/`; `nono-agent.json` and `nono-test.json` in `/Library/DevFence/profiles/` and the managed settings, all three rendered from that policy inside the guest; then it runs `devfence doctor`. It also installs `claude-safe` and `devfence-test` in `/usr/local/bin/`, which only run from `~/work` or a VM share; and the hosts daemon that keeps `gateway.devfence` and the allowed API names pointing at the gateway.
- **Step 8:** `claude-safe -p "say hello"` and an interactive `claude-safe` session both answer through the subscription token; `devfence-test <scheme>` passes.

### To confirm in Phase 1

- The token is hidden from commands the agent runs (`CLAUDE_CODE_SUBPROCESS_ENV_SCRUB`); it showed as hidden on 5 Dec 2026, re-check after Claude Code updates.
- `/status` shows the subscription, not API billing, for token sessions.

### Development host status (5 Dec 2026)

The development Mac (M5 Max, macOS 27.2.1) has Tart 2.42.0, Softnet 0.26.0 (SUID root), Xcode 27.2 with the iOS 27.2 Simulator runtime, Go 1.27.4 and the rest of the host tooling installed. Tart and Softnet now install from `openai/tools/tart` and `openai/tools/softnet`; the `cirruslabs/cli` formulae named in step 1 have moved.

Done on this Mac: the `ios-dev` guest (6 CPUs, 16 GB, 150 GB) with Xcode 27.2, nono 0.83.0, herdr and Claude Code 2.1.337; Softnet default-deny with the gateway; subscription token sign-in under nono; the step 8 network and file checks; a sandboxed build and Simulator tests of a sample app; the host pf anchor; herdr panes through `claude-safe`.

Still open in Phase 1: a device install from the host, and the whole run on an M4 Mac, the minimum supported model.

Phase 3 is written: `gw`, `vm`, `run` and `doctor` exist in both languages, and `just up` runs the host side through them (`devfence vm up`, the pf anchor from `policy render --target pf`, `devfence gw`). `spec/gw.md` and `conformance/gw` define `devfence gw`, and both implementations pass. It tunnels `CONNECT` and forwards plain HTTP requests (system OCSP checks on port 80), and gets a Kerberos or keychain credential for the identity proxy from a helper program (`gateway/helpers`; the Kerberos helper is untested against a real KDC). It speaks TLS to an `https://` identity proxy and offers a client certificate for auth type `mtls`, from PEM files; a key that stays in the keychain is not supported yet. Policies carry a detached Ed25519 signature (`<policy>.sig`, format in `spec/policy.md`, made by `tools/sign-policy.sh`) that every command verifies against `--trusted-keys`; a policy also carries a `serial`, and a Mac refuses one older than the newest it has accepted (`devfence policy accept` and `--min-serials`, Rollback in `spec/policy.md`). `devfence vm up|status|down` (`spec/vm.md`) starts the Tart VM in the foreground with the policy's isolation arguments and shares; creating the VM from an image and loading the pf anchor are not part of it yet. `devfence run -- <command>` (`spec/run.md`) is the guest launcher for the final product: it checks the working folder and the profile file, drops subscription and API key variables, and starts the command under nono with the agent or test profile. The development launchers `claude-safe` and `devfence-test` stay for the subscription phase. `devfence doctor` (`spec/doctor.md`) is the guest self-test: the installed nono profiles and managed settings equal what the policy renders, no subscription credentials exist when the provider is Bedrock, the gateway allows every listed host and refuses others, a direct connection and a DNS query get nowhere, and, run inside the sandbox with `--sandboxed`, the denied paths cannot be read. `run` and `doctor` pass the conformance suite and have been run inside the guest with the real nono; the development provisioning installs `devfence` and everything it renders. `DEVFENCE_GW=go just up` (or `rust`) runs it in place of tinyproxy.

## Setup instructions (Phase 1 prototype)

These eight steps build the full stack by hand on one Mac, so the design can be proven before `devfence` exists; later `devfence vm up` and the guest image replace steps 2 to 7. Host names, IPs and versions are placeholders; flags were checked against each tool's docs on 4 Dec 2026, and file layouts marked "check" must be validated with the tool itself.

**1. Host prerequisites (MacBook M4 or later, macOS 15 or later).** Install Tart and Softnet from the company's Homebrew mirror, then give Softnet the privilege it needs, as its README describes (SUID root or passwordless sudo; it drops privileges after start).

```bash
brew install cirruslabs/cli/tart cirruslabs/cli/softnet
tart --version
```

**2. Create the guest VM.** Either clone a pinned Xcode image that the company has mirrored into its own registry, or build one from an Apple restore image. Build from macOS 15 or later so Apple Account sign-in works in the guest.

```bash
# from the company's mirror of ghcr.io/cirruslabs/macos-<release>-xcode
tart clone registry.example-company.com/macos/xcode:<pinned-tag> ios-dev
# or from an Apple restore image
tart create --from-ipsw latest ios-dev
tart set ios-dev --cpu 6 --memory 16384 --disk-size 150
```

Cloned Tart images ship with user `admin` and password `admin`; change the password and create a separate non-admin user `dev` on first boot.

**3. The gateway on the host.** `devfence gw` is the gateway (`spec/gw.md`). It must listen only on the VM network's host address. With Softnet that address changes at every start (see step 4), so `dev-up.sh` reads it from the VM's bridge after the VM is up (`gateway/bridge.sh`; the bridge is `bridge100` only for the first VM on the Mac, so it is looked up) and starts:

```sh
devfence gw --listen <bridge address>:3128 --allow-from <bridge subnet> --trusted-keys <keys> <policy>
```

The first prototype used tinyproxy as a stand-in; it is gone from the repository. For the identity proxy hop see `spec/gw.md`: Kerberos or keychain credentials through a helper program, or a client certificate.

**4. Run the VM with default-deny egress and scoped shares.**

`devfence vm up <policy>` builds this command from the policy (`spec/vm.md`); by hand it is:

```bash
tart run ios-dev \
  --net-softnet-block=0.0.0.0/0 \
  '--net-softnet-allow=out proto tcp @host port 3128,in proto tcp @host port 22' \
  --dir=app:$HOME/dev/payments-ios \
  --dir=specs:${HOME}/dev/api-specs:ro
```

Shares appear in the guest under `/Volumes/My Shared Files/<name>`; `specs` is read-only at the VM boundary. Write `${HOME}`, not `$HOME`, before a `:ro` suffix in zsh, or `:r` is read as a modifier and the path is wrong.

**Softnet picks its own network.** With Softnet the VM does not get `192.168.64.0/24`. Softnet creates a private `/29` network that avoids the host's existing subnets, and it chooses a different one at every start (seen on 5 Dec 2026: `192.168.86.32/29`, `192.168.82.208/29`, `172.31.44.56/29`, `192.168.96.96/29`). A fixed address such as `192.168.64.1/32` therefore matches nothing. Use the target `@host`, which Softnet resolves to the VM network's gateway, that is this Mac. The two rules above let the VM open TCP connections to the host on port 3128 only (the gateway) and let the host open TCP connections to the VM on port 22 only (SSH). Everything else is blocked, including DNS, ping and the local network. Anything that needs the gateway's address must follow it:

- On the host, `dev-up.sh` reads the bridge address after the VM starts (`gateway/bridge.sh`) and passes it to `devfence gw` as `--listen` and `--allow-from`.
- In the guest, a root LaunchDaemon keeps the name `gateway.devfence` pointing at the default gateway, and nono's `upstream_proxy` uses `gateway.devfence:3128`.
- The pf anchor in step 5 must be generated the same way, not hard-coded.

SSH key login may fail while the guest is still starting; wait for the login screen or desktop and retry.

**5. Add the host pf anchor as a second wall.** pf is not an Apple-supported API, so treat it as defence in depth only. The rules are generated for the VM's bridge at each VM start, because the subnet changes every time and the bridge's name can differ (see step 4). For `bridge100`:

```text
# anchor "devfence", from: devfence policy render --target pf --vm-net <subnet> --host-ip <address>
vm_net = "<bridge subnet>"
host_ip = "<bridge address>"
pass in quick on bridge100 inet proto tcp from $vm_net to $host_ip port 3128 keep state
pass out quick on bridge100 inet proto tcp from $host_ip to $vm_net port 22 keep state
pass in quick on bridge100 inet proto udp from any port 68 to any port 67
block drop in quick on bridge100 inet from $vm_net to any
block drop in quick on bridge100 inet6 all
```

`sudo zsh gateway/pf-anchor.sh up <rules file>` (the file is the rendered `pf` target) adds an `anchor "devfence"` line to `/etc/pf.conf` once (keeping a backup), loads the rules into that anchor and enables pf; `down` flushes them and `status` shows the per-rule counters. The `pass out` rule keeps state so that replies to the host's SSH sessions get back in. `just up` (`dev-up.sh`) starts the VM, loads the anchor and runs the gateway in one terminal. macOS updates can reset `/etc/pf.conf`; `up` adds the line again.

Tested 5 Dec 2026 with the anchor loaded: SSH from the host, the gateway (200 for an allowed host, 403 for another) and `claude-safe` work; other host ports, ping, direct internet and DNS from the VM stay blocked. Softnet blocks the same traffic first, so these checks do not exercise pf on its own; use the counters from `status`, or a VM started without Softnet rules, to see pf block by itself.

The DHCP rule lets the VM get and renew its address.

**6. Prepare the guest (as `admin`).**

```bash
# trust the company CA system-wide
sudo security add-trusted-cert -d -r trustRoot \
  -k /Library/Keychains/System.keychain /Volumes/My\ Shared\ Files/specs/company-ca.pem
sudo mkdir -p /Library/DevFence && sudo cp company-ca.pem /Library/DevFence/
# point macOS and Xcode at the gateway
sudo networksetup -setsecurewebproxy Ethernet gateway.devfence 3128
sudo networksetup -setwebproxy Ethernet gateway.devfence 3128
# tools from internal mirrors, pinned
brew install nono herdr
curl -fsSL https://claude.ai/install.sh | bash -s <approved-version>   # or the internal mirror
# managed settings, root-owned, not writable by dev
sudo mkdir -p "/Library/Application Support/ClaudeCode"
sudo cp managed-settings.json "/Library/Application Support/ClaudeCode/"
sudo chown -R root:wheel "/Library/Application Support/ClaudeCode"
```

Use the managed settings from the Bedrock section, with `sandbox.enabled` set to false while nono wraps Claude Code.

**7. Set up nono and herdr for the `dev` user.** Copy nono's Claude profile into a company profile rather than extending it, so its `~/Library/Keychains` grant can be removed. Check the result with `nono profile validate` and `nono profile show`.

```jsonc
// ~/.config/nono/profiles/company-claude.json (check field layout with `nono profile schema`)
{
  "workdir": { "access": "readwrite" },
  "filesystem": {
    "allow": ["/Volumes/My Shared Files/app", "~/.claude", "~/Library/Developer/Xcode/DerivedData"],
    "read": ["/Volumes/My Shared Files/specs"],
    "allow_file": ["~/.claude.json"],
    "read_file": ["~/.gitconfig"],
    "deny": ["/Volumes/My Shared Files/app/Config/Secrets.xcconfig", "~/.ssh", "~/.aws", "~/Library/Keychains"]
  },
  "network": {
    "block": false,
    "allow_domain": ["bedrock-runtime.us-east-1.amazonaws.com", "github.example-company.com", "artifactory.example-company.com"],
    "upstream_proxy": "gateway.devfence:3128"
  }
}
```

Then a launcher that herdr uses for every agent pane:

```bash
# /usr/local/bin/claude-safe (root-owned, mode 755)
#!/bin/zsh
[[ "${HERDR_ENV:-}" == 1 ]] && export HERDR_AGENT=claude
exec nono run --profile company-claude --audit-integrity -- claude "$@"
```

In a herdr pane, start agents with `claude-safe`. herdr runs outside the sandbox, as the developer's tool; only the agents in its panes are sandboxed.

**Do not install herdr's Claude integration** (`herdr integration install claude`). It adds a `SessionStart` hook that reports to herdr's control socket (`~/.config/herdr/herdr.sock`). That socket can send keys to any pane and run commands in panes that are not sandboxed, so an agent that reaches it escapes nono. The agent profile does not grant it, and managed settings allow managed hooks only, which should also stop the hook (not tested separately). The `HERDR_AGENT` hint is enough for herdr to recognise the pane.

Tested 5 Dec 2026 (herdr 0.9.5): a pane running `claude-safe` is listed as agent `claude`; `herdr agent prompt` delivers a prompt and the status goes `working` then `idle`; from inside the agent sandbox, `herdr pane list` and a direct connect to the socket both fail with "Operation not permitted". Without the hook herdr does not learn the Claude session id, so herdr features that depend on it are unavailable.

herdr's `[terminal] default_shell` takes only an executable path, so if every pane must be sandboxed, point it at a root-owned wrapper that runs `nono run --profile company-claude -- /bin/zsh`. Such a pane cannot then start `claude-safe` or `devfence-test`, because sandboxes do not nest.

**8. Verify.** Run these as `dev` inside the guest; each line states the expected result. Phase 1 is done when all pass on both the M4 and the M5.

```bash
curl -sS --max-time 5 --noproxy '*' https://example.com          # fails: no direct route
curl -sS --max-time 5 https://example.com                        # fails: gateway denies host
curl -sS https://github.example-company.com -o /dev/null -w '%{http_code}\n'   # succeeds via proxy
dig +time=2 @8.8.8.8 example.com                                 # times out: no DNS out
nono run --profile company-claude -- cat "/Volumes/My Shared Files/app/Config/Secrets.xcconfig"   # denied
nono run --profile company-claude -- touch "/Volumes/My Shared Files/specs/x"                     # denied
nono why --profile company-claude --path ~/Library/Keychains           # explains the denial (check syntax)
claude-safe -p "say hello"                                       # answers via Bedrock; /status shows Bedrock and the proxy
xcodebuild -scheme <App> -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO OTHER_SWIFT_FLAGS=-disable-sandbox build   # inside claude-safe's profile: passes
devfence-test <App>                                              # Simulator tests under the wider company-dev profile: passes and exits
```

### Findings from the Phase 1 sandbox runs (5 Dec 2026)

- **Split of work.** The agent profile (`company-claude`) builds and runs fast checks. Simulator tests need CoreSimulator write access, a connect grant on `/private/var/tmp` (launchd sockets) and `signal_mode: allow_all`, so they run under a wider `company-dev` profile through `devfence-test`, never inside the agent's sandbox. The agent profile stays a subset of `company-dev` (checked with `jq`). Running the Simulator tests from the agent profile fails fast (exit 65) instead of hanging.
- **Macros.** Swift's macro plugin sandbox cannot nest inside nono; pass `OTHER_SWIFT_FLAGS=-disable-sandbox`. The outer nono sandbox still applies.
- **The `xcodebuild` hang** after passing tests was nono's default signal isolation: `xcodebuild` could not signal the test app. `security.signal_mode: allow_all` in `company-dev` fixes it. The agent profile does not get it.
- **Sandboxes cannot nest.** macOS refuses a second Seatbelt profile in an already sandboxed process, and nono's supervisor cannot run inside nono. The wrapped login shell is dropped; `claude-safe` (agent) and `devfence-test` (developer) are sibling entry points. Details are under Developer bypass.
- **DNS pin.** nono resolves a name locally before it forwards to its upstream proxy. DNS is blocked in the VM, so each request stalled 20 s or more. The guest's hosts daemon pins the allowed API names to the gateway address; traffic still goes through the proxy by hostname.
- **Still blocked:** the gateway sees only CONNECT requests, so it logs host names and ports, not paths.

On the host, confirm the gateway log shows each allowed and denied connection, then install the built app on a phone with `xcrun devicectl device install app --device <udid> <path>.app`.

## Open questions and risks

- [ ] **Identity proxy auth.** Kerberos, mTLS or token? This decides how the host gateway authenticates upstream; Go has mature Kerberos libraries, Rust's are thinner, which may make this the first real Rust and Go difference.
- [ ] **Tart licensing.** The LICENSE file says FSL-1.1-ALv2 with OpenAI as copyright holder, and Cirrus Labs said in April 2026 that fees stopped and a more permissive licence is coming. Legal must confirm company use; Lume plus pf is the fallback.
- [ ] **Seatbelt on the newest macOS.** nono and Claude Code both rely on the deprecated `sandbox-exec` mechanism; Phase 1 must confirm it on the macOS release the company ships.
- [ ] **nono maturity.** Pre-1.0 with frequent releases and recent security advisories. Pin a version, mirror it, and track its advisories.
- [ ] **GitHub exfiltration.** The proxy must limit GitHub to the company's organisation; otherwise `git push` to a personal repo is an open door.
- [ ] **Apple services through the proxy.** Code signing, Simulator runtime downloads and Apple Account sign-in need specific Apple hosts; list them during Phase 1 and decide proxy versus direct egress.
- [ ] **Two-VM limit.** macOS allows two guest VMs per Mac, so parallel agents share one VM through herdr rather than one VM each.
- [ ] **Physical device testing** stays on the host until iPhone USB passthrough is proven.

## Sources

All pages opened on 4 Dec 2026.

- nono: [GitHub repo](https://github.com/nolabs-ai/nono), [README](https://raw.githubusercontent.com/nolabs-ai/nono/main/README.md), [releases](https://github.com/nolabs-ai/nono/releases), [crates.io nono-cli](https://crates.io/api/v1/crates/nono-cli), [introduction](https://nono.sh/docs/introduction.md), [networking](https://nono.sh/docs/cli/features/networking.md), [Seatbelt internals](https://nono.sh/docs/cli/internals/seatbelt.md), [flags](https://nono.sh/docs/cli/usage/flags.md), [Claude Code client](https://nono.sh/docs/cli/clients/claude.md), [profile authoring](https://nono.sh/docs/cli/features/profile-authoring.md)
- herdr: [GitHub repo](https://github.com/ogulcancelik/herdr), [README](https://raw.githubusercontent.com/ogulcancelik/herdr/master/README.md), [LICENSE](https://raw.githubusercontent.com/ogulcancelik/herdr/master/LICENSE), [releases](https://github.com/ogulcancelik/herdr/releases), [herdr.dev](https://herdr.dev), [configuration](https://herdr.dev/docs/configuration/), [agents](https://herdr.dev/docs/agents/)
- Claude Code: [sandboxing](https://code.claude.com/docs/en/sandboxing.md), [managed settings](https://code.claude.com/docs/en/managed-settings.md), [network config](https://code.claude.com/docs/en/network-config.md), [Amazon Bedrock](https://code.claude.com/docs/en/amazon-bedrock.md), [environment variables](https://code.claude.com/docs/en/env-vars.md), [setup](https://code.claude.com/docs/en/setup.md), [monitoring](https://code.claude.com/docs/en/monitoring-usage.md), [hooks](https://code.claude.com/docs/en/hooks.md), [permissions](https://code.claude.com/docs/en/permissions.md), [LLM gateway](https://code.claude.com/docs/en/llm-gateway.md), [sandbox-runtime](https://github.com/anthropic-experimental/sandbox-runtime)
- Tart and Softnet: [Tart repo](https://github.com/cirruslabs/tart), [Tart LICENSE](https://raw.githubusercontent.com/cirruslabs/tart/main/LICENSE), [Tart run flags](https://github.com/cirruslabs/tart/blob/main/Sources/tart/Commands/Run.swift), [Tart releases](https://github.com/cirruslabs/tart/releases), [tart.run licensing (stale)](https://tart.run/licensing/), [Softnet README](https://github.com/cirruslabs/softnet/blob/main/README.md), [Cirrus Labs announcement](https://cirruslabs.org/)
- Other VM tools: [Lume](https://github.com/trycua/cua/blob/main/libs/lume/README.md), [UTM](https://github.com/utmapp/UTM), [VirtualBuddy](https://github.com/insidegui/VirtualBuddy), [Apple container](https://github.com/apple/container), [Anka Develop](https://github.com/veertuinc/anka-docs/blob/master/anka-develop.md), [Parallels KB 128867](https://kb.parallels.com/128867)
- Apple platform: [Eclectic Light on Sequoia virtualisation](https://eclecticlight.co/2024/06/17/how-sequoia-changes-virtualisation-on-apple-silicon/), [Eclectic Light on Apple silicon virtualisation](https://eclecticlight.co/2026/04/29/virtualisation-on-apple-silicon-macs-is-different/), [VZUSBPassthroughDevice](https://developer.apple.com/documentation/virtualization/vzusbpassthroughdevice.md), [VZVmnetNetworkDeviceAttachment](https://developer.apple.com/documentation/virtualization/vzvmnetnetworkdeviceattachment.md), [WWDC26 session 224](https://developer.apple.com/videos/play/wwdc2026/224/), Apple forums threads [796868](https://developer.apple.com/forums/thread/796868), [845455](https://developer.apple.com/forums/thread/845455), [776914](https://developer.apple.com/forums/thread/776914), [776505](https://developer.apple.com/forums/thread/776505), [827663](https://developer.apple.com/forums/thread/827663)
- GitHub Actions: [hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), [larger runners](https://docs.github.com/en/actions/reference/runners/larger-runners)

Not verified: an official copy of Apple's macOS licence text (the two-VM clause comes from a forum quote and Eclectic Light), iPhone USB passthrough, Lume's licence, herdr's latest release date, and the exact nono profile field layout (the example in step 7 is built from the docs' field list).
