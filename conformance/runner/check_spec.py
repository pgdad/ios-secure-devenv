#!/usr/bin/env python3
"""Checks the spec and the conformance cases against each other.

Runs before any implementation exists, so it cannot check semantic results. It checks:
  - policy.schema.json is a valid JSON Schema 2020-12 and uses no lookaround in patterns
  - every file in spec/examples matches the schema
  - every conformance/cli case is well formed, uses known diagnostic codes and features
  - a case that expects DF-P001 has a policy that fails the schema at the expected pointer
  - every other case uses only policies that match the schema, so its diagnostics are
    semantic and not schema errors
  - every conformance/render case has all targets, in canonical form, and its agent
    profile has no signal or socket grants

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
    if set(case) - {"id", "feature", "note", "args", "files", "expect", "tart", "dirs", "nono", "modes", "cwd", "env", "doctor", "ps", "install"}:
        bad(where, f"unknown keys {sorted(set(case) - {'id', 'feature', 'note', 'args', 'files', 'expect', 'tart', 'dirs', 'nono', 'modes', 'cwd', 'env', 'doctor', 'ps', 'install'})}")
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
    raw = set()
    for name, content in (case.get("files") or {}).items():
        if isinstance(content, dict) and set(content) == {"$raw"}:
            raw.add(name)
            continue
        if isinstance(content, dict) and set(content) == {"$example"}:
            if content["$example"] not in examples:
                bad(where, f"unknown example {content['$example']}")
                continue
            content = examples[content["$example"]]
        files[name] = content
    expect = case.get("expect") or {}
    if set(expect) - {"exit", "diagnostics", "stdout", "calls", "seen", "checks", "connects", "written"} or not isinstance(expect.get("exit"), int):
        bad(where, "expect needs exit, and may have diagnostics and stdout")
        continue
    if expect["exit"] in (2, 5, 6, 7, 8, 10, 11, 12) or args[0] == "version" or (args[0] in ("vm", "run", "doctor", "guard", "audit", "watch") and "diagnostics" not in expect):
        if "diagnostics" in expect:
            bad(where, "usage, I/O and version cases have no diagnostics")
        continue
    if target not in files and target not in raw:
        bad(where, f"last argument {target} is not in files")
        continue
    diagnostics = expect.get("diagnostics")
    if not isinstance(diagnostics, list):
        bad(where, "expect needs diagnostics")
        continue
    for d in diagnostics:
        if set(d) != {"severity", "code", "policy", "pointer"}:
            bad(where, "a diagnostic needs exactly severity, code, policy, pointer")
        if d.get("code") not in known_codes:
            bad(where, f"code {d.get('code')} is not in spec/cli.md")
        if (d.get("severity") == "warning") != str(d.get("code", "")).startswith("DF-W"):
            bad(where, f"severity does not fit {d.get('code')}")
    if diagnostics != sorted(diagnostics, key=lambda d: (d["policy"], d["pointer"], d["code"])):
        bad(where, "diagnostics must be sorted by policy, pointer, then code")
    has_error = any(d["severity"] == "error" for d in diagnostics)
    if has_error != (expect["exit"] in (3, 4)):
        bad(where, "exit code does not fit the diagnostics")

    expected_schema = {(d["policy"], d["pointer"]) for d in diagnostics if d["code"] == "DF-P001"}
    found_schema = set()
    for name, content in files.items():
        policy_name = ""
        if isinstance(content, dict) and isinstance(content.get("metadata"), dict) and isinstance(content["metadata"].get("name"), str):
            policy_name = content["metadata"]["name"]
        found_schema |= {(policy_name, pointer(e)) for e in validator.iter_errors(content)}
    if expected_schema and len(diagnostics) != len(expected_schema):
        bad(where, "a schema case may expect only DF-P001")
    if not raw and found_schema != expected_schema:
        bad(where, f"schema errors at {sorted(found_schema)}, case expects {sorted(expected_schema)}")

gw_cases = 0
for path in sorted((ROOT / "conformance/gw").glob("*.yaml")):
    where = str(path.relative_to(ROOT))
    case = yaml.safe_load(path.read_text())
    gw_cases += 1
    if set(case) - {"id", "feature", "note", "policy", "args", "files", "upstream", "origins", "helper", "tls", "listening", "steps", "log"}:
        bad(where, "unknown keys")
    if case.get("id") != path.stem:
        bad(where, "id must equal the file name")
    if case.get("feature") not in features:
        bad(where, f"unknown feature {case.get('feature')}")
    if case.get("policy") not in (case.get("files") or {}):
        bad(where, "policy is not in files")
    for name, content in (case.get("files") or {}).items():
        if list(validator.iter_errors(content)):
            bad(where, f"{name} fails the schema")
    for step in case.get("steps") or []:
        if len(set(step) & {"request", "raw", "fill"}) != 1 or "status" not in (step.get("expect") or {}):
            bad(where, f"bad step {step}")
    for entry in case.get("log") or []:
        if entry.get("event") == "connect":
            if list(entry) != ["event", "id", "client", "method", "host", "port", "decision", "route", "reason"]:
                bad(where, f"bad log entry {entry}")
            reasons = {"allow": {"ok"}, "deny": {"client", "timeout", "bad-request", "method", "host", "port"},
                       "error": {"connect-failed", "upstream-auth", "upstream-unreachable", "upstream-tls", "upstream-refused"}}
            if entry["reason"] not in reasons.get(entry["decision"], set()):
                bad(where, f"decision and reason do not fit: {entry}")
        elif list(entry) != ["event", "id", "bytesUp", "bytesDown", "reason"] or entry["event"] != "close" or entry["reason"] not in ("end", "idle"):
            bad(where, f"bad log entry {entry}")

TARGETS = {"nono-agent.json", "nono-test.json", "claude.json", "gw.json", "vm.json", "pf.conf"}
render_count = 0
for folder in sorted(p for p in (ROOT / "conformance/render").iterdir() if p.is_dir()):
    where = f"conformance/render/{folder.name}"
    render_count += 1
    case = yaml.safe_load((folder / "case.yaml").read_text())
    if set(case) - {"id", "feature", "note", "policy", "args", "pfArgs", "expect"}:
        bad(where, "unknown keys in case.yaml")
    if case.get("id") != folder.name:
        bad(where, "id must equal the folder name")
    if case.get("feature") not in features:
        bad(where, f"unknown feature {case.get('feature')}")
    if not (folder / str(case.get("policy"))).is_file():
        bad(where, "policy file missing")
    for path in sorted((folder / "policies").glob("*.yaml")):
        doc = yaml.safe_load(path.read_text())
        for error in validator.iter_errors(doc):
            bad(where, f"{path.name} fails the schema at {pointer(error)}")
        if doc.get("metadata", {}).get("name") != path.stem:
            bad(where, f"{path.name}: metadata.name must equal the file name")
    for d in (case.get("expect") or {}).get("diagnostics", []):
        if set(d) != {"severity", "code", "policy", "pointer"} or d.get("code") not in known_codes:
            bad(where, f"bad diagnostic {d}")
    if (case.get("expect") or {}).get("exit") != 0:
        if (folder / "expected").exists():
            bad(where, "a case that fails must not have expected/")
        continue
    found = {p.name for p in (folder / "expected").iterdir()}
    if found != TARGETS:
        bad(where, f"expected/ must hold exactly {sorted(TARGETS)}")
    for name in sorted(found & TARGETS):
        data = (folder / "expected" / name).read_bytes()
        if b"\r" in data or not data.endswith(b"\n") or data.endswith(b"\n\n"):
            bad(where, f"{name}: needs LF endings and exactly one trailing newline")
        if name.endswith(".json"):
            canonical = json.dumps(json.loads(data), sort_keys=True, indent=2, ensure_ascii=False) + "\n"
            if canonical.encode() != data:
                bad(where, f"{name}: not in canonical form")
    agent = json.loads((folder / "expected/nono-agent.json").read_text())
    if "security" in agent or "unix_socket_subtree" in agent["filesystem"]:
        bad(where, "nono-agent.json must not have signal or socket grants")
    settings = json.loads((folder / "expected/claude.json").read_text())
    if settings["allowedProviders"] == ["bedrock"] and re.search(r"anthropic\.com|claude\.ai|claude\.com|forceLoginMethod", json.dumps([settings, agent])):
        bad(where, "a Bedrock render mentions a subscription host or login method")

if problems:
    print("\n".join(problems), file=sys.stderr)
    sys.exit(1)
print(f"check-spec: ok ({len(examples)} examples, {count} cli cases, {render_count} render cases, {gw_cases} gw cases, {len(known_codes)} codes)")
