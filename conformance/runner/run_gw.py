#!/usr/bin/env python3
"""Runs every conformance/gw case against one devfence binary.

Usage: DEVFENCE_BIN=path/to/devfence python3 conformance/runner/run_gw.py
Needs pyyaml. Exit code 1 when any case fails.

For each case the harness starts a fake identity proxy and fake origin servers on
127.0.0.1, starts `devfence gw` with --connect-to pointing at them, plays the steps as a
client and compares the answers and the gateway's log lines (see spec/gw.md).

A case with `helper` gets a credential helper whose n-th run prints `outputs[n-1].out` and
exits with `outputs[n-1].exit`; `calls` lists the arguments of every expected run. The fake
proxy checks the Proxy-Authorization header against `upstream.auth`.

A case whose `upstream` has `tls` gets a fake proxy that speaks TLS, with certificates the
harness makes with openssl: `cert` picks the proxy's certificate (good, rogue: from a CA the
gateway does not trust, othername: valid but for another host), `clientCert: required` makes
it demand a client certificate from the trusted CA, `maxVersion: "1.2"` caps the version.
The case's own `tls` says which files the gateway gets: `ca` and `client` (good or rogue).

A step with `bulk: n` sends n lines of 1000 bytes while reading the answers.
A step with `trickle: n` then sends n more pings, 0.4 seconds apart, and reads each answer.
A step with `hold: true` then sends nothing and expects the gateway to close the
connection by itself, not sooner than 0.5 and not later than 6 seconds.

A fake answers every line it receives with "<label> <line>": the fake proxy's label is
"proxy <host>:<port>" (the CONNECT target it was given), an origin's is "origin <host>:<port>".
"""
import json
import os
import pathlib
import queue
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
BIN = os.path.abspath(os.environ["DEVFENCE_BIN"])
KEYS = {"listening": ["time", "event", "address", "policy", "upstream"],
        "connect": ["time", "event", "id", "client", "method", "host", "port", "decision", "route", "reason"],
        "close": ["time", "event", "id", "bytesUp", "bytesDown", "reason"]}
PING = b"ping\n"


def read_head(sock):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = sock.recv(4096)
        if not chunk:
            break
        data += chunk
    head, _, rest = data.partition(b"\r\n\r\n")
    return head, rest


def echo(sock, label, pending=b""):
    buffer = pending
    while True:
        while b"\n" in buffer:
            line, _, buffer = buffer.partition(b"\n")
            sock.sendall(label.encode() + b" " + line + b"\n")
        chunk = sock.recv(4096)
        if not chunk:
            return
        buffer += chunk


class Fake:
    """A listener on 127.0.0.1; each connection is served by `serve` in its own thread."""

    def __init__(self, serve):
        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.port = self.sock.getsockname()[1]
        self.serve = serve
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            threading.Thread(target=self.one, args=(conn,), daemon=True).start()

    def one(self, conn):
        try:
            conn.settimeout(10)
            self.serve(conn)
        except OSError:
            pass
        finally:
            conn.close()

    def close(self):
        self.sock.close()


OPENSSL_CONFIG = """[req]
distinguished_name = dn
prompt = no
[dn]
CN = devfence test
[ca]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign,cRLSign
[good]
basicConstraints = CA:FALSE
subjectAltName = DNS:idproxy.example-company.com
extendedKeyUsage = serverAuth
[othername]
basicConstraints = CA:FALSE
subjectAltName = DNS:other.example-company.com
extendedKeyUsage = serverAuth
[client]
basicConstraints = CA:FALSE
extendedKeyUsage = clientAuth
"""


def make_certs(folder):
    """Two CAs (ca: trusted, rogue), server certificates and client certificates."""
    folder.mkdir()
    config = folder / "openssl.cnf"
    config.write_text(OPENSSL_CONFIG)
    key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"]

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=folder, check=True, capture_output=True)
    for ca in ("ca", "rogue"):
        openssl("req", "-x509", *key, "-keyout", f"{ca}.key", "-out", f"{ca}.pem", "-days", "2",
                "-config", str(config), "-extensions", "ca", "-subj", f"/CN=devfence test {ca}")
    for name, ca, section in (("server-good", "ca", "good"), ("server-rogue", "rogue", "good"), ("server-othername", "ca", "othername"),
                              ("client-good", "ca", "client"), ("client-rogue", "rogue", "client")):
        openssl("req", "-new", *key, "-keyout", f"{name}.key", "-out", f"{name}.csr", "-config", str(config), "-subj", f"/CN={name}")
        openssl("x509", "-req", "-in", f"{name}.csr", "-CA", f"{ca}.pem", "-CAkey", f"{ca}.key", "-CAcreateserial",
                "-out", f"{name}.pem", "-days", "2", "-extfile", str(config), "-extensions", section)


def closed_port():
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def run_case(case, certs):
    problems = []
    fakes = []
    upstream = case.get("upstream")
    with tempfile.TemporaryDirectory() as tmp:
        for name, content in case["files"].items():
            target = pathlib.Path(tmp, name)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(json.dumps(content))
        args = ["gw", "--listen", "127.0.0.1:0", "--head-timeout", "1", "--format", "json", *case.get("args", [])]
        if case.get("tls"):
            args += ["--upstream-ca", str(certs / f"{case['tls'].get('ca', 'ca')}.pem")]
            if "client" in case["tls"]:
                args += ["--upstream-cert", str(certs / f"client-{case['tls']['client']}.pem"),
                         "--upstream-key", str(certs / f"client-{case['tls']['client']}.key")]
        if upstream:
            context = None
            if "tls" in upstream:
                context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
                name = f"server-{upstream['tls'].get('cert', 'good')}"
                context.load_cert_chain(certs / f"{name}.pem", certs / f"{name}.key")
                if upstream["tls"].get("clientCert") == "required":
                    context.verify_mode = ssl.CERT_REQUIRED
                    context.load_verify_locations(certs / "ca.pem")
                if upstream["tls"].get("maxVersion") == "1.2":
                    context.maximum_version = ssl.TLSVersion.TLSv1_2

            def serve_proxy(plain):
                if context is None:
                    return serve_proxy_inner(plain)
                conn = context.wrap_socket(plain, server_side=True)
                try:
                    serve_proxy_inner(conn)
                finally:
                    conn.close()

            def serve_proxy_inner(conn):
                head, rest = read_head(conn)
                words = head.split(b"\r\n")[0].decode().split(" ")
                target = words[1] if len(words) == 3 else "?"
                auth = f"Proxy-Authorization: {upstream['auth']}\r\n" if "auth" in upstream else ""
                if head + b"\r\n\r\n" != f"CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth}\r\n".encode():
                    problems.append(f"the upstream proxy received an unexpected request: {head[:300]!r}")
                if upstream.get("answer407"):
                    conn.sendall(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nContent-Length: 0\r\n\r\n")
                    return
                if target in upstream.get("refuse", []):
                    conn.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    return
                conn.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
                echo(conn, f"proxy {target}", rest)
            if upstream.get("down"):
                port = closed_port()
            else:
                fakes.append(Fake(serve_proxy))
                port = fakes[-1].port
            args += ["--connect-to", f"{upstream['address']}=127.0.0.1:{port}"]
        helper = case.get("helper")
        helper_dir = pathlib.Path(tmp, "helper")
        if helper:
            helper_dir.mkdir()
            for n, output in enumerate(helper["outputs"], 1):
                (helper_dir / f"out.{n}").write_bytes(output["out"].encode())
                (helper_dir / f"exit.{n}").write_text(str(output.get("exit", 0)))
            script = helper_dir / "run"
            script.write_text('#!/bin/sh\nd=$(dirname "$0")\nn=$(($(cat "$d/count" 2>/dev/null || echo 0) + 1))\necho "$n" > "$d/count"\n'
                              'echo "$*" >> "$d/args"\n[ -f "$d/out.$n" ] || exit 3\ncat "$d/out.$n"\nexit "$(cat "$d/exit.$n")"\n')
            script.chmod(0o755)
            args += ["--upstream-auth-helper", str(script.resolve())]
        for origin in case.get("origins", []):
            name = origin["name"]
            if origin.get("down"):
                port = closed_port()
            else:
                fakes.append(Fake(lambda conn, name=name: echo(conn, f"origin {name}")))
                port = fakes[-1].port
            args += ["--connect-to", f"{name}={'127.0.0.1'}:{port}"]
        gateway = subprocess.Popen([BIN, *args, case["policy"]], cwd=tmp, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        lines = queue.Queue()

        def pump():
            for raw in gateway.stdout:
                lines.put(raw.decode())
        threading.Thread(target=pump, daemon=True).start()
        log = []
        try:
            try:
                first = json.loads(lines.get(timeout=10))
            except queue.Empty:
                gateway.kill()
                return [f"the gateway did not start: exit {gateway.wait()}"]
            log.append(first)
            gw_port = int(first.get("address", ":0").rsplit(":", 1)[1])
            for number, step in enumerate(case["steps"], 1):
                where = f"step {number}"
                expect = step["expect"]
                client = socket.create_connection(("127.0.0.1", gw_port), timeout=10)
                try:
                    if "raw" in step:
                        payload = step["raw"].encode()
                    elif "fill" in step:
                        payload = b"X" * step["fill"]
                    else:
                        headers = step.get("headers", ["Host: ignored.example"])
                        payload = "".join(line + "\r\n" for line in [step["request"], *headers]).encode() + b"\r\n"
                    ping = (b"a" * 999 + b"\n") * step["bulk"] if "bulk" in step else PING
                    if step.get("early"):
                        payload += ping
                    if payload:
                        client.sendall(payload)
                    if expect["status"] == "forwarded":
                        # the origin echoes every line it received, so the answer shows the forwarded head
                        client.sendall(PING)
                        label = f"origin {expect['origin']} ".encode()
                        want = b"".join(label + line.encode() + b"\r\n" for line in expect["received"]) + label + PING
                        got = b""
                        while len(got) < len(want):
                            chunk = client.recv(4096)
                            if not chunk:
                                break
                            got += chunk
                        if got != want:
                            problems.append(f"{where}: the origin received {got!r}, expected {want!r}")
                        client.shutdown(socket.SHUT_WR)
                        if client.recv(4096):
                            problems.append(f"{where}: unexpected bytes after the answer")
                        continue
                    try:
                        head, rest = read_head(client)
                    except ConnectionResetError:
                        if expect["status"] != "closed":
                            raise
                        head = rest = b""
                    if expect["status"] == "closed":
                        if head or rest:
                            problems.append(f"{where}: expected the connection to be closed, got {head[:60]!r}")
                        continue
                    words = head.split(b"\r\n")[0].decode().split(" ")
                    status = int(words[1]) if len(words) > 1 and words[1].isdigit() else None
                    if status != expect["status"]:
                        problems.append(f"{where}: status {status}, expected {expect['status']}")
                        continue
                    if status == 200:
                        if head != b"HTTP/1.1 200 Connection established":
                            problems.append(f"{where}: wrong 200 answer {head!r}")
                        if not step.get("early"):
                            threading.Thread(target=client.sendall, args=(ping,), daemon=True).start()
                        want = b"".join(expect["via"].encode() + b" " + line + b"\n" for line in ping.split(b"\n")[:-1])
                        got = rest
                        while len(got) < len(want):
                            chunk = client.recv(4096)
                            if not chunk:
                                break
                            got += chunk
                        if got != want:
                            problems.append(f"{where}: tunnel answered {got[:200]!r} ({len(got)} bytes), expected {want[:200]!r} ({len(want)} bytes)")
                        for _ in range(step.get("trickle", 0)):
                            time.sleep(0.4)
                            client.sendall(PING)
                            want, got = expect["via"].encode() + b" " + PING, b""
                            while len(got) < len(want):
                                chunk = client.recv(4096)
                                if not chunk:
                                    break
                                got += chunk
                            if got != want:
                                problems.append(f"{where}: trickle answered {got!r}, expected {want!r}")
                                break
                        if step.get("hold"):
                            started = time.time()
                            client.settimeout(6)
                            try:
                                extra = client.recv(4096)
                            except socket.timeout:
                                problems.append(f"{where}: the gateway did not close the idle connection in 6 seconds")
                                continue
                            except ConnectionResetError:
                                extra = b""
                            if extra:
                                problems.append(f"{where}: unexpected bytes on an idle connection")
                            elif time.time() - started < 0.5:
                                problems.append(f"{where}: the connection was closed before the idle timeout")
                            continue
                        client.shutdown(socket.SHUT_WR)
                        if client.recv(4096):
                            problems.append(f"{where}: unexpected bytes after the answer")
                    else:
                        if b"Connection: close" not in head or b"Content-Length: 0" not in head:
                            problems.append(f"{where}: refusal without the required headers: {head!r}")
                        if rest or client.recv(4096):
                            problems.append(f"{where}: a refusal must have no body and close")
                except OSError as error:
                    problems.append(f"{where}: {error}")
                finally:
                    client.close()
            wanted = 1 + len(case["log"])
            deadline = time.time() + 5
            while len(log) < wanted and time.time() < deadline:
                try:
                    log.append(json.loads(lines.get(timeout=0.2)))
                except queue.Empty:
                    pass
            time.sleep(0.2)
            while not lines.empty():
                log.append(json.loads(lines.get()))
        finally:
            gateway.terminate()
            gateway.wait()
            if helper:
                calls = (helper_dir / "args").read_text().splitlines() if (helper_dir / "args").exists() else []
                if calls != helper["calls"]:
                    problems.append(f"helper runs {calls}, expected {helper['calls']}")
            for fake in fakes:
                fake.close()
    for entry in log:
        if list(entry) != KEYS.get(entry.get("event"), []):
            problems.append(f"log line with wrong keys or key order: {entry}")
        stamp = str(entry.get("time", ""))
        if len(stamp) != 20 or stamp[10] != "T" or stamp[-1] != "Z":
            problems.append(f"log line with a wrong time: {entry}")
    first = dict(log[0])
    first.pop("time", None)
    first["address"] = str(first.get("address", "")).rsplit(":", 1)[0]
    listening = {"event": "listening", "address": "127.0.0.1", **case["listening"]}
    if first != listening:
        problems.append(f"first log line {first}, expected {listening}")
    rest = sorted(log[1:], key=lambda e: (e.get("id", 0), e.get("event") == "close"))
    got = [{k: v for k, v in e.items() if k != "time"} for e in rest]
    if got != case["log"]:
        problems.append("log differs:\n      got      " + "\n      got      ".join(map(json.dumps, got)) +
                        "\n      expected " + "\n      expected ".join(map(json.dumps, case["log"])))
    return problems


def main():
    failures, ran = [], 0
    scratch = tempfile.TemporaryDirectory()
    certs = pathlib.Path(scratch.name, "certs")
    make_certs(certs)
    for path in sorted((ROOT / "conformance/gw").glob("*.yaml")):
        case = yaml.safe_load(path.read_text())
        ran += 1
        for problem in run_case(case, certs):
            failures.append(f"gw/{case['id']}: {problem}")
    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print(f"gateway conformance: {len(failures)} problems in {ran} cases for {BIN}", file=sys.stderr)
        sys.exit(1)
    print(f"gateway conformance: ok, {ran} cases passed for {BIN}")


if __name__ == "__main__":
    main()
