#!/usr/bin/env python3
"""Differential test: random policies must give identical results from two binaries.

Usage: python3 conformance/runner/diff_fuzz.py <binary-a> <binary-b> [--count N] [--seed S]
Compares exit code, diagnostics (without their messages) and stdout for
`policy validate` and every render target. Exit code 1 on the first disagreement.
"""
import argparse
import json
import os
import pathlib
import random
import subprocess
import sys
import tempfile

HOSTS = ["api.anthropic.com", "claude.ai", "bedrock-runtime.us-east-1.amazonaws.com",
         "bedrock-runtime.eu-west-1.amazonaws.com", "github.example-company.com", "ocsp.apple.com",
         "artifactory.example-company.com", "Bad_Host", "*.example.com"]
S = "/Volumes/My Shared Files"
PATHS = [f"{S}/app", f"{S}/app/Config", f"{S}/app/Config/Secrets.xcconfig", f"{S}/app/Gen", f"{S}/specs",
         f"{S}/specs/out", "~/Library/Caches", "~/Library/Developer/Xcode/DerivedData", "~/.ssh/config",
         "~/.claude/x", "/private/var/tmp", "/Applications/Xcode.app", "~/a \"q\"\\b", "relative/path", "/a/../b"]
TOOLS = ["WebFetch", "WebSearch", "Bash(curl:*)", "Bash(git push:*)", "bad tool"]
DATES = ["2027-06-30", "2026-06-30", "2026-12-05", "2026-02-30", "2028-02-29", "2027-13-01", "tomorrow"]
KEYS = str(pathlib.Path(__file__).resolve().parents[1] / "keys" / "trusted-keys")
TARGETS = ["nono-agent", "nono-test", "claude", "gw", "vm", "pf"]


# mostly valid images, and some the schema must refuse
VM_IMAGES = ["registry.example-company.com/macos/ios-dev@sha256:" + "0123456789abcdef" * 4] * 3 + [
    "registry.example-company.com:5000/a/b@sha256:" + "f" * 64,
    "registry.example-company.com/macos/ios-dev:27.2",
    "registry.example-company.com/macos/ios-dev@sha256:" + "0" * 63,
    "ios-dev-final",
    "registry.example-company.com//ios-dev@sha256:" + "0" * 64,
]

def maybe(rng, p):
    return rng.random() < p


def some(rng, pool, lo, hi):
    return [rng.choice(pool) for _ in range(rng.randint(lo, hi))]


def policy(rng, name, extends):
    env = rng.choice(["development", "development", "production"])
    doc = {"apiVersion": "devfence/v1", "kind": "Policy", "metadata": {"name": name, "environment": env}}
    if extends is not None:
        doc["metadata"]["extends"] = extends
    baseline_part = 0.8 if not extends else 0.08
    if maybe(rng, baseline_part):
        doc["constraints"] = {k: maybe(rng, 0.5) for k in ("allowDirectEgressOverlays", "forbidSubscription") if maybe(rng, 0.7)}
    if maybe(rng, baseline_part * 0.6):
        doc["identityProxy"] = {"url": "http://idproxy.example-company.com:8080", "auth": {"type": rng.choice(["kerberos", "mtls", "none"])}}
        if maybe(rng, 0.5):
            doc["identityProxy"]["caBundle"] = "/Library/DevFence/company-ca.pem"
    if maybe(rng, baseline_part * 0.5):
        doc["audit"] = {"otlpEndpoint": "https://otel.example-company.com"}
    if maybe(rng, baseline_part * 0.4):
        doc["vm"] = {"image": rng.choice(VM_IMAGES)}
    if maybe(rng, 0.3):
        doc["metadata"]["serial"] = rng.choice([1, 7, 20261206, 999999999999, 0, -3, 1000000000000, "7"])
    if maybe(rng, 0.8):
        egress = {}
        if maybe(rng, 0.85):
            egress["viaProxy"] = [{"host": h} for h in some(rng, HOSTS[:7] if maybe(rng, 0.93) else HOSTS, 0, 4)]
        if maybe(rng, 0.45):
            egress["direct"] = [{"host": rng.choice(HOSTS[:7]), "ports": rng.sample([80, 443, 8443, 22], rng.randint(1, 3)),
                                 "reason": "Certificate revocation checks", "approvedBy": "SEC-" + str(rng.randint(1, 3)),
                                 "expires": rng.choice(DATES[:5] if maybe(rng, 0.9) else DATES)} for _ in range(rng.randint(0, 3))]
        doc["egress"] = egress
    if maybe(rng, 0.85):
        fs = {}
        if maybe(rng, 0.7):
            fs["shares"] = []
            for share in some(rng, ["app", "specs", "extra"], 0, 3):
                entry = {"name": share, "mode": rng.choice(["ro", "rw"])}
                if maybe(rng, 0.7):
                    entry["hostPath"] = "~/dev/" + share
                fs["shares"].append(entry)
        if maybe(rng, 0.85):
            fs["rules"] = []
            for path in some(rng, PATHS[:12] if maybe(rng, 0.92) else PATHS, 0, 6):
                kind = "file" if path.endswith((".xcconfig", "config", "/x")) else "dir"
                if maybe(rng, 0.08):
                    kind = "file" if kind == "dir" else "dir"
                entry = {"path": path, "kind": kind, "access": rng.choice(["none", "ro", "rw", "rw"])}
                if maybe(rng, 0.3):
                    entry["scope"] = rng.choice(["all", "agent", "test"])
                fs["rules"].append(entry)
        doc["filesystem"] = fs
    if maybe(rng, 0.8):
        agents = {}
        if maybe(rng, 0.85):
            claude = {"provider": rng.choice(["bedrock", "bedrock", "subscription"])}
            if maybe(rng, 0.75):
                claude["model"] = rng.choice(["us.anthropic.model-a", "us.anthropic.model-b"])
            if maybe(rng, 0.3):
                claude["minimumVersion"] = rng.choice(["2.1.337", "2.2.0", "latest"])
            if maybe(rng, 0.7):
                claude["denyTools"] = list(dict.fromkeys(some(rng, TOOLS[:4] if maybe(rng, 0.95) else TOOLS, 0, 3)))
            agents["claude"] = claude
        if maybe(rng, 0.4):
            agents["herdr"] = {"enabled": maybe(rng, 0.5)}
        doc["agents"] = agents
    if maybe(rng, 0.5):
        doc["testRunner"] = {"simulator": maybe(rng, 0.6)}
    if maybe(rng, 0.03):
        doc["unexpected"] = True
    return doc


GOOD_PATHS = [(f"{S}/app", "dir"), (f"{S}/app/Config", "dir"), (f"{S}/app/Config/Secrets.xcconfig", "file"),
              (f"{S}/app/Config/Signing.xcconfig", "file"), (f"{S}/app/Gen", "dir"), (f"{S}/app/Gen/deep/er", "dir"),
              (f"{S}/specs", "dir"), (f"{S}/specs/out", "dir"), ("~/Library/Caches", "dir"), ("~/.gitconfig", "file"),
              ("~/Library/Developer/Xcode/DerivedData", "dir"), ("/Applications/Xcode.app", "dir"), ("~/a \"q\"\\b", "dir")]


def valid_pair(rng):
    """A baseline that passes every check, and an overlay that only narrows it."""
    bedrock = maybe(rng, 0.6)
    hosts = rng.sample(["github.example-company.com", "artifactory.example-company.com", "ocsp.apple.com", "crl.apple.com"], rng.randint(0, 4))
    via, direct_hosts = hosts[: len(hosts) // 2 + 1], hosts[len(hosts) // 2 + 1:]
    if bedrock:
        via.append(rng.choice(["bedrock-runtime.us-east-1.amazonaws.com", "bedrock-runtime.eu-west-1.amazonaws.com"]))
    else:
        via += rng.sample(["api.anthropic.com", "claude.ai", "platform.claude.com"], rng.randint(0, 3))
    rng.shuffle(via)
    base = {"apiVersion": "devfence/v1", "kind": "Policy", "metadata": {"name": "base", "environment": "development"},
            "constraints": {"allowDirectEgressOverlays": maybe(rng, 0.5), "forbidSubscription": bedrock and maybe(rng, 0.5)},
            "egress": {"viaProxy": [{"host": h} for h in via],
                       "direct": [{"host": h, "ports": rng.sample([80, 443, 8443], rng.randint(1, 3)), "reason": "Certificate revocation checks",
                                   "approvedBy": "SEC-7", "expires": rng.choice(["2027-06-30", "2026-06-30", "2026-12-05", "2028-02-29"])} for h in direct_hosts]}}
    if maybe(rng, 0.5):
        base["identityProxy"] = {"url": "http://idproxy.example-company.com:8080", "auth": {"type": "kerberos"}}
        if maybe(rng, 0.6):
            base["identityProxy"]["caBundle"] = "/Library/DevFence/company-ca.pem"
    if maybe(rng, 0.5):
        base["audit"] = {"otlpEndpoint": "https://otel.example-company.com"}
    if maybe(rng, 0.4):
        base["vm"] = {"image": rng.choice(VM_IMAGES)}
    specs_mode = rng.choice(["ro", "rw"])
    base["filesystem"] = {"shares": [{"name": "app", "mode": "rw", "hostPath": "~/dev/app"}, {"name": "specs", "mode": specs_mode, "hostPath": "~/dev/specs"}], "rules": []}
    chosen = sorted(rng.sample(GOOD_PATHS, rng.randint(1, len(GOOD_PATHS))))
    denied = []
    for path, kind in chosen:
        if any(path.startswith(d + "/") for d in denied):
            access = "none"
        else:
            access = rng.choice(["rw", "rw", "ro", "none"])
            if access == "rw" and specs_mode == "ro" and path.startswith(f"{S}/specs"):
                access = "ro"
        if access == "none" and kind == "dir":
            denied.append(path)
        rule = {"path": path, "kind": kind, "access": access}
        if maybe(rng, 0.25):
            rule["scope"] = rng.choice(["agent", "test", "all"])
        base["filesystem"]["rules"].append(rule)
    claude = {"provider": "bedrock" if bedrock else "subscription", "denyTools": rng.sample(TOOLS[:4], rng.randint(0, 3))}
    if bedrock or maybe(rng, 0.3):
        claude["model"] = "us.anthropic.model-a"
    if maybe(rng, 0.4):
        claude["minimumVersion"] = "2.1.337"
    base["agents"] = {"claude": claude, "herdr": {"enabled": maybe(rng, 0.5)}}
    base["testRunner"] = {"simulator": maybe(rng, 0.6)}
    if maybe(rng, 0.35):
        return base, None
    top = {"apiVersion": "devfence/v1", "kind": "Policy", "metadata": {"name": "p", "environment": "development", "extends": ["base"]}}
    if maybe(rng, 0.7):
        keep = [h for h in via if "bedrock" in h or maybe(rng, 0.6)]
        top["egress"] = {"viaProxy": [{"host": h} for h in keep]}
        if maybe(rng, 0.4):
            top["egress"]["direct"] = [d for d in base["egress"]["direct"] if maybe(rng, 0.6)]
    if maybe(rng, 0.8):
        fs = {}
        if maybe(rng, 0.6):
            fs["shares"] = [{"name": sh["name"], "mode": sh["mode"] if maybe(rng, 0.7) else "ro"} | ({"hostPath": "~/team/" + sh["name"]} if maybe(rng, 0.7) else {})
                            for sh in base["filesystem"]["shares"] if maybe(rng, 0.8)]
        if maybe(rng, 0.8):
            order = {"none": 0, "ro": 1, "rw": 2}
            fs["rules"] = []
            for rule in base["filesystem"]["rules"]:
                if maybe(rng, 0.75):
                    new = dict(rule)
                    new["access"] = rng.choice([a for a in order if order[a] <= order[rule["access"]]])
                    fs["rules"].append(new)
        top["filesystem"] = fs
    if maybe(rng, 0.5):
        top["agents"] = {"claude": {"provider": claude["provider"], "denyTools": claude["denyTools"] + rng.sample(TOOLS[:4], rng.randint(0, 2))}}
        top["agents"]["claude"]["denyTools"] = list(dict.fromkeys(top["agents"]["claude"]["denyTools"]))
    if maybe(rng, 0.3):
        top["testRunner"] = {"simulator": False}
    return base, top


RAW = ["", "a: &x 1\nb: *x\n", "a: !!str 1\n", "a: 1\na: 2\n", "---\na: 1\n---\nb: 2\n", "[1, 2]\n", "? [a]\n: 1\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata:\n  name: p\n  environment: development\negress:\n  direct:\n    - {host: ocsp.apple.com, ports: [080], reason: Certificate checks, approvedBy: SEC-1, expires: 2027-06-30}\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata: {name: yes, environment: development}\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata: {name: p, environment: development}\ntestRunner: {simulator: yes}\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata: {name: p, environment: development}\nagents: {claude: {provider: subscription, minimumVersion: 2.1}}\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata: {name: p, environment: development}\negress:\n  direct:\n    - {host: ocsp.apple.com, ports: [+80, -0, 0x50, 99999999999999999999], reason: Certificate checks, approvedBy: SEC-1, expires: '2027-06-30'}\n",
       "apiVersion: devfence/v1\nkind: Policy\nmetadata:\n  name: |\n    p\n  environment: development\n", "a: [1, 2\n", "\tbad"]


def run(binary, args, cwd):
    r = subprocess.run([binary, *args], cwd=cwd, capture_output=True, timeout=30)
    try:   # the message is for people and is not part of the contract
        stderr = [[d[k] for k in ("severity", "code", "policy", "pointer")] for d in map(json.loads, r.stderr.decode().splitlines())]
    except (ValueError, KeyError):
        stderr = r.stderr.decode()
    return r.returncode, stderr, r.stdout


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("a")
    ap.add_argument("b")
    ap.add_argument("--count", type=int, default=300)
    ap.add_argument("--seed", type=int, default=1)
    opts = ap.parse_args()
    a, b = os.path.abspath(opts.a), os.path.abspath(opts.b)
    rng = random.Random(opts.seed)
    exits, runs = {}, 0
    with tempfile.TemporaryDirectory() as tmp:
        pdir = pathlib.Path(tmp, "policies")
        pdir.mkdir()
        for n in range(opts.count + len(RAW)):
            for old in pdir.iterdir():
                old.unlink()
            if n < len(RAW):
                (pdir / "p.yaml").write_text(RAW[n])
            elif maybe(rng, 0.5):
                base, top = valid_pair(rng)
                if top is None:
                    base["metadata"]["name"] = "p"
                    (pdir / "p.yaml").write_text(json.dumps(base, indent=1))
                else:
                    (pdir / "base.yaml").write_text(json.dumps(base, indent=1))
                    (pdir / "p.yaml").write_text(json.dumps(top, indent=1))
            else:
                overlay = maybe(rng, 0.6)
                extends = None
                if overlay:
                    extends = ["base"] if maybe(rng, 0.94) else rng.choice([[], ["missing"], ["other"]])
                    base = policy(rng, "base" if maybe(rng, 0.96) else "other", ["x"] if maybe(rng, 0.03) else None)
                    if maybe(rng, 0.75):   # keep most overlays in the baseline's environment
                        pass
                    (pdir / "base.yaml").write_text(json.dumps(base, indent=1))
                top = policy(rng, "p", extends)
                if overlay and maybe(rng, 0.8):
                    top["metadata"]["environment"] = base["metadata"]["environment"]
                if overlay and maybe(rng, 0.5):   # derive a plausible narrowing overlay from the baseline
                    for key in ("egress", "filesystem", "agents"):
                        if key in base and maybe(rng, 0.7):
                            top[key] = json.loads(json.dumps(base[key]))
                    for key in ("constraints", "identityProxy", "audit", "vm"):
                        top.pop(key, None)
                    for rule in top.get("filesystem", {}).get("rules", []):
                        if maybe(rng, 0.3):
                            rule["access"] = rng.choice(["none", "ro"])
                    via = top.get("egress", {}).get("viaProxy")
                    if via and maybe(rng, 0.4):
                        via.pop(rng.randrange(len(via)))
                    for share in top.get("filesystem", {}).get("shares", []):
                        share.setdefault("hostPath", "~/dev/" + share["name"])
                (pdir / "p.yaml").write_text(json.dumps(top, indent=1))
                if maybe(rng, 0.05):
                    (pdir / "p.yaml.sig").write_text("sig")
            common = ["--format", "json", "--now", "2026-12-05"] + (["--trusted-keys", KEYS] if maybe(rng, 0.08) else ["--no-verify-signature"])
            commands = [["policy", "validate", *common, "policies/p.yaml"]]
            for target in TARGETS:
                extra = ["--vm-net", "10.1.2.0/29", "--host-ip", "10.1.2.1"] if target == "pf" else []
                commands.append(["policy", "render", "--target", target, *common, *extra, "policies/p.yaml"])
            for args in commands:
                ra, rb = run(a, args, tmp), run(b, args, tmp)
                runs += 1
                exits[ra[0]] = exits.get(ra[0], 0) + 1
                if ra != rb:
                    print(f"DISAGREEMENT (seed {opts.seed}, policy {n}): {' '.join(args)}", file=sys.stderr)
                    for f in sorted(pdir.iterdir()):
                        print(f"--- {f.name}\n{f.read_text()}", file=sys.stderr)
                    for label, r in (("a", ra), ("b", rb)):
                        print(f"--- {label}: exit {r[0]}\nstderr: {r[1]}\nstdout: {r[2].decode()[:1500]}", file=sys.stderr)
                    sys.exit(1)
    print(f"diff-fuzz: ok, {runs} runs agree (seed {opts.seed}); exit codes seen: {dict(sorted(exits.items()))}")


if __name__ == "__main__":
    main()
