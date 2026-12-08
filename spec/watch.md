# Watch

`devfence watch` looks once at the process list of the guest and reports agent processes
that were not started under the sandbox. A root daemon in the guest runs it every few
seconds and ends what it reports (`guest/common/devfence-watch`); what it ends is logged
and reaches the SIEM through `audit export --watch-log` (`audit.md`). It is the second check
behind `devfence guard` (`run.md`): the guard makes Claude Code refuse to work outside the
sandbox, the watch catches a Claude Code whose hooks did not run. Both implementations
must behave identically for everything in this file.

macOS has no public way to ask whether another process is sandboxed, so the check goes by
ancestry: a process counts as sandboxed when one of its ancestors is the sandbox program.

## Command

```text
devfence watch --uid <number> [--ps <program>] [--agent <name>]... [--sandbox <path>]...
```

- `--uid` is required: only processes of this user are judged. Digits only, at most 10.
- `--ps` is the program that lists processes, default `/bin/ps`.
- `--agent` is a program name without `/`. Given one or more times, it replaces the
  default list, which is `claude`.
- `--sandbox` is the absolute path of a sandbox program. Given one or more times, it
  replaces the default list, which is `/opt/homebrew/bin/nono`.
- Anything else on the command line, an empty value, or `--uid` or `--ps` twice is a
  usage error (exit 2).

## The process list

`devfence` runs `<ps> -axo pid=,ppid=,uid=,comm=` and reads its output. Each line is:
optional spaces, the process id, spaces, the parent's id, spaces, the user id, one or more
spaces, and the command, which is the rest of the line and may hold spaces. The numbers
are digits only, at most 10 each; the user id alone may have a `-` in front (macOS shows
the user nobody as `-2`). Empty lines are skipped.

The exit code is 12, with a message on stderr and nothing on stdout, when the program
cannot be run or ends with another exit code than 0, when its output is not UTF-8, when a
line has another shape, or when a process id appears twice.

## The check

- An **agent process** has the user id of `--uid`, and the part of its command after the
  last `/` (the whole command when it has none) equals an agent name.
- It is **sandboxed** when the command of one of its ancestors equals a sandbox path. The
  ancestors are its parent, the parent's parent and so on, each looked up by process id
  in the list; the walk ends at an id that is not in the list, or after as many steps as
  the list has lines.

## Output

Canonical JSON on stdout, with every agent process that is not sandboxed, sorted by
process id:

```json
{
  "unsandboxed": [
    {
      "comm": "claude",
      "pid": 4242,
      "ppid": 1
    }
  ]
}
```

The exit code is 0 when the list is empty, and 11 with a message on stderr when it is not.

## The daemon's log

`guest/common/devfence-watch` appends one JSON line to `/var/log/devfence-watch.jsonl`
for every process it tries to end:

```json
{"time":"2026-12-06T12:00:00Z","event":"killed","pid":746,"comm":"/usr/local/bin/claude","commandLine":"/usr/local/bin/claude -p \"list the files\""}
```

- `event` is `killed`, or `kill-failed` when the process could not be ended.
- `comm` is the program as `devfence watch` reported it.
- `commandLine` is the full command line with its arguments, as `ps -ww -o args=` shows
  it just before the process is ended; it is empty when it could not be read. It is kept
  whole on purpose (`audit.md`, "Command lines").

When `devfence watch` itself fails, the line is `{"time":…,"event":"error","code":<exit code>}`.

## Limits

The check trusts names: a copy of the agent under another name is not seen, and a process
whose ancestor merely has the sandbox's path as its command would pass. It guards against
starting the agent the wrong way by mistake, not against a user who works around it; the
network limits and the managed settings hold either way. A sandboxed process whose
sandbox parent has ended is reported.
