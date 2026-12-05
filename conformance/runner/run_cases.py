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


def run(args, cwd):
    return subprocess.run([BIN, *args], cwd=cwd, capture_output=True, timeout=30)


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
    elif expect["exit"] != 0 and not result.stderr:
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
        args = case["args"]
        if args[:1] == ["policy"] and "--format" not in args:
            args = args[:2] + ["--format", "json"] + args[2:]
        stdout = case["expect"].get("stdout")
        check(f"cli/{case['id']}", run(args, tmp), case["expect"], stdout.encode() if stdout is not None else None)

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
