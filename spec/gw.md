# Gateway

`devfence gw` is the host-side egress gateway: the only address the VM can reach. It
accepts HTTP `CONNECT` requests and plain HTTP proxy requests (`GET http://...`, which
system OCSP checks use), decides each one from the policy, and either carries it or
refuses it. Every decision is logged. Both implementations must behave identically for
everything in this file.

Not yet specified: a client certificate whose key stays in the keychain (the key must be
a PEM file for now), and the system trust store for the upstream proxy.

## Command

```text
devfence gw --listen <ipv4>[:<port>] [--allow-from <cidr>]
            [--connect-to <host>:<port>=<ipv4>:<port>]... [--head-timeout <seconds>]
            [--idle-timeout <seconds>]
            [--upstream-auth-helper <path>]
            [--upstream-ca <pem>] [--upstream-cert <pem> --upstream-key <pem>]
            [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
            [--min-serials <file>]
            (--trusted-keys <file> | --no-verify-signature) <file>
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
- `--idle-timeout`: seconds a tunnel or forward may go without a byte in either
  direction before the gateway ends it (see step 9), 1 to 65535, default 900.
- `--upstream-auth-helper` is the program that supplies the credential for the identity
  proxy (see Upstream authentication). It must be an absolute path.
- `--upstream-ca`, `--upstream-cert` and `--upstream-key` are PEM files for TLS to the
  identity proxy (see Upstream TLS). Absolute paths; the certificate and the key are
  given together or not at all.
- Usage errors exit with 2 before the policy is read.

The gateway refuses to start, with exit code 6 and a message on stderr, when

- the policy's `identityProxy` has an `https://` url and `--upstream-ca` is missing,
- its `auth.type` is `mtls` and the url is not `https://`, or `--upstream-cert` and
  `--upstream-key` are missing,
- a TLS file that is needed cannot be read or holds no usable certificate or key,
- its `auth.type` is `kerberos` or `basic-from-keychain` and `--upstream-auth-helper` is
  missing or does not name a file, or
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
3. **Request line.** The first line must hold only bytes from 0x20 to 0x7E and be three
   parts separated by single spaces, none empty, the last one `HTTP/1.1` or `HTTP/1.0`;
   otherwise 400, `bad-request`.
4. **Method.** `CONNECT` asks for a tunnel. `GET`, `HEAD`, `POST`, `PUT`, `PATCH`,
   `DELETE` and `OPTIONS` ask for a forward. Any other method: 405, reason `method`.
5. **Target.** A failure in this step is 400, `bad-request`.
   - Tunnel: the target is split at its last colon into host and port.
   - Forward: the target must start with `http://`. The authority is what follows, up
     to the first `/` or `?`; the path is the rest, with `/` put in front when it does
     not start with `/`. An authority with a colon is split at its last colon into host
     and port; without one the port is 80.
   - The host is 1 to 253 characters from `A-Z a-z 0-9 . -`; the port is 1 to 5 digits
     without a leading zero, from 1 to 65535. The host is then lower-cased.
   - Forward: every header line must have a colon after at least one character and must
     not contain a carriage return or line feed. Tunnel: header lines are ignored.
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
   - Route `proxy`: get the credential when the auth type needs one (see Upstream
     authentication). Failure: 502, reason `upstream-auth`. Connect to the upstream
     `host:port` (without a port in the URL: 80 for `http://`, 443 for `https://`).
     Failure: 502, reason `upstream-unreachable`. For `https://`, do the TLS handshake
     (see Upstream TLS). Failure: 502, reason `upstream-tls`. Then send exactly
     `CONNECT <host>:<port> HTTP/1.1\r\nHost: <host>:<port>\r\n`, then
     `Proxy-Authorization: <credential>\r\n` when there is a credential, then `\r\n`,
     and read the response head under the rules of step 2. The second part of its first
     line must be three characters starting with `2`. If it is `407`: 502, reason
     `upstream-auth`. Anything else: 502, reason `upstream-refused`.
9. **Carry.**
   - Tunnel: the gateway answers `HTTP/1.1 200 Connection established\r\n\r\n`.
   - Forward: the gateway answers nothing itself. It sends the target a new head:
     `<method> <path> <version>\r\n`, then `Host: <host>\r\n` (`<host>:<port>` when the
     port is not 80), then the client's header lines in their order and unchanged,
     except those named `Host`, `Connection`, `Proxy-Connection`, `Proxy-Authorization`
     or `Keep-Alive` (ASCII letters compared without case), then
     `Connection: close\r\n\r\n`.
   - Then, for both, the gateway copies bytes both ways. Bytes that arrived after the
     request head go to the target; bytes that arrived after the upstream's response
     head go to the client. When one direction ends, by end of stream or by error, the
     gateway stops writing to the other side (half-close) and keeps copying the other
     direction until it ends too.
   - Idle timeout: when no byte has arrived from the client or from the target for the
     idle timeout, counted from the start of the copying and then from the last byte
     that arrived from either side, the gateway closes both connections. Bytes in one
     direction keep the whole tunnel open, also after the other direction has ended.

A forward carries one request per connection, and the policy for it is the same as for a
tunnel: only host and port decide. The gateway does not read the request body or the
answer, so whatever follows the head reaches the same host and port and nothing else. A
`viaProxy` host accepts port 443 only, so a forward to one is normally refused by `port`.

## Upstream authentication

The gateway holds no secret and links no Kerberos or keychain library. For the auth types
`kerberos` and `basic-from-keychain` it runs the helper once for every connection to the
upstream proxy:

```text
<helper> <auth type> <upstream host>:<port>
```

with no input, the gateway's environment, and its error output passed through. The helper
must exit with 0 within 10 seconds and print the credential: one line, with or without a
final line feed, of 1 to 16384 bytes from 0x20 to 0x7E. It must start with `Negotiate `
for `kerberos` and with `Basic ` for `basic-from-keychain`, and something must follow.
Anything else is a failure, and nothing is sent to the upstream proxy.

The credential is sent with the first request (no 407 round trip) and is never logged.
With auth type `none` the helper is not run, even when the flag is given. The repository
has helpers for both types in `gateway/helpers`.

## Upstream TLS

With an `https://` identity proxy everything the gateway sends to it, from the `CONNECT`
on, goes through TLS 1.2 or newer. The proxy's certificate must chain to a certificate in
`--upstream-ca` and be valid for the proxy's host name; the system trust store is not
used. With auth type `mtls` the gateway offers the certificate chain of `--upstream-cert`
with the key of `--upstream-key`; with any other auth type it offers none, even when the
flags are given. The handshake has 10 seconds.

`upstream-tls` means the handshake did not complete. A proxy that turns the client
certificate down after the handshake (TLS 1.3 allows that) shows as `upstream-refused`.
An `https://` proxy can be combined with `kerberos` or `basic-from-keychain`.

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
{"time":"...","event":"listening","address":"192.168.64.1:3128","policy":"company-baseline","upstream":"idproxy.example-company.com:8080"}
{"time":"...","event":"connect","id":1,"client":"192.168.64.2","method":"CONNECT","host":"claude.ai","port":443,"decision":"allow","route":"proxy","reason":"ok"}
{"time":"...","event":"close","id":1,"bytesUp":517,"bytesDown":4096,"reason":"end"}
```

- `listening` is the first line. `address` is the bound address with the real port;
  `upstream` is the upstream `host:port`, or the empty string.
- `connect` is written once per accepted connection, when its outcome is known: for a
  tunnel or forward, after the target (and the upstream proxy) accepted and before
  anything is sent on.
  `id` counts accepted connections from 1.
  - `decision` is `allow` (reason `ok`), `deny` (reasons `client`, `timeout`,
    `bad-request`, `method`, `host`, `port`) or `error` (reasons `connect-failed`,
    `upstream-auth`, `upstream-unreachable`, `upstream-tls`, `upstream-refused`).
  - `method` is the request method once step 4 has passed; before that it is `""`.
  - `host` and `port` are the lower-cased host and the port once step 5 has passed;
    before that they are `""` and `0`.
  - `route` is `proxy` or `direct` once step 7 has passed, else `""`.
- `close` is written when a tunnel or forward has ended in both directions. `reason` is
  `idle` when the idle timeout ended it and `end` otherwise. `bytesUp`
  counts bytes written to the target and `bytesDown` bytes written to the client. The
  request head, the head the gateway sends to the target, the upstream proxy's response
  head and the 200 answer are not counted; a forwarded answer is counted whole.
- Everything except `time` and the port in `address` is compared by the conformance
  suite (`conformance/gw`).
