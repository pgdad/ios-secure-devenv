# Run

`devfence run` is the launcher inside the guest: it starts a command under nono with one
of the two rendered profiles. It replaces hand-written launcher scripts. Both
implementations must behave identically for everything in this file.

The launcher is not a boundary against the person at the keyboard, who could call nono
directly; the VM is. Its job is that an agent always starts with the right profile, from
a folder that is safe to make writable, and without credentials of another provider.

## Command

```text
devfence run [--profile agent|test] [--profile-dir <dir>] [--nono <program>] [--dry-run]
             [--policy <file> (--trusted-keys <file> | --no-verify-signature)
              [--min-serials <file>] [--policy-dir <dir>] [--now <YYYY-MM-DD>]
              [--managed-settings <file>]]
             -- <command> [<argument>...]
```

- `--profile` picks the nono profile, default `agent`. `agent` is for Claude Code;
  `test` is the wider profile for builds and Simulator tests (`render.md`).
- `--profile-dir` is where the rendered profiles are, default `/Library/DevFence/profiles`.
  The files are `nono-agent.json` and `nono-test.json`, the output of `policy render`.
- `--nono` is the nono program, default `/opt/homebrew/bin/nono`. A value without a slash
  is looked up on `PATH`.
- `--policy` is the installed policy that the profiles were rendered from. With it the
  launcher starts nothing unless that policy still passes and the profile and the
  managed settings are its renderings (see Policy check and checks 4 and 5). The final product's launchers give it; without it the
  launcher trusts the profile file as it is.
- `--trusted-keys`, `--no-verify-signature`, `--min-serials`, `--policy-dir` and `--now`
  mean what they mean for `policy validate` (`cli.md`). They are usage errors without
  `--policy`; with it, exactly one of `--trusted-keys` and `--no-verify-signature` is
  needed.
- `--managed-settings` is the Claude Code managed settings file, default
  `/Library/Application Support/ClaudeCode/managed-settings.json`. It needs a value that
  is not empty, and is a usage error without `--policy`.
- Everything after `--` is the command; it is needed. Anything else before `--`, a flag
  given twice, or a missing value is a usage error, exit 2.

## Policy check

With `--policy`, before the checks below, the policy is evaluated as by `policy
validate` with the same flags: its signature, its serial against the serial record
(`policy.md`, Rollback) and its content, and the same for its baseline. Diagnostics go to
stderr as text, and the exit codes are the same (3, 4, 5). Nothing is started with a
policy that is invalid, unsigned or older than the record.

## Checks

Exit code 8 means a check failed; a message on stderr says which. In this order:

1. **Home.** The `HOME` environment variable must be set and not empty.
2. **Working folder.** `--allow-cwd` makes the working folder writable for the command,
   so it must be a project folder. With symbolic links resolved on both sides, the
   working folder must be `$HOME/work` or below it, or a VM share (a folder directly
   inside `/Volumes/My Shared Files`) or below one. `/Volumes/My Shared Files` itself
   is not allowed.
3. **Profile.** The profile file must exist, be a regular file, and not be writable by
   group or others.
4. **Profile is the policy's.** Only with `--policy`: `HOME` must be a value that
   `--guest-home` would accept (`cli.md`), and the profile file must equal, byte for
   byte, what `policy render --target nono-agent` (or `nono-test`) prints for the policy
   with `--guest-home $HOME`.
5. **Managed settings are the policy's.** Only with `--policy`, and only when the policy
   has `agents.claude`: the managed settings file must exist, be a regular file, not be
   writable by group or others, and equal, byte for byte, what `policy render --target
   claude` prints for the policy. This holds for both profiles. The settings carry the
   provider lock and the guard hook, so an agent is not started with other ones.

## Start

`devfence` replaces itself with

```text
agent:  <nono> run --profile <dir>/nono-agent.json --allow-cwd --audit-integrity -- <command>...
test:   <nono> run -s --profile <dir>/nono-test.json --allow-cwd -- <command>...
```

Its exit code is then nono's. If nono cannot be run, the exit code is 8. The environment
is passed on with these changes:

- `CLAUDE_CONFIG_DIR` is set to `$HOME/.claude`.
- `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_API_KEY` are removed. The final product talks
  to Bedrock only; these belong to other ways of signing in.
- With profile `agent`, when `HERDR_ENV` is `1`, `HERDR_AGENT` is set to `claude`, so
  herdr knows what runs in the pane. herdr's own Claude hook is not used: it needs
  herdr's control socket, which an agent must never reach.

No proxy variables are set; nono supplies them from the profile.

With `--dry-run` the checks are done and the start is printed as canonical JSON, exit 0:

```json
{
  "command": ["/opt/homebrew/bin/nono", "run", "..."],
  "environment": { "CLAUDE_CONFIG_DIR": "/Users/dev/.claude" }
}
```

`environment` holds the variables that are set, not the ones removed.

## Guard

```text
devfence guard
```

`devfence guard` tells whether the calling process is inside the nono sandbox. Claude
Code runs it as a managed hook before every prompt and every tool call (`render.md`,
target `claude`), so that a `claude` started without the launcher refuses to work.

macOS has no public way to ask whether a process is sandboxed, so the guard probes a
path that both profiles deny: `$HOME/Library/Keychains`. macOS creates it at the first
sign-in on the screen; the guest install creates it too, for guests only reached over SSH.

- The path exists and cannot be read (as in `doctor.md`, "Denied paths"): exit 0, no output.
- Anything else, namely the path can be read, it does not exist, `HOME` is not set or
  empty, or any argument is given: a message on stderr, exit 2.

The exit code is 2 in every failing case because that is the code with which a Claude
Code hook blocks. The guard must never fail open.

This detects; it does not prevent. A person who can change the managed settings, or who
runs another program, is not stopped by it. The VM boundary is what holds then.
