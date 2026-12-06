#!/usr/bin/env python3
"""Runs every conformance case against one devfence binary.

Usage: DEVFENCE_BIN=path/to/devfence python3 conformance/runner/run_cases.py
Needs pyyaml. Exit code 1 when any case fails.
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
BIN = os.path.abspath(os.environ["DEVFENCE_BIN"])
TARGETS = {"nono-agent": "nono-agent.json", "nono-test": "nono-test.json", "claude": "claude.json",
           "gw": "gw.json", "vm": "vm.json", "pf": "pf.conf"}
failures = []
ran = 0


def run(args, tmp, cwd=None, extra_env=None):
    # HOME is the case's own folder, and a case's fake tart or nono comes first on PATH
    env = dict(os.environ, HOME=os.path.join(tmp, "home"), PATH=os.path.join(tmp, "bin") + os.pathsep + os.environ["PATH"])
    for name in ("CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "HERDR_ENV", "HERDR_AGENT", "CLAUDE_CONFIG_DIR"):
        env.pop(name, None)
    for name, value in (extra_env or {}).items():
        if value is None:
            env.pop(name, None)
        else:
            env[name] = value.replace("$TMP", tmp)
    return subprocess.run([BIN, *args], cwd=os.path.join(tmp, cwd or ""), capture_output=True, timeout=30, env=env)


FAKE_NONO = """#!/bin/sh
# Fake nono: records its arguments, working folder and the variables devfence run touches.
d=$(dirname "$0")
for a in "$@"; do printf '%s\\n' "$a" >> "$d/calls"; done
printf -- '--end--\\n' >> "$d/calls"
{
  printf 'cwd=%s\\n' "$(pwd -P)"
  for n in CLAUDE_CONFIG_DIR HERDR_AGENT CLAUDE_CODE_OAUTH_TOKEN ANTHROPIC_API_KEY KEPT; do
    eval "v=\\${$n-<unset>}"; printf '%s=%s\\n' "$n" "$v"
  done
} > "$d/seen"
exit "$(cat "$d/run.exit")"
"""


def fake_nono(tmp, spec):
    folder = pathlib.Path(tmp, "bin")
    folder.mkdir()
    (folder / "run.exit").write_text(str(spec.get("exit", 0)))
    (folder / "nono").write_text(FAKE_NONO)
    (folder / "nono").chmod(0o755)


FAKE_TART = """#!/bin/sh
# Fake tart: `list --format json` prints list.out; anything else is recorded in calls.
d=$(dirname "$0")
if [ "$1" = list ]; then
  [ "$*" = "list --format json" ] || exit 9
  cat "$d/list.out"
  exit "$(cat "$d/list.exit")"
fi
for a in "$@"; do printf '%s\\n' "$a" >> "$d/calls"; done
printf -- '--end--\\n' >> "$d/calls"
exit "$(cat "$d/run.exit")"
"""


def fake_tart(tmp, spec):
    folder = pathlib.Path(tmp, "bin")
    folder.mkdir()
    listing = spec.get("list", [])
    (folder / "list.out").write_text(listing if isinstance(listing, str) else json.dumps(listing, indent=2) + "\n")
    (folder / "list.exit").write_text(str(spec.get("listExit", 0)))
    (folder / "run.exit").write_text(str(spec.get("exit", 0)))
    (folder / "tart").write_text(FAKE_TART)
    (folder / "tart").chmod(0o755)


def tart_calls(tmp):
    path = pathlib.Path(tmp, "bin", "calls")
    calls, current = [], []
    for line in path.read_text().splitlines() if path.exists() else []:
        if line == "--end--":
            calls.append(current)
            current = []
        else:
            current.append(line)
    return calls


def diagnostics(stderr):
    out = []
    for line in stderr.decode().splitlines():
        d = json.loads(line)
        if list(d) != ["severity", "code", "policy", "pointer", "message"]:
            raise ValueError(f"wrong keys or key order: {line}")
        out.append({k: d[k] for k in ("severity", "code", "policy", "pointer")})
    return out


def check(where, result, expect, stdout=None):
    global ran
    ran += 1
    problems = []
    if result.returncode != expect["exit"]:
        problems.append(f"exit {result.returncode}, expected {expect['exit']}")
    if "diagnostics" in expect:
        try:
            got = diagnostics(result.stderr)
            if got != expect["diagnostics"]:
                problems.append(f"diagnostics {got}, expected {expect['diagnostics']}")
        except ValueError as error:
            problems.append(f"stderr is not diagnostic JSON lines: {error}: {result.stderr.decode()[:300]}")
    elif expect["exit"] != 0 and not result.stderr and "calls" not in expect:   # tart's own exit code has no message
        problems.append("an error exit needs a message on stderr")
    if stdout is not None and result.stdout != stdout:
        problems.append("stdout differs from the expected file")
    elif stdout is None and result.stdout:
        problems.append("unexpected stdout")
    if problems:
        failures.append(f"{where}: " + "; ".join(problems))


examples = {p.name: p.read_text() for p in (ROOT / "spec/examples").glob("*.yaml")}

for path in sorted((ROOT / "conformance/cli").glob("*.yaml")):
    case = yaml.safe_load(path.read_text())
    with tempfile.TemporaryDirectory() as tmp:
        for name, content in case["files"].items():
            target = pathlib.Path(tmp, name)
            target.parent.mkdir(parents=True, exist_ok=True)
            if isinstance(content, dict) and set(content) == {"$raw"}:
                target.write_text(content["$raw"])
            elif isinstance(content, dict) and set(content) == {"$example"}:
                target.write_text(examples[content["$example"]])
            else:
                target.write_text(json.dumps(content, indent=2) + "\n")   # JSON is YAML
        tmp = os.path.realpath(tmp)
        for name in case.get("dirs", []):
            pathlib.Path(tmp, name).mkdir(parents=True, exist_ok=True)
        if "tart" in case:
            fake_tart(tmp, case["tart"])
        if "nono" in case:
            fake_nono(tmp, case["nono"])
        for name, mode in case.get("modes", {}).items():
            pathlib.Path(tmp, name).chmod(int(mode, 8))
        args = [a.replace("$TMP", tmp) for a in case["args"]]
        if args[:1] == ["policy"] and "--format" not in args:
            args = args[:2] + ["--format", "json"] + args[2:]
        stdout = case["expect"].get("stdout")
        check(f"cli/{case['id']}", run(args, tmp, case.get("cwd"), case.get("env")), case["expect"], stdout.replace("$TMP", tmp).encode() if stdout is not None else None)
        if "seen" in case["expect"]:
            seen_file = pathlib.Path(tmp, "bin", "seen")
            seen = dict(line.split("=", 1) for line in seen_file.read_text().splitlines()) if seen_file.exists() else {}
            wanted = {k: v.replace("$TMP", tmp) for k, v in case["expect"]["seen"].items()}
            if seen != wanted:
                failures.append(f"cli/{case['id']}: nono saw {seen}, expected {wanted}")
        if "tart" in case or "nono" in case:
            wanted = [[a.replace("$TMP", tmp) for a in call] for call in case["expect"].get("calls", [])]
            if tart_calls(tmp) != wanted:
                failures.append(f"cli/{case['id']}: tart was run as {tart_calls(tmp)}, expected {wanted}")

for folder in sorted(p for p in (ROOT / "conformance/render").iterdir() if p.is_dir()):
    case = yaml.safe_load((folder / "case.yaml").read_text())
    with tempfile.TemporaryDirectory() as tmp:
        shutil.copytree(folder / "policies", pathlib.Path(tmp, "policies"))
        for target, name in TARGETS.items():
            args = ["policy", "render", "--target", target, "--format", "json", *case["args"]]
            if target == "pf":
                args += case["pfArgs"]
            expected = (folder / "expected" / name).read_bytes() if case["expect"]["exit"] == 0 else None
            check(f"render/{case['id']}/{target}", run(args + [case["policy"]], tmp), case["expect"], expected)

if failures:
    print("\n".join(failures), file=sys.stderr)
    print(f"conformance: {len(failures)} of {ran} checks FAILED for {BIN}", file=sys.stderr)
    sys.exit(1)
print(f"conformance: ok, {ran} checks passed for {BIN}")
