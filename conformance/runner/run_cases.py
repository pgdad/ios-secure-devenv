#!/usr/bin/env python3
"""Runs every conformance case against one devfence binary.

Usage: DEVFENCE_BIN=path/to/devfence python3 conformance/runner/run_cases.py
Needs pyyaml. Exit code 1 when any case fails.
"""
import threading
import socket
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


class FakeGateway:
    """Answers CONNECT with 200 for the targets in allow and 403 for the rest, and records them."""

    def __init__(self, spec):
        self.spec, self.connects = spec, []
        self.tcp = socket.socket()
        self.tcp.bind(("127.0.0.1", 0))
        self.tcp.listen(16)
        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.udp.bind(("127.0.0.1", 0))
        # A port where nothing listens, TCP or UDP. The two have separate numbers, so a free
        # TCP port can be the UDP port of the DNS responder above: both are bound to be sure.
        while True:
            closed, closed_udp = socket.socket(), socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            closed.bind(("127.0.0.1", 0))
            port = closed.getsockname()[1]
            try:
                closed_udp.bind(("127.0.0.1", port))
                break
            except OSError:
                continue
            finally:
                closed.close()
                closed_udp.close()
        self.closed = "127.0.0.1:%d" % port
        self.open = "127.0.0.1:%d" % self.tcp.getsockname()[1]
        self.dns = "127.0.0.1:%d" % self.udp.getsockname()[1]
        threading.Thread(target=self.serve_tcp, daemon=True).start()
        threading.Thread(target=self.serve_udp, daemon=True).start()

    def serve_tcp(self):
        while True:
            try:
                conn, _ = self.tcp.accept()
            except OSError:
                return
            with conn:
                conn.settimeout(5)
                data = b""
                try:
                    while b"\r\n\r\n" not in data and len(data) < 4096:
                        chunk = conn.recv(4096)
                        if not chunk:
                            break
                        data += chunk
                    words = data.split(b"\r\n")[0].decode("latin-1").split(" ")
                    if len(words) != 3 or words[0] != "CONNECT" or words[2] != "HTTP/1.1":
                        continue   # a direct probe, or not a tunnel request
                    target = words[1]
                    self.connects.append(target)
                    if ("Host: " + target).encode() not in data.split(b"\r\n")[1:]:
                        conn.sendall(b"HTTP/1.1 400 Bad Request\r\n\r\n")
                    elif target in self.spec.get("mute", []):
                        pass
                    elif target in self.spec.get("garbage", []):
                        conn.sendall(b"SSH-2.0-not-a-proxy\r\n")
                    elif target in self.spec.get("allow", []):
                        conn.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    else:
                        conn.sendall(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
                except OSError:
                    pass

    def serve_udp(self):
        while True:
            try:
                data, peer = self.udp.recvfrom(512)
                self.udp.sendto(data[:2] + b"\x81\x80" + data[4:], peer)
            except OSError:
                return

    def close(self):
        self.tcp.close()
        self.udp.close()


INSTALL = {"agent": ("nono-agent", "profiles/nono-agent.json"), "test": ("nono-test", "profiles/nono-test.json"), "claude": ("claude", "managed/managed-settings.json")}


def install_rendered(tmp, names, policy):
    """Installs rendered files, made by the binary under test."""
    for name in names:
        target, where = INSTALL[name]
        # a case with a trusted keys file has a signed policy
        keys = ["--trusted-keys", "keys/trusted"] if os.path.exists(os.path.join(tmp, "keys/trusted")) else ["--no-verify-signature"]
        made = subprocess.run([BIN, "policy", "render", "--target", target, "--guest-home", os.path.join(tmp, "home"), *keys, "--now", "2026-12-05", policy],
                              cwd=tmp, capture_output=True, timeout=30)
        if made.returncode != 0:
            raise SystemExit(f"cannot render {target} for a case: {made.stderr.decode()[:300]}")
        path = pathlib.Path(tmp, where)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(made.stdout)
        path.chmod(0o644)


def doctor_setup(tmp, spec, policy):
    """Starts the fake gateway and installs rendered files."""
    install_rendered(tmp, spec.get("install", []), policy)
    return FakeGateway(spec)


CHECK_IDS = ["profiles", "managed-settings", "no-subscription", "gateway-allows", "gateway-refuses", "direct-blocked", "dns-blocked", "denied-paths"]


def doctor_problems(stdout, expect):
    try:
        text = stdout.decode()
        report = json.loads(text)
        if text != json.dumps(report, sort_keys=True, indent=2, ensure_ascii=False) + "\n":
            return ["stdout is not canonical JSON"]
        if set(report) != {"checks", "ok"} or any(set(c) != {"detail", "id", "status"} or not isinstance(c["detail"], str) for c in report["checks"]):
            return ["the report has wrong keys"]
        if [c["id"] for c in report["checks"]] != CHECK_IDS:
            return [f"checks are {[c['id'] for c in report['checks']]}"]
        got = {c["id"]: c["status"] for c in report["checks"]}
        problems = [f"{i} is {got[i]}, expected {expect['checks'][i]}" for i in CHECK_IDS if got[i] != expect["checks"][i]]
        if report["ok"] is not ("fail" not in got.values()):
            problems.append("ok does not fit the checks")
        if any(c["status"] == "fail" and not c["detail"] for c in report["checks"]):
            problems.append("a failed check has no detail")
        return problems
    except (ValueError, KeyError, TypeError) as error:
        return [f"stdout is not a doctor report: {error}"]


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
# failOn: only that subcommand ends with the exit code, the others with 0
if [ -s "$d/fail.on" ] && [ "$1" != "$(cat "$d/fail.on")" ]; then exit 0; fi
exit "$(cat "$d/run.exit")"
"""


FAKE_PS = """#!/bin/sh
# Fake ps: prints ps.out when asked for the columns devfence watch reads.
d=$(dirname "$0")
[ "$*" = "-axo pid=,ppid=,uid=,comm=" ] || exit 9
cat "$d/ps.out"
exit "$(cat "$d/ps.exit")"
"""


def fake_ps(tmp, spec):
    folder = pathlib.Path(tmp, "bin")
    folder.mkdir(exist_ok=True)
    (folder / "ps.out").write_bytes(bytes.fromhex(spec["hex"]) if "hex" in spec else spec.get("out", "").encode())
    (folder / "ps.exit").write_text(str(spec.get("exit", 0)))
    (folder / "ps").write_text(FAKE_PS)
    (folder / "ps").chmod(0o755)


def fake_tart(tmp, spec):
    folder = pathlib.Path(tmp, "bin")
    folder.mkdir()
    listing = spec.get("list", [])
    (folder / "list.out").write_text(listing if isinstance(listing, str) else json.dumps(listing, indent=2) + "\n")
    (folder / "list.exit").write_text(str(spec.get("listExit", 0)))
    (folder / "run.exit").write_text(str(spec.get("exit", 0)))
    (folder / "fail.on").write_text(spec.get("failOn", ""))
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
    elif expect["exit"] != 0 and not result.stderr and "calls" not in expect and "checks" not in expect:   # tart's own exit code has no message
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
        if "ps" in case:
            fake_ps(tmp, case["ps"])
        if "install" in case:   # rendered profiles for a `run --policy` case
            install_rendered(tmp, case["install"]["targets"], case["install"]["policy"])
        gateway = None
        if "doctor" in case:
            gateway = doctor_setup(tmp, case["doctor"], case["args"][-1])
        for name, mode in case.get("modes", {}).items():
            pathlib.Path(tmp, name).chmod(int(mode, 8))
        args = [a.replace("$TMP", tmp) for a in case["args"]]
        if gateway:
            down = case["doctor"].get("down")
            args = [a.replace("$GW", gateway.closed if down else gateway.open).replace("$OPEN", gateway.open).replace("$CLOSED", gateway.closed).replace("$DNS", gateway.dns) for a in args]
        if args[:1] == ["policy"] and "--format" not in args:
            args = args[:2] + ["--format", "json"] + args[2:]
        stdout = case["expect"].get("stdout")
        result = run(args, tmp, case.get("cwd"), case.get("env"))
        if "checks" in case["expect"]:
            problems = doctor_problems(result.stdout, case["expect"])
            if gateway.connects != case["expect"].get("connects", []):
                problems.append(f"the gateway was asked for {gateway.connects}, expected {case['expect'].get('connects', [])}")
            if problems:
                failures.append(f"cli/{case['id']}: " + "; ".join(problems))
            result.stdout = b""
        if gateway:
            gateway.close()
        check(f"cli/{case['id']}", result, case["expect"], stdout.replace("$TMP", tmp).encode() if stdout is not None else None)
        for name, wanted in case["expect"].get("written", {}).items():   # None: the file must not exist
            target = pathlib.Path(tmp, name)
            got = target.read_text() if target.exists() else None
            if got != wanted:
                failures.append(f"cli/{case['id']}: {name} holds {got!r}, expected {wanted!r}")
            if target.parent.is_dir() and [p.name for p in target.parent.iterdir() if p.name.startswith(".min-serials-")]:
                failures.append(f"cli/{case['id']}: a temporary file was left next to {name}")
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
