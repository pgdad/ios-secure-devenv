# Gateway

`devfence gw` is the host-side egress gateway: the only address the VM can reach. It
accepts HTTP `CONNECT` requests, decides each one from the policy, and either tunnels it
or refuses it. Every decision is logged. Both implementations must behave identically for
everything in this file.

This first version tunnels `CONNECT` only. Not yet specified: forwarding of plain HTTP
requests (`GET http://...`, which system OCSP checks on port 80 use), upstream
authentication (Kerberos, mTLS, keychain) and TLS to the upstream proxy.

## Command

```text
devfence gw --listen <ipv4>[:<port>] [--allow-from <cidr>]
            [--connect-to <host>:<port>=<ipv4>:<port>]... [--head-timeout <seconds>]
            [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
            [--no-verify-signature] <file>
```

- `<file>` is a policy. It is evaluated exactly as by `policy validate`, with the same
  flags, diagnostics and exit codes; the gateway starts only when there is no error.
- `--listen` is required. The port defaults to 3128; port 0 lets the system pick one.
- `--allow-from`: clients whose address is outside this network are refused. Default: no
  check. In production it is the VM network.
- `--connect-to` replaces the address the gateway connects to for one `host:port`. It
  never changes a decision; decisions use the requested name and port. It applies to
  the upstream proxy's `host:port` as well. May be given several times; the same
  `host:port` twice is a usage error. It exists for tests and for pinning addresses.
- `--head-timeout`: seconds allowed for reading a request head or an upstream response
  head, 1 to 300, default 10.
- Usage errors exit with 2 before the policy is read.

The gateway refuses to start, with exit code 6 and a message on stderr, when

- the policy has an `identityProxy` whose `url` is not `http://` or whose `auth.type` is
  not `none` (not supported yet), or
- the listen address cannot be bound.

It then runs until it is ended by a signal.

## Decision

Lists come from the effective policy (`policy.md`). For each accepted connection, in
this order:

1. **Client.** If `--allow-from` is given and the client address is outside it, the
   connection is closed without a response. Reason `client`.
2. **Head.** The request head ends with the first `\r\n\r\n`. If it does not arrive
   within the head timeout: status 408, reason `timeout`. If the connection ends first,
   or the first 8192 bytes hold no end of head: 400, reason `bad-request`.
3. **Request line.** The first line must be three parts separated by single spaces,
   none empty, the last one `HTTP/1.1` or `HTTP/1.0`; otherwise 400, `bad-request`.
   Other header lines are ignored.
4. **Method.** A method other than `CONNECT`: 405, reason `method`.
5. **Target.** The target is split at its last colon into host and port. The host is 1
   to 253 characters from `A-Z a-z 0-9 . -`; the port is 1 to 5 digits without a leading
   zero, from 1 to 65535. Otherwise 400, `bad-request`. The host is then lower-cased.
6. **Policy.**
   - Host in `egress.viaProxy`: the port must be 443, else 403, reason `port`.
   - Host in an `egress.direct` entry: the entry must not be expired, else 403, reason
     `host`; the port must be one of its `ports`, else 403, reason `port`. An entry is
     expired when its `expires` is before the current UTC date, or before `--now` when
     that is given.
   - Any other host, including IP addresses: 403, reason `host`.
7. **Route.** A `viaProxy` host goes through the upstream proxy (route `proxy`) when the
   policy has an `identityProxy`, and is connected directly (route `direct`) when it has
   none. A `direct` host is always connected directly.
8. **Connect.** Connections are made to the `--connect-to` address when one is given for
   that `host:port`, otherwise to the name's addresses from the system resolver, with a
   10 second limit.
   - Route `direct`: connect to the target. Failure: 502, reason `connect-failed`.
   - Route `proxy`: connect to the upstream `host:port` (port 80 when the URL has none).
     Failure: 502, reason `upstream-unreachable`. Then send exactly
     `CONNECT <host>:<port> HTTP/1.1\r\nHost: <host>:<port>\r\n\r\n` and read the response
     head under the rules of step 2. The second part of its first line must be three
     characters starting with `2`. Anything else: 502, reason `upstream-refused`.
9. **Tunnel.** The gateway answers `HTTP/1.1 200 Connection established\r\n\r\n` and
   copies bytes both ways. Bytes that arrived after the request head go to the target;
   bytes that arrived after the upstream's response head go to the client. When one
   direction ends, by end of stream or by error, the gateway stops writing to the other
   side (half-close) and keeps copying the other direction until it ends too.

Refusals are answered with

```text
HTTP/1.1 <status> <text>\r\nContent-Length: 0\r\nConnection: close\r\n\r\n
```

and the connection is closed. Texts: 400 `Bad Request`, 403 `Forbidden`, 405 `Method Not
Allowed`, 408 `Request Timeout`, 502 `Bad Gateway`.

## Log

One JSON object per line on stdout, written and flushed when the event happens. Keys are
exactly these, in this order. `time` is UTC, `YYYY-MM-DDTHH:MM:SSZ`.

```json
{"time":"...","event":"listening","address":"192.168.64.1:3128","policy":"bank-baseline","upstream":"idproxy.example-bank.com:8080"}
{"time":"...","event":"connect","id":1,"client":"192.168.64.2","host":"claude.ai","port":443,"decision":"allow","route":"proxy","reason":"ok"}
{"time":"...","event":"close","id":1,"bytesUp":517,"bytesDown":4096}
```

- `listening` is the first line. `address` is the bound address with the real port;
  `upstream` is the upstream `host:port`, or the empty string.
- `connect` is written once per accepted connection, when its outcome is known: for a
  tunnel, after the target (and the upstream proxy) accepted and before the 200 answer.
  `id` counts accepted connections from 1.
  - `decision` is `allow` (reason `ok`), `deny` (reasons `client`, `timeout`,
    `bad-request`, `method`, `host`, `port`) or `error` (reasons `connect-failed`,
    `upstream-unreachable`, `upstream-refused`).
  - `host` and `port` are the lower-cased host and the port once step 5 has passed;
    before that they are `""` and `0`.
  - `route` is `proxy` or `direct` once step 7 has passed, else `""`.
- `close` is written when a tunnel has ended in both directions. `bytesUp` counts bytes
  written to the target, `bytesDown` bytes written to the client, both without the
  heads.
- Everything except `time` and the port in `address` is compared by the conformance
  suite (`conformance/gw`).
