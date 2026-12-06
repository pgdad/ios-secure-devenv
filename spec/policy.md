# Policy semantics

`policy.schema.json` defines the shape of a policy. This file defines the rules a schema
cannot express. Both implementations must apply them identically; every rule has a stable
error code (see `cli.md` for how codes are reported).

A policy file is YAML 1.2 restricted to the JSON data model: one document; no anchors,
aliases, tags or duplicate keys; mapping keys are plain or quoted strings. The file is UTF-8
without a byte-order mark and holds no tab character; write a tab inside a double-quoted
string as `\t`. YAML libraries disagree on such details, so they are refused. Any of
these is `DF-P002`.
Scalars are typed by these rules only, so that every implementation reads a file the same
way:

- quoted and block scalars are strings;
- plain `null`, `~` and the empty scalar are null; plain `true` and `false` are booleans;
- a plain scalar matching `-?(0|[1-9][0-9]*)` that fits a signed 64-bit integer is an integer;
- every other plain scalar is a string (so `1.5`, `yes` and `0x10` are strings).

## Baselines and overlays

- A **baseline** is a policy without `metadata.extends`. An **overlay** names exactly one
  baseline in `metadata.extends`. Overlays of overlays are not allowed (`DF-P012`).
- `extends` is resolved by name: `<policy-dir>/<name>.yaml`. A missing file is `DF-P010`.
  The file's `metadata.name` must equal `<name>` (`DF-P013`).
- An overlay's `metadata.environment` must equal the baseline's (`DF-P014`).
- These sections belong to the baseline only; an overlay that sets one is `DF-P011`:
  `constraints`, `identityProxy`, `audit`, `vm`.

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
  baseline may leave it out, and an overlay share without one takes the baseline's. A policy with `extends` whose effective share has no
  `hostPath` is `DF-P035`. Baseline shares the overlay omits are not mounted.
- **Overlay rules.** For each overlay rule, the baseline's access at that path, in that
  scope, must be at least the rule's access (`DF-P030`). The effective access at any path is
  the lower of the baseline's and the overlay's, so a baseline `none` or `ro` rule can
  never be lifted. A path that both declare must have the same `kind` (`DF-P036`).
- **Effective rules.** For each scope (`agent`, `test`): take the paths of all baseline and
  overlay rules in that scope; give each the lower of the two accesses at that path; then
  drop every rule whose access equals what its nearest remaining parent rule already gives
  (or `none` when it has no parent rule).

## VM image

`vm.image` names the image the VM is created from: a registry image pinned by digest,
`<repository>@sha256:<digest>`. A tag is not accepted by the schema, because a tag can be
moved to other content. The section belongs to the baseline, so a team overlay cannot
choose another image. `devfence vm reset <file>` creates the VM from it (`vm.md`).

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

## Evaluation order

1. Read the file (`exit 5` when unreadable), parse it (`DF-P002`), check it against the
   schema (`DF-P001`, one per distinct failing location). Any error stops here.
2. Signature checks (`DF-S` codes) for this file; a baseline's signature is checked in
   step 3, once the baseline has passed the schema.
3. With `extends`: load the baseline. `DF-P010`, `DF-P012`, `DF-P013`, or a `DF-P002` or
   `DF-P001` in the baseline (reported with the baseline's name) stop here.
4. **Own checks** on the baseline: `DF-P022`, `DF-P023`, `DF-P031`, `DF-P032`, `DF-P034`,
   `DF-P037`, `DF-P038`, `DF-P040`, `DF-P041`, `DF-P044`, `DF-P046`, `DF-P050`. For an
   overlay, any error in its baseline is reported with the baseline's name and stops here.
5. For an overlay: its own checks (the same list without `DF-P044` and `DF-P046`, using the
   baseline's provider and constraints where the overlay has none), then the overlay
   checks: `DF-P011`, `DF-P014`, `DF-P020`, `DF-P021`, `DF-P030`, `DF-P033`, `DF-P035`,
   `DF-P036`, `DF-P042`, `DF-P043`, `DF-P045`, and `DF-P046` when the overlay sets
   `egress.viaProxy`.
6. Warnings (`DF-W001`) for expired entries of the effective `egress.direct`, reported
   against the policy that contains the entry.

Details that fix the result:

- `extends: []` is the same as no `extends`.
- Two direct egress entries are the same when host, the set of ports, `reason`,
  `approvedBy` and `expires` are equal.
- The effective `agents.claude` is the baseline's, with the overlay's `denyTools` when the
  overlay gives one. The effective `agents.herdr.enabled` and `testRunner.simulator` are
  the overlay's value when set, else the baseline's.
- The effective shares are the overlay's when it has `filesystem.shares`, else the
  baseline's. `DF-P031` in an overlay uses the effective shares.
- `DF-P037` looks at the nearest parent `kind: dir` rule in the same scope.
- `DF-P035` is also reported by `policy render --target vm` for a policy without `extends`.

## Signature

A policy `p.yaml` is signed by a detached signature in `p.yaml.sig`, next to it. Every
command that reads a policy needs exactly one of two flags:

- `--trusted-keys <file>`: verify the signature of the policy and, for an overlay, of its
  baseline (`<baseline>.yaml.sig` in the policy folder). Each file is signed on its own.
- `--no-verify-signature`: verify nothing. Accepted only when the `metadata.environment`
  of the policy named on the command line is `development` (`DF-S003`).

**What is signed.** The Ed25519 signature (RFC 8032) is over the 19 bytes
`devfence-policy-v1` plus a line feed, followed by the exact bytes of the policy file.

**Signature file.** Exactly three lines, each ended by one line feed, and nothing else:

```text
devfence-signature-v1
key: <key id>
signature: <base64>
```

The key id matches `[a-z0-9][a-z0-9-]{0,62}`. The signature is the 64 bytes in standard
base64 with padding: 88 characters, canonical (unused bits zero).

**Trusted keys file.** One key per line: `<key id> <base64>`, separated by one space,
where the base64 is the 32 byte public key (44 characters, canonical). Empty lines and
lines that start with `#` are skipped. Lines end with a line feed. A line of any other
shape, or a key id that appears twice, makes the whole file invalid.

**Diagnostics.**

- `DF-S004`: the trusted keys file cannot be read or is invalid. No signature is checked.
- `DF-S001`: the signature file does not exist.
- `DF-S002`: the signature file has another shape, names a key id that is not in the
  trusted keys, or the signature does not verify.

`DF-S001` and `DF-S002` carry the name of the policy they are about; a baseline's
signature is checked once the baseline has passed the schema. A signature error does not
stop the other checks.

A signature says who approved these bytes. It does not say they are the newest; that is
what the serial is for (Rollback, below). `tools/sign-policy.sh` signs with `openssl`; any
Ed25519 signer that produces this file works.

## Rollback

An old policy keeps its valid signature for ever, so someone who controls how policies
reach a Mac, but not the signing key, could put back an older, wider one. Two things stop
that: a serial in the policy, and a record on the Mac of the newest serial accepted.

**Serial.** `metadata.serial` is an integer from 1 to 999999999999 that the signer raises
with every new version of that policy. A policy without one has serial 0.

**Serial record.** A text file with one line per policy, `<name> <serial>`, separated by
one space: the name as `metadata.name`, the serial as `[1-9][0-9]{0,11}`. Empty lines and
lines that start with `#` are skipped. Lines end with a line feed. A line of any other
shape, or a name that appears twice, makes the whole file invalid. The file belongs to
root, so that only an install can raise it.

**The check.** Every command that reads a policy takes `--min-serials <file>`. With it,
for the policy named on the command line and, for an overlay, its baseline: when the
record holds a serial for the policy's name and the policy's serial is lower, that is
`DF-S005`, reported with that policy's name. A name the record does not hold is not
checked. When the file cannot be read or is invalid, that is `DF-S006` and no serial is
checked; a file that does not exist is unreadable. The top policy is checked with its
signature in step 2 of the evaluation order and the baseline in step 3; like a signature
error, a serial error does not stop the other checks.

**Accepting.** `devfence policy accept --min-serials <file> ... <file>` does what
`policy validate` does, except that a record file that does not exist counts as an empty
record. When the exit code would be 0, it then raises the record: the serial of the
policy and of its baseline replace the recorded ones where they are higher (a serial of 0
is not recorded), every other entry is kept, and the file is written anew with one line
per entry, sorted by name, replacing the old file in one step. If it cannot be written,
the exit code is 5. With any error nothing is written. Install scripts run it as root;
nothing else writes the record. In the guest the launchers give the record to
`devfence run --policy` at every start (`run.md`).

A rollback is only noticed on a Mac that has accepted the newer policy, and only by the
commands that are given `--min-serials`. Removing the record removes the protection, so
the commands treat a missing record as an error.

## No credentials

The schema has no field for a secret. Proxy authentication material comes from the host
keychain or a Kerberos ticket, through the gateway's credential helper (`gw.md`).
