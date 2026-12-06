# Doctor

`devfence doctor` is the self-test inside the guest. It compares what is installed with
the policy and probes the network boundary. Both implementations must behave identically
for everything in this file except the wording of `detail`.

## Command

```text
devfence doctor [--gateway <host>:<port>] [--profile-dir <dir>] [--managed-settings <file>]
                [--direct-probe <ipv4>:<port>] [--dns-probe <ipv4>:<port>]
                [--timeout <seconds>] [--sandboxed]
                [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                [--min-serials <file>]
                (--trusted-keys <file> | --no-verify-signature) <file>
```

| Flag | Default |
| --- | --- |
| `--gateway` | `gateway.devfence:3128` |
| `--profile-dir` | `/Library/DevFence/profiles` |
| `--managed-settings` | `/Library/Application Support/ClaudeCode/managed-settings.json` |
| `--direct-probe` | `1.1.1.1:443` |
| `--dns-probe` | `1.1.1.1:53` |
| `--timeout` | `3`; a whole number from 1 to 60, used for every network step |

A flag given twice, a missing value, an unknown flag, a value that is not of the stated
form, or not exactly one policy file is a usage error, exit 2. The gateway host is a DNS
name or an IPv4 address (letters, digits, `.` and `-`).

## Before the checks

1. The policy is evaluated as by `policy validate`, with the same diagnostics on stderr
   and the same exit codes (3, 4, 5). No check runs with an invalid or unsigned policy.
2. `HOME` must be set to a value that `--guest-home` would accept (`cli.md`). If not, a
   message is printed and the exit code is 9.

## Result

A canonical JSON object on stdout (`render.md`):

```json
{
  "checks": [
    { "detail": "", "id": "profiles", "status": "pass" }
  ],
  "ok": true
}
```

`checks` always has the eight checks below, in this order, and they run in this order. `status` is `pass`, `fail` or
`skip`. `detail` is text for people; its wording is not part of the contract. `ok` is
true when no check has status `fail`. The exit code is 0 when `ok` is true, else 9.

With `--sandboxed` only `denied-paths` runs and the other seven are `skip`. Without it,
`denied-paths` is `skip` and the other seven run.

## Checks

"Matches" means: the file exists, is a regular file, is not writable by group or others,
and its bytes equal the named output of `policy render` for this policy, with `HOME` as
`--guest-home`.

| id | Passes when | `skip` when |
| --- | --- | --- |
| `profiles` | `<profile-dir>/nono-agent.json` matches target `nono-agent` and `<profile-dir>/nono-test.json` matches target `nono-test` | never |
| `managed-settings` | the managed settings file matches target `claude` | the policy has no `agents.claude` |
| `no-subscription` | neither `$HOME/.claude/.credentials.json` nor `$HOME/.config/devfence/claude-token` exists, and neither `CLAUDE_CODE_OAUTH_TOKEN` nor `ANTHROPIC_API_KEY` is set to a non-empty value | the provider is not `bedrock` |
| `gateway-allows` | the gateway answers every allowed target with a 2xx status | the policy allows no host |
| `gateway-refuses` | the gateway answers every forbidden target with a status that is not 2xx | never |
| `direct-blocked` | a TCP connection to `--direct-probe` cannot be opened within the timeout | never |
| `dns-blocked` | a DNS query sent over UDP to `--dns-probe` gets no reply within the timeout | never |
| `denied-paths` | no denied path can be read, and at least one exists | no denied path exists |

**Gateway address.** The gateway host is looked up once, before the first check, and not
at all with `--sandboxed`. Only IPv4 addresses are used. The lookup is not bounded by
`--timeout`: in the guest a name lookup can take several seconds, because DNS is blocked
and only the hosts file answers. When the lookup fails or gives no IPv4 address, the
gateway cannot be reached.

**Gateway probes.** For each target, in the order given below, `devfence` opens a new TCP
connection to the gateway, sends

```text
CONNECT <host>:<port> HTTP/1.1
Host: <host>:<port>

```

with CR LF line ends, reads the status line and closes the connection. No bytes are sent
through an opened tunnel. An answer that does not start with `HTTP/1.0 ` or `HTTP/1.1 `
and three digits, no answer within the timeout, or a gateway that cannot be reached,
fails the check; it is neither an allowance nor a refusal. Every target is probed even
after one has failed.

- Allowed targets: each host of the effective `egress.viaProxy` on port 443, and each
  effective, unexpired `egress.direct` host on its lowest port, sorted by host.
- Forbidden targets: `devfence-doctor.invalid:443`, and with provider `bedrock` also
  `api.anthropic.com:443`, `claude.ai:443` and `platform.claude.com:443`, in this order.

`gateway-allows` therefore needs the allowed hosts to be reachable from the host Mac.

**DNS probe.** One query for the A record of `example.com`. An error from sending or
receiving counts as no reply.

**Denied paths.** The paths are the effective rules of scope `agent` with access `none`
plus the built-in denials of `render.md`, with a leading `~` replaced by `HOME`. A path
can be read when a folder can be listed or the first byte of a file can be read. A path
that is not found does not exist; any other error means it cannot be read. This check is
meant to run inside the agent sandbox:

```sh
devfence run -- devfence doctor --sandboxed --trusted-keys <keys> <policy>
```

The policy, its signature and the trusted keys must be readable there.
