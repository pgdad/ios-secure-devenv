# Audit export

`devfence audit export` merges the audit records of the host gateway, of nono and of the
guest's watch daemon into one stream of JSON lines for a SIEM. Both implementations must behave identically for
everything in this file.

Claude Code's own telemetry is not part of the export: it leaves the guest over OTLP to
`audit.otlpEndpoint` (`render.md`, target `claude`). Session transcripts are never
exported; they hold source code.

## Command

```text
devfence audit export [--gateway-log <file>]... [--nono-dir <dir>]... [--watch-log <file>]...
                      [--since <time>] [--until <time>]
```

- `--gateway-log` is a file of gateway log lines (`gw.md`). It may be given several times.
- `--nono-dir` is a folder of nono session files, each the output of
  `nono audit show <id> --json`. It may be given several times.
- `--watch-log` is a file of the lines the watch daemon writes when it ends an agent
  process outside the sandbox (`watch.md`). It may be given several times.
- At least one input is needed. `--since` and `--until` may each be given once.
- Anything else is a usage error, exit 2.

## Times

A time has the form `YYYY-MM-DDTHH:MM:SS`, then optionally `.` and 1 to 9 digits, then `Z`
or an offset `+HH:MM` or `-HH:MM`. `T` and `Z` are upper case. It must be a real calendar
date from 1970 on, with hour 00 to 23, minute and second 00 to 59, and an offset of at
most 23:59. A time before 1970-01-01T00:00:00Z is not valid.

The **normalised time** is the same instant in UTC, cut to milliseconds:
`YYYY-MM-DDTHH:MM:SS.mmmZ`.

## Records

- **Gateway and watch.** A log file is split at LF. Empty lines are skipped. Every other line must
  be a JSON object with a member `time` whose value is a time. One record per line.
- **nono.** Every file directly in the folder whose name ends in `.json`, in byte order
  of the names, must hold one JSON object with a member `started` whose value is a time.
  One record per file. Other files and subfolders are ignored.

JSON is as in RFC 8259, nested at most 64 arrays and objects deep. The member is found by
its name written without escapes, and its value must be a string without escapes. When
the name occurs more than once at the top level, the first one counts.

## Output

One line per record on stdout, exactly:

```text
{"source":"gateway","time":"<normalised time>","record":<the record>}
{"source":"nono","time":"<normalised time>","record":<the record>}
{"source":"watch","time":"<normalised time>","record":<the record>}
```

`<the record>` is the input JSON with the white space between tokens removed and every
other byte unchanged, so numbers and strings keep their spelling.

- Only records with `--since` ≤ time < `--until` are written, comparing normalised times.
- Lines are ordered by normalised time; then gateway records, then nono records, then
  watch records; then
  in input order (the order of the flags, then of the lines or file names).

## Command lines

Records carry full command lines, and the export never shortens or removes them:

- A nono session record has `command`, the program and every argument that was started
  in the sandbox.
- A watch record has `commandLine`, the full command line of the process that was ended
  (`watch.md`, "The daemon's log").

A prompt given as an argument, as in `claude -p "<prompt>"`, is therefore part of the
export; text typed into an interactive session is not. Whoever can read the export or the
SIEM index it goes to can read those arguments, so access to both is limited like access
to the source code.

## Errors

Nothing is written to stdout unless every input is good.

| Exit code | When |
| --- | --- |
| 5 | A file or folder cannot be read |
| 10 | A record is malformed: not a JSON object, nested too deep, or without a valid time. The message names the file, and the line for a gateway or watch log |

## Collecting the inputs

`tools/audit-collect.sh` gathers them for the development setup: the gateway log that
`just up` writes on the host, and the nono sessions and the watch log
(`/var/log/devfence-watch.jsonl`) fetched from the guest over SSH.
