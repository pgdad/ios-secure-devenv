# VM control

`devfence vm` starts, inspects and stops the Tart VM on the host. Its job is that the VM
only ever starts with the isolation and the shares of a verified policy. Both
implementations must behave identically for everything in this file.

Not yet specified: creating or resetting the VM from a pinned image (Phase 4), and loading
the pf anchor, which needs root (`gateway/pf-anchor.sh` does it for now).

## Commands

```text
devfence vm up     [--name <vm>] [--tart <program>] [--headless] [--dry-run]
                   [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                   (--trusted-keys <file> | --no-verify-signature) <file>
devfence vm status [--name <vm>] [--tart <program>]
devfence vm down   [--name <vm>] [--tart <program>]
```

- `--name` is the VM's name in Tart, default `ios-dev`. It matches
  `[A-Za-z0-9][A-Za-z0-9._-]{0,62}`.
- `--tart` is the Tart program, default `tart`. A value without a slash is looked up on
  `PATH`.
- Usage errors exit with 2.

Exit code 7 means the VM step could not be done; a message on stderr says why.

## The VM list

All three commands first run `<tart> list --format json` and read its output: a JSON list
of objects. The VM is the object whose `Name` is the name and whose `Source` is `local`;
its `State` is a string. If the program cannot be run, exits with another code than 0, or
prints something else, the exit code is 7.

Tart writes `/` in names as the JSON escape `\/` (registry images in its cache have such
names); the list must be read with that escape understood.

## `vm up`

1. The policy is evaluated exactly as by `policy render --target vm`, with the same
   diagnostics and exit codes.
2. The VM list is read. No such VM: exit 7. `State` is `running`: exit 7.
3. Each share's `hostPath` is expanded: a leading `~` followed by `/`, or `~` alone, is
   replaced by the value of the `HOME` environment variable. The result must be an
   existing folder, else exit 7. Nothing is created.
4. `devfence` replaces itself with

   ```text
   <tart> run <name> [--no-graphics] <tartArgs>
   ```

   where `<tartArgs>` are those of the `vm` render target (`render.md`) with the expanded
   paths, and `--no-graphics` is there with `--headless`. The command runs in the
   foreground until the VM stops, and its exit code is Tart's.

With `--dry-run`, step 4 prints the command as canonical JSON, `{"command": [...]}` with
the program as given, and exits with 0.

## `vm status`

Prints canonical JSON and exits with 0:

```json
{
  "name": "ios-dev",
  "state": "running"
}
```

`state` is the VM's `State`, or `missing` when there is no such VM.

## `vm down`

No such VM: exit 7. `State` is not `running`: nothing is done, exit 0. Otherwise `devfence`
replaces itself with `<tart> stop <name>`.
