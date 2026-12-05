# Policy semantics

`policy.schema.json` defines the shape of a policy. This file defines the rules a schema
cannot express. Both implementations must apply them identically; every rule has a stable
error code (see `cli.md` for how codes are reported).

A policy file is YAML 1.2 restricted to the JSON data model: no anchors, aliases, tags or
duplicate keys (`DF-P002`).

## Baselines and overlays

- A **baseline** is a policy without `metadata.extends`. An **overlay** names exactly one
  baseline in `metadata.extends`. Overlays of overlays are not allowed (`DF-P012`).
- `extends` is resolved by name: `<policy-dir>/<name>.yaml`. A missing file is `DF-P010`.
  The file's `metadata.name` must equal `<name>` (`DF-P013`).
- An overlay's `metadata.environment` must equal the baseline's (`DF-P014`).
- These sections belong to the baseline only; an overlay that sets one is `DF-P011`:
  `constraints`, `identityProxy`, `audit`.

The **effective policy** is what gets rendered. For each section: when the overlay omits
it, the baseline's value is used; when the overlay sets it, the rules below apply.

## Egress

- **Default deny.** A host that is not listed cannot be reached.
- `egress.viaProxy` in an overlay must be a subset of the baseline's list (`DF-P020`). The
  effective list is the overlay's.
- `egress.direct` in an overlay may repeat baseline entries unchanged. A new or changed
  entry is allowed only when the baseline sets `constraints.allowDirectEgressOverlays: true`
  (`DF-P021`).
- A host may appear once per list, and not in both lists (`DF-P022`).
- `expires` must be a real calendar date (`DF-P023`). An entry whose date is before the
  current date (UTC) is dropped from the effective policy with warning `DF-W001`; it is not
  an error. The current date can be fixed with `--now` so that results are reproducible.
- When the effective `agents.claude.provider` is `bedrock`, no listed host may be
  `anthropic.com`, `claude.ai`, `claude.com` or a subdomain of one (`DF-P050`).

## Filesystem

- **Default deny.** A path with no matching rule has access `none`.
- **Most specific path wins.** The access at a path is the access of the rule with the
  longest path that equals it or is a parent folder of it. Only `kind: dir` rules match
  paths below them. Access is ordered `none < ro < rw`.
- A path may appear once per scope (`DF-P032`); `scope: all` counts for both scopes.
- Share names are unique (`DF-P034`). A share is mounted in the guest at
  `/Volumes/My Shared Files/<name>`.
- A rule at or below a share with `mode: ro` cannot have `access: rw` (`DF-P031`).
- A rule with access `ro` or `rw` cannot sit below a `kind: dir` rule with access `none`
  (`DF-P037`); the sandbox cannot grant inside a denied folder.
- **Reserved paths.** devfence manages these itself (see `render.md`); a rule at or below
  one is `DF-P038`: `~/.claude`, `~/.claude.json`, `~/.config/devfence`, `~/.ssh`, `~/.aws`,
  `~/Library/Keychains`, `~/Library/Developer/CoreSimulator`, `/private/var/tmp`.
- **Overlay shares.** Each overlay share must have the name of a baseline share, and its
  mode cannot exceed the baseline's (`DF-P033`). The overlay supplies `hostPath`; the
  baseline may leave it out. A policy with `extends` whose effective share has no
  `hostPath` is `DF-P035`. Baseline shares the overlay omits are not mounted.
- **Overlay rules.** For each overlay rule, the baseline's access at that path, in that
  scope, must be at least the rule's access (`DF-P030`). The effective access at any path is
  the lower of the baseline's and the overlay's, so a baseline `none` or `ro` rule can
  never be lifted. A path that both declare must have the same `kind` (`DF-P036`).
- **Effective rules.** For each scope (`agent`, `test`): take the paths of all baseline and
  overlay rules in that scope; give each the lower of the two accesses at that path; then
  drop every rule whose access equals what its nearest remaining parent rule already gives
  (or `none` when it has no parent rule).

## Agents

- `agents.claude.provider: subscription` requires `metadata.environment: development`
  (`DF-P041`) and a baseline that does not set `constraints.forbidSubscription: true`
  (`DF-P040`). A baseline that sets `forbidSubscription: true` and itself uses
  `subscription` is also `DF-P040`.
- `provider: bedrock` requires `model` (`DF-P044`), and the effective `egress.viaProxy`
  must hold exactly one host of the form `bedrock-runtime.<region>.amazonaws.com`
  (`DF-P046`); the region is taken from it.
- An overlay cannot change `provider`, `model` or `minimumVersion` (`DF-P043`).
- An overlay's `denyTools` must contain every entry of the baseline's (`DF-P042`).
- An overlay cannot turn on `agents.herdr.enabled` or `testRunner.simulator` when the
  baseline has it off or unset (`DF-P045`).

## Sandbox profiles

One policy renders two nono profiles:

| Profile | Used by | Gets |
| --- | --- | --- |
| `agent` | `devfence run -- claude` | Rules with scope `all` or `agent`, plus Claude Code's own state |
| `test` | `devfence run --profile test -- ...` | Rules with scope `all` or `test`, plus the Simulator grants when `testRunner.simulator` is true |

The `agent` profile never gets the Simulator grants, a unix socket grant, or a signal mode
other than isolated. macOS does not allow one sandbox inside another, so the two profiles
are used by sibling processes, never nested.

## Signature

A policy `p.yaml` is signed by a detached signature `p.yaml.sig`. `policy validate` and
`policy render` refuse a missing (`DF-S001`) or invalid (`DF-S002`) signature unless
`--no-verify-signature` is given, which is accepted only when the policy's
`metadata.environment` is `development` (`DF-S003`). The signature format is decided in
Phase 3.

## No credentials

The schema has no field for a secret. Proxy authentication material comes from the host
keychain or a Kerberos ticket when the gateway starts.
