#!/usr/bin/env python3
"""Checks the spec and the conformance cases against each other.

Runs before any implementation exists, so it cannot check semantic results. It checks:
  - policy.schema.json is a valid JSON Schema 2020-12 and uses no lookaround in patterns
  - every file in spec/examples matches the schema
  - every conformance/cli case is well formed, uses known diagnostic codes and features
  - a case that expects DF-P001 has a policy that fails the schema at the expected pointer
  - every other case uses only policies that match the schema, so its diagnostics are
    semantic and not schema errors

Usage: uv run --with jsonschema --with pyyaml conformance/runner/check_spec.py
"""
import json
import pathlib
import re
import sys

import yaml
from jsonschema import Draft202012Validator

ROOT = pathlib.Path(__file__).resolve().parents[2]
problems = []


def bad(where, message):
    problems.append(f"{where}: {message}")


def pointer(error):
    return "".join("/" + str(part).replace("~", "~0").replace("/", "~1") for part in error.absolute_path)


schema = json.loads((ROOT / "spec/policy.schema.json").read_text())
Draft202012Validator.check_schema(schema)
validator = Draft202012Validator(schema)


def walk(node, where="#"):
    if isinstance(node, dict):
        pattern = node.get("pattern")
        if isinstance(pattern, str) and re.search(r"\(\?[=!<]|\\[1-9]", pattern):
            bad(where, "pattern uses lookaround or a backreference")
        for key, value in node.items():
            walk(value, f"{where}/{key}")
    elif isinstance(node, list):
        for index, value in enumerate(node):
            walk(value, f"{where}/{index}")


walk(schema)

examples = {}
for path in sorted((ROOT / "spec/examples").glob("*.yaml")):
    examples[path.name] = yaml.safe_load(path.read_text())
    for error in validator.iter_errors(examples[path.name]):
        bad(f"spec/examples/{path.name}", f"{pointer(error)}: {error.message}")

cli_md = (ROOT / "spec/cli.md").read_text()
known_codes = set(re.findall(r"^\| `(DF-[PSW][0-9]{3})` \|", cli_md, re.M))
features = {f["id"]: f for f in yaml.safe_load((ROOT / "spec/features.yaml").read_text())["features"]}
for fid, feature in features.items():
    for lang in ("rust", "go"):
        if feature.get(lang) not in ("pending", "done"):
            bad("spec/features.yaml", f"{fid}: {lang} must be pending or done")
    if feature["rust"] != feature["go"]:
        bad("spec/features.yaml", f"{fid}: rust and go differ")
    for name in feature.get("spec", []):
        if not (ROOT / "spec" / name).exists():
            bad("spec/features.yaml", f"{fid}: spec file {name} missing")

seen = set()
count = 0
for path in sorted((ROOT / "conformance/cli").glob("*.yaml")):
    where = f"conformance/cli/{path.name}"
    case = yaml.safe_load(path.read_text())
    count += 1
    if set(case) - {"id", "feature", "note", "args", "files", "expect"}:
        bad(where, f"unknown keys {sorted(set(case) - {'id', 'feature', 'note', 'args', 'files', 'expect'})}")
    if case.get("id") != path.stem:
        bad(where, "id must equal the file name")
    if case.get("id") in seen:
        bad(where, "duplicate id")
    seen.add(case.get("id"))
    if case.get("feature") not in features:
        bad(where, f"unknown feature {case.get('feature')}")
    args = case.get("args") or []
    if not args or not all(isinstance(a, str) for a in args):
        bad(where, "args must be a list of strings")
        continue
    target = args[-1]
    files = {}
    for name, content in (case.get("files") or {}).items():
        if isinstance(content, dict) and set(content) == {"$example"}:
            if content["$example"] not in examples:
                bad(where, f"unknown example {content['$example']}")
                continue
            content = examples[content["$example"]]
        files[name] = content
    if target not in files:
        bad(where, f"last argument {target} is not in files")
        continue
    expect = case.get("expect") or {}
    diagnostics = expect.get("diagnostics")
    if not isinstance(expect.get("exit"), int) or not isinstance(diagnostics, list):
        bad(where, "expect needs exit and diagnostics")
        continue
    for d in diagnostics:
        if set(d) != {"severity", "code", "pointer"}:
            bad(where, "a diagnostic needs exactly severity, code, pointer")
        if d.get("code") not in known_codes:
            bad(where, f"code {d.get('code')} is not in spec/cli.md")
        if (d.get("severity") == "warning") != str(d.get("code", "")).startswith("DF-W"):
            bad(where, f"severity does not fit {d.get('code')}")
    if diagnostics != sorted(diagnostics, key=lambda d: (d["pointer"], d["code"])):
        bad(where, "diagnostics must be sorted by pointer, then code")
    has_error = any(d["severity"] == "error" for d in diagnostics)
    if has_error != (expect["exit"] in (3, 4)):
        bad(where, "exit code does not fit the diagnostics")

    schema_pointers = {d["pointer"] for d in diagnostics if d["code"] == "DF-P001"}
    for name, content in files.items():
        errors = {pointer(e) for e in validator.iter_errors(content)}
        if name == target and schema_pointers:
            if len(diagnostics) != len(schema_pointers):
                bad(where, "a schema case may expect only DF-P001")
            if errors != schema_pointers:
                bad(where, f"schema errors at {sorted(errors)}, case expects {sorted(schema_pointers)}")
        elif errors:
            bad(where, f"{name} fails the schema at {sorted(errors)}")

if problems:
    print("\n".join(problems), file=sys.stderr)
    sys.exit(1)
print(f"check-spec: ok ({len(examples)} examples, {count} cases, {len(known_codes)} codes)")
