# devfence command line contract

Both implementations must behave identically for everything in this file. Only the
commands of Phase 2 are specified so far.

## Commands

```text
devfence policy validate [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                         [--no-verify-signature] <file>
devfence policy render   --target nono-agent|nono-test|claude|gw|vm|pf
                         [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--no-verify-signature]
                         [--guest-home <path>]
                         [--vm-net <cidr> --host-ip <ipv4> [--interface <name>]] <file>
devfence version
```

- `--policy-dir` is where baselines named in `extends` are looked up. Default: the folder
  of `<file>`.
- `--now` fixes the current date for expiry checks. Default: today, UTC.
- `policy render` validates first; on any error it writes nothing to stdout. Warnings are
  reported as for `validate`.
- `--guest-home` is the home folder of the guest user, default `/Users/dev`.
- `--vm-net` and `--host-ip` are required for `--target pf` and a usage error otherwise;
  `--interface` defaults to `bridge100`.
- The output of each target is specified byte for byte in `render.md`.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. Warnings may have been reported |
| 1 | Internal error |
| 2 | Usage error: unknown command or flag, missing argument |
| 3 | The policy is invalid (`DF-P` codes). Also used when `DF-P` and `DF-S` errors occur together |
| 4 | Signature missing or invalid (`DF-S` codes) |
| 5 | A file could not be read |

## Diagnostics

Diagnostics go to stderr, one per line, sorted by policy, then pointer, then code. `text` format:

```text
error DF-P020 payments-ios-team#/egress/viaProxy/2/host: host is not in the baseline
warning DF-W001 bank-baseline#/egress/direct/0: entry expired on 2026-06-30 and was dropped
```

`json` format is one JSON object per line with exactly these keys, in this order:

```json
{"severity":"error","code":"DF-P020","policy":"payments-ios-team","pointer":"/egress/viaProxy/2/host","message":"host is not in the baseline"}
```

- `policy` is the `metadata.name` of the policy the diagnostic is about: the file named on
  the command line, or its baseline. When the name cannot be read it is the empty string.
- `pointer` is an RFC 6901 JSON Pointer into that policy's file. A diagnostic about the
  file as a whole uses the empty pointer.
- `severity`, `code`, `policy` and `pointer` are part of the contract. `message` is for people and
  is not compared by the conformance suite.
- All diagnostics are reported, not only the first. If the file fails the schema
  (`DF-P001`), semantic rules are not evaluated.
- On success with no warnings, `policy validate` prints nothing.

## Diagnostic codes

| Code | Meaning |
| --- | --- |
| `DF-P001` | Does not match `policy.schema.json`. The pointer is the failing instance location |
| `DF-P002` | Not valid YAML, or uses anchors, aliases, tags or duplicate keys |
| `DF-P010` | Baseline named in `extends` not found |
| `DF-P011` | Overlay sets a baseline-only section |
| `DF-P012` | The baseline itself has `extends` |
| `DF-P013` | Baseline file name and `metadata.name` differ |
| `DF-P014` | Overlay and baseline environments differ |
| `DF-P020` | Overlay `viaProxy` host is not in the baseline |
| `DF-P021` | Overlay adds or changes a direct egress entry and the baseline does not allow it |
| `DF-P022` | Host listed twice |
| `DF-P023` | `expires` is not a real date |
| `DF-P030` | Overlay rule grants more than the baseline |
| `DF-P031` | Read-write rule inside a read-only share |
| `DF-P032` | Path listed twice in one scope |
| `DF-P033` | Overlay share is not in the baseline, or has a wider mode |
| `DF-P034` | Share name listed twice |
| `DF-P035` | Effective share has no `hostPath` |
| `DF-P036` | Baseline and overlay give one path different kinds |
| `DF-P037` | Grant below a denied folder |
| `DF-P038` | Rule on a reserved path |
| `DF-P040` | Subscription provider forbidden by the baseline |
| `DF-P041` | Subscription provider outside a development environment |
| `DF-P042` | Overlay drops a denied tool |
| `DF-P043` | Overlay changes provider, model or minimum version |
| `DF-P044` | Bedrock provider without a model |
| `DF-P045` | Overlay turns on herdr or the Simulator grants |
| `DF-P046` | Bedrock provider without exactly one `bedrock-runtime` host |
| `DF-P050` | Anthropic or Claude host listed while the provider is Bedrock |
| `DF-S001` | Signature file missing |
| `DF-S002` | Signature invalid |
| `DF-S003` | `--no-verify-signature` used on a production policy |
| `DF-W001` | Direct egress entry expired and was dropped (warning) |
