# devfence command line contract

Both implementations must behave identically for everything in this file. Specified so
far: the policy commands here, the gateway in `gw.md`, VM control in `vm.md`, the guest launcher in `run.md` and the self-test in `doctor.md`.

## Commands

```text
devfence policy validate [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                         [--min-serials <file>]
                         (--trusted-keys <file> | --no-verify-signature) <file>
devfence policy accept   --min-serials <file>
                         [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                         (--trusted-keys <file> | --no-verify-signature) <file>
devfence policy render   --target nono-agent|nono-test|claude|gw|vm|pf
                         [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                         [--min-serials <file>]
                         (--trusted-keys <file> | --no-verify-signature)
                         [--guest-home <path>]
                         [--vm-net <cidr> --host-ip <ipv4> [--interface <name>]] <file>
devfence gw              see gw.md
devfence vm up|status|down|reset   see vm.md
devfence run             see run.md
devfence doctor          see doctor.md
devfence guard           see run.md
devfence watch           see watch.md
devfence audit export    see audit.md
devfence version
```

- `--policy-dir` is where baselines named in `extends` are looked up. Default: the folder
  of `<file>`.
- Exactly one of `--trusted-keys` and `--no-verify-signature` is needed; neither or both
  is a usage error. See Signature in `policy.md`.
- `--min-serials` names the serial record for the rollback check; `gw`, `vm up`,
  `vm reset` with a policy file and `doctor` take it too. `policy accept` needs it and
  raises the record. See Rollback in `policy.md`.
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
| 6 | The gateway could not start (`gw.md`) |
| 7 | A VM step could not be done (`vm.md`) |
| 8 | A check of `devfence run` failed (`run.md`) |
| 9 | `devfence doctor` found a problem (`doctor.md`) |
| 10 | An audit record is malformed (`audit.md`) |
| 11 | `watch` found an agent process outside the sandbox (`watch.md`) |
| 12 | `watch` could not read the process list (`watch.md`) |

## Diagnostics

Diagnostics go to stderr, one per line, sorted by policy, then pointer, then code. `text` format:

```text
error DF-P020 payments-ios-team#/egress/viaProxy/2/host: host is not in the baseline
warning DF-W001 company-baseline#/egress/direct/0: entry expired on 2026-06-30 and was dropped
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
- All diagnostics of a step are reported, not only the first; `policy.md` says which
  steps stop the evaluation. Identical diagnostics are reported once.
- Flags may come in any order before `<file>`. `devfence version` prints
  `devfence <version>` and exits 0.
- On success with no warnings, `policy validate` prints nothing.

## Diagnostic codes

The pointer column fixes where each diagnostic points; `i` is the index of the entry.

| Code | Meaning | Pointer |
| --- | --- | --- |
| `DF-P001` | Does not match `policy.schema.json` | The failing instance location; for a missing or unknown property, the object |
| `DF-P002` | Not valid YAML, or outside the allowed subset | empty |
| `DF-P010` | Baseline named in `extends` not found | `/metadata/extends/0` |
| `DF-P011` | Overlay sets a baseline-only section | `/constraints`, `/identityProxy`, `/audit` or `/vm` |
| `DF-P012` | The baseline itself has `extends` | `/metadata/extends/0` |
| `DF-P013` | Baseline file name and `metadata.name` differ | `/metadata/extends/0` |
| `DF-P014` | Overlay and baseline environments differ | `/metadata/environment` |
| `DF-P020` | Overlay `viaProxy` host is not in the baseline | `/egress/viaProxy/i/host` |
| `DF-P021` | Overlay adds or changes a direct egress entry and the baseline does not allow it | `/egress/direct/i` |
| `DF-P022` | Host listed twice | The later `host`; for a host in both lists, the one under `direct` |
| `DF-P023` | `expires` is not a real date | `/egress/direct/i/expires` |
| `DF-P030` | Overlay rule grants more than the baseline | `/filesystem/rules/i/access` |
| `DF-P031` | Read-write rule inside a read-only share | `/filesystem/rules/i/access` |
| `DF-P032` | Path listed twice in one scope | The later `/filesystem/rules/i/path` |
| `DF-P033` | Overlay share is not in the baseline, or has a wider mode | `/filesystem/shares/i` |
| `DF-P034` | Share name listed twice | The later `/filesystem/shares/i/name` |
| `DF-P035` | Effective share has no `hostPath` | `/filesystem/shares/i`; `/metadata/extends/0` when the overlay has no shares |
| `DF-P036` | Baseline and overlay give one path different kinds | `/filesystem/rules/i/kind` |
| `DF-P037` | Grant below a denied folder | `/filesystem/rules/i/access` |
| `DF-P038` | Rule on a reserved path | `/filesystem/rules/i/path` |
| `DF-P040` | Subscription provider forbidden by the baseline | `/agents/claude/provider` |
| `DF-P041` | Subscription provider outside a development environment | `/agents/claude/provider` |
| `DF-P042` | Overlay drops a denied tool | `/agents/claude/denyTools` |
| `DF-P043` | Overlay changes provider, model or minimum version | The changed property under `/agents/claude` |
| `DF-P044` | Bedrock provider without a model | `/agents/claude` |
| `DF-P045` | Overlay turns on herdr or the Simulator grants | `/agents/herdr/enabled` or `/testRunner/simulator` |
| `DF-P046` | Bedrock provider without exactly one `bedrock-runtime` host | `/agents/claude`; `/egress/viaProxy` in an overlay |
| `DF-P050` | Anthropic or Claude host listed while the provider is Bedrock | The `host` |
| `DF-S001` | Signature file missing | empty |
| `DF-S002` | Signature invalid | empty |
| `DF-S003` | `--no-verify-signature` used on a production policy | empty |
| `DF-S004` | Trusted keys file unreadable or invalid; `policy` is the empty string | empty |
| `DF-S005` | The policy's serial is lower than the newest accepted one | empty |
| `DF-S006` | Serial record unreadable or invalid; `policy` is the empty string | empty |
| `DF-W001` | Direct egress entry expired and was dropped (warning) | `/egress/direct/i` |
