//! The gateway of spec/gw.md.

use crate::cli::{
    date_of, evaluate, report, valid_cidr, valid_ipv4, Options, Stop, EXIT_INTERNAL, EXIT_IO,
    EXIT_OK, EXIT_USAGE,
};
use crate::policy::{valid_date, Checker, Direct};
use crate::render::GATEWAY_PORT;
use crate::value::quote_json;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EXIT_GATEWAY: i32 = 6;
const MAX_HEAD: usize = 8192;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const USAGE: &str = "usage:
  devfence gw --listen <ipv4>[:<port>] [--allow-from <cidr>] [--connect-to <host>:<port>=<ipv4>:<port>]...
              [--head-timeout <seconds>] [--idle-timeout <seconds>] [--upstream-auth-helper <path>] [--upstream-ca <pem>]
              [--upstream-cert <pem> --upstream-key <pem>] [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
              (--trusted-keys <file> | --no-verify-signature) <file>
";

struct GwOptions {
    policy: Options,
    listen: String,
    allow_from: Option<(u32, u32)>,
    connect_to: BTreeMap<String, String>,
    head_timeout: Duration,
    idle_timeout: Duration,
    fixed_now: bool,
    helper: String,
    upstream_ca: String,
    upstream_cert: String,
    upstream_key: String,
}

/// 1 to 5 digits without a leading zero; zero itself only when allowed.
pub(crate) fn parse_port(s: &str, zero_ok: bool) -> Option<u16> {
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if s == "0" {
        return zero_ok.then_some(0);
    }
    if s.starts_with('0') {
        return None;
    }
    s.parse::<u16>().ok()
}

pub(crate) fn valid_gateway_host(s: &str) -> bool {
    (1..=253).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn ipv4_bits(s: &str) -> u32 {
    s.parse::<Ipv4Addr>().map(u32::from).unwrap_or(0)
}

fn parse_args(args: &[String]) -> Result<GwOptions, String> {
    let mut o = Options {
        command: "gw".into(),
        format: "text".into(),
        ..Default::default()
    };
    let mut connect_to = BTreeMap::new();
    let (mut listen, mut allow_from, mut head_timeout, mut helper) =
        (String::new(), String::new(), String::new(), String::new());
    let (mut upstream_ca, mut upstream_cert, mut upstream_key) =
        (String::new(), String::new(), String::new());
    let mut idle_timeout = String::new();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--no-verify-signature" => o.no_verify = true,
            "--connect-to"
            | "--policy-dir"
            | "--now"
            | "--format"
            | "--listen"
            | "--allow-from"
            | "--head-timeout"
            | "--idle-timeout"
            | "--upstream-auth-helper"
            | "--upstream-ca"
            | "--upstream-cert"
            | "--upstream-key"
            | "--min-serials"
            | "--trusted-keys" => {
                if i + 1 >= args.len() {
                    return Err(format!("{a} needs a value"));
                }
                i += 1;
                let value = args[i].clone();
                if a == "--connect-to" {
                    let bad = || "--connect-to must be <host>:<port>=<ipv4>:<port>".to_string();
                    let (from, to) = value.split_once('=').ok_or_else(bad)?;
                    let (host, port) = from.rsplit_once(':').ok_or_else(bad)?;
                    let (ip, to_port) = to.rsplit_once(':').ok_or_else(bad)?;
                    if !valid_gateway_host(host)
                        || host != host.to_ascii_lowercase()
                        || parse_port(port, false).is_none()
                        || !valid_ipv4(ip)
                        || parse_port(to_port, false).is_none()
                    {
                        return Err(bad());
                    }
                    if connect_to.contains_key(from) {
                        return Err(format!("--connect-to given twice for {from}"));
                    }
                    connect_to.insert(from.to_string(), to.to_string());
                } else {
                    if !o.given.insert(a.to_string()) {
                        return Err(format!("{a} given twice"));
                    }
                    match a {
                        "--policy-dir" => o.policy_dir = value,
                        "--trusted-keys" => o.trusted_keys = value,
                        "--min-serials" => o.min_serials = value,
                        "--now" => o.now = value,
                        "--format" => o.format = value,
                        "--listen" => listen = value,
                        "--allow-from" => allow_from = value,
                        "--upstream-auth-helper" => helper = value,
                        "--upstream-ca" => upstream_ca = value,
                        "--upstream-cert" => upstream_cert = value,
                        "--upstream-key" => upstream_key = value,
                        "--idle-timeout" => idle_timeout = value,
                        _ => head_timeout = value,
                    }
                }
            }
            _ if a.starts_with('-') => return Err(format!("unknown flag {a}")),
            _ => positional.push(a.to_string()),
        }
        i += 1;
    }
    if positional.len() != 1 {
        return Err("exactly one policy file is needed".into());
    }
    o.file = positional.remove(0);
    if o.format != "text" && o.format != "json" {
        return Err("--format must be text or json".into());
    }
    if o.given.contains("--now") && !valid_date(&o.now) {
        return Err("--now must be a date, YYYY-MM-DD".into());
    }
    if o.given.contains("--trusted-keys") == o.no_verify {
        return Err("exactly one of --trusted-keys and --no-verify-signature is needed".into());
    }
    if !o.given.contains("--listen") {
        return Err("--listen is needed".into());
    }
    let default_port = GATEWAY_PORT.to_string();
    let (ip, port) = listen
        .split_once(':')
        .unwrap_or((listen.as_str(), default_port.as_str()));
    if parse_port(port, true).is_none() || !valid_ipv4(ip) {
        return Err("--listen must be <ipv4>[:<port>]".into());
    }
    let listen = format!("{ip}:{port}");
    let mut network = None;
    if o.given.contains("--allow-from") {
        if !valid_cidr(&allow_from) {
            return Err("--allow-from must be a network, <ipv4>/<bits>".into());
        }
        let (ip, bits) = allow_from.split_once('/').unwrap_or((&allow_from, "32"));
        let bits: u32 = bits.parse().unwrap_or(32);
        let mask = if bits == 0 {
            0
        } else {
            u32::MAX << (32 - bits)
        };
        network = Some((ipv4_bits(ip) & mask, mask));
    }
    let mut timeout = Duration::from_secs(10);
    if o.given.contains("--head-timeout") {
        match parse_port(&head_timeout, false) {
            Some(n) if n <= 300 => timeout = Duration::from_secs(u64::from(n)),
            _ => return Err("--head-timeout must be 1 to 300 seconds".into()),
        }
    }
    let mut idle = Duration::from_secs(900);
    if o.given.contains("--idle-timeout") {
        match parse_port(&idle_timeout, false) {
            Some(n) => idle = Duration::from_secs(u64::from(n)),
            None => return Err("--idle-timeout must be 1 to 65535 seconds".into()),
        }
    }
    for (flag, value) in [
        ("--upstream-auth-helper", &helper),
        ("--upstream-ca", &upstream_ca),
        ("--upstream-cert", &upstream_cert),
        ("--upstream-key", &upstream_key),
    ] {
        if o.given.contains(flag) && !value.starts_with('/') {
            return Err(format!("{flag} must be an absolute path"));
        }
    }
    if o.given.contains("--upstream-cert") != o.given.contains("--upstream-key") {
        return Err("--upstream-cert and --upstream-key go together".into());
    }
    if !o.given.contains("--policy-dir") {
        o.policy_dir = match Path::new(&o.file).parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
            _ => ".".into(),
        };
    }
    let fixed_now = o.given.contains("--now");
    if !fixed_now {
        o.now = date_of(now_secs());
    }
    Ok(GwOptions {
        policy: o,
        listen,
        allow_from: network,
        connect_to,
        head_timeout: timeout,
        idle_timeout: idle,
        fixed_now,
        helper,
        upstream_ca,
        upstream_cert,
        upstream_key,
    })
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

enum Field<'a> {
    Text(&'a str),
    Number(i64),
}

struct Gateway {
    opts: GwOptions,
    via: BTreeSet<String>,
    direct: BTreeMap<String, Direct>,
    upstream: String,
    /// kerberos or basic-from-keychain when the helper is needed, else empty
    auth_type: String,
    /// for an https identity proxy, else nothing
    tls: Option<Arc<ClientConfig>>,
    upstream_host: String,
    out: Mutex<()>,
}

enum HeadError {
    Timeout,
    Bad,
}

/// Reads up to the first blank line. Returns the head and any bytes after it.
/// `socket` is the connection under `stream`; it carries the read timeout.
fn read_head<S: Read>(
    stream: &mut S,
    socket: &TcpStream,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>), HeadError> {
    let deadline = Instant::now() + timeout;
    let mut buf: Vec<u8> = Vec::with_capacity(MAX_HEAD);
    let result = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            break Ok((buf, rest));
        }
        if buf.len() == MAX_HEAD {
            break Err(HeadError::Bad);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || socket.set_read_timeout(Some(remaining)).is_err() {
            break Err(HeadError::Timeout);
        }
        let mut chunk = [0u8; MAX_HEAD];
        match stream.read(&mut chunk[..MAX_HEAD - buf.len()]) {
            Ok(0) => break Err(HeadError::Bad),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                break Err(HeadError::Timeout)
            }
            Err(_) => break Err(HeadError::Bad),
        }
    };
    let _ = socket.set_read_timeout(None);
    result
}

/// The parts of the request line, or nothing when it holds a byte outside 0x20 to 0x7E.
fn first_line(head: &[u8]) -> Vec<String> {
    let end = head
        .windows(2)
        .position(|w| w == b"\r\n")
        .unwrap_or(head.len());
    let line = &head[..end];
    if line.iter().any(|b| !(0x20..=0x7e).contains(b)) {
        return Vec::new();
    }
    String::from_utf8_lossy(line)
        .split(' ')
        .map(str::to_string)
        .collect()
}

const FORWARD_METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
const DROPPED_HEADERS: [&str; 5] = [
    "host",
    "connection",
    "proxy-connection",
    "proxy-authorization",
    "keep-alive",
];

/// What is known about a connection so far, for its log line.
#[derive(Default)]
struct Seen {
    method: String,
    host: String,
    port: i64,
    route: &'static str,
}

/// Builds the head sent to the target of a forward. None when a header line is malformed.
fn forward_head(head: &[u8], request_line: &str, host_header: &str) -> Option<Vec<u8>> {
    let mut out = format!("{request_line}\r\nHost: {host_header}\r\n").into_bytes();
    let mut rest = &head[..head.len() - 4];
    let mut first = true;
    loop {
        let end = rest.windows(2).position(|w| w == b"\r\n");
        let line = &rest[..end.unwrap_or(rest.len())];
        if !first {
            let colon = line.iter().position(|b| *b == b':')?;
            if colon < 1 || line.iter().any(|b| *b == b'\r' || *b == b'\n') {
                return None;
            }
            let name = line[..colon].to_ascii_lowercase();
            if !DROPPED_HEADERS.iter().any(|d| d.as_bytes() == name) {
                out.extend_from_slice(line);
                out.extend_from_slice(b"\r\n");
            }
        }
        first = false;
        match end {
            Some(i) => rest = &rest[i + 2..],
            None => break,
        }
    }
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    Some(out)
}

const HELPER_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CREDENTIAL: usize = 16384;

/// Checks a helper's output and returns the credential.
fn valid_credential(out: &[u8], auth_type: &str) -> Option<String> {
    let prefix = if auth_type == "kerberos" {
        "Negotiate "
    } else {
        "Basic "
    };
    let out = out.strip_suffix(b"\n").unwrap_or(out);
    let fits = out.len() > prefix.len()
        && out.len() <= MAX_CREDENTIAL
        && out.starts_with(prefix.as_bytes())
        && out.iter().all(|b| (0x20..=0x7e).contains(b));
    fits.then(|| String::from_utf8_lossy(out).into_owned())
}

fn status_text(status: u16) -> &'static str {
    match status {
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        _ => "Bad Gateway",
    }
}

/// When the last byte arrived on a tunnel or forward, for the idle timeout.
struct Idle {
    start: Instant,
    last_ms: AtomicU64,
    fired: AtomicBool,
}

impl Idle {
    fn touch(&self) {
        let ms = self.start.elapsed().as_millis() as u64;
        self.last_ms.store(ms, Ordering::Relaxed);
    }
}

/// Starts the idle watch: when neither side has sent a byte for `timeout`, both
/// connections are shut down, which ends the copies. It stops when the sender is dropped.
fn watch_idle(
    idle: &Arc<Idle>,
    timeout: Duration,
    client: &TcpStream,
    server: &TcpStream,
) -> Option<mpsc::Sender<()>> {
    let (client, server) = (client.try_clone().ok()?, server.try_clone().ok()?);
    let idle = Arc::clone(idle);
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::spawn(move || loop {
        let last = Duration::from_millis(idle.last_ms.load(Ordering::Relaxed));
        let quiet = idle.start.elapsed().saturating_sub(last);
        if quiet >= timeout {
            idle.fired.store(true, Ordering::Relaxed);
            let _ = client.shutdown(Shutdown::Both);
            let _ = server.shutdown(Shutdown::Both);
            return;
        }
        if stopped.recv_timeout(timeout - quiet) != Err(mpsc::RecvTimeoutError::Timeout) {
            return;
        }
    });
    Some(stop)
}

/// Writes `first`, then copies until the source ends. Returns the bytes written.
fn pump(from: &mut TcpStream, to: &mut TcpStream, first: &[u8], idle: &Idle) -> i64 {
    if to.write_all(first).is_err() {
        return 0;
    }
    let mut total = first.len() as i64;
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return total,
            Ok(n) => {
                idle.touch();
                if to.write_all(&chunk[..n]).is_err() {
                    return total;
                }
                total += n as i64;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return total,
        }
    }
}

/// The connection a tunnel or forward goes out on.
enum Server {
    Plain(TcpStream),
    Tls(Box<ClientConnection>, TcpStream),
}

/// Builds the TLS settings for an https identity proxy. None when a file is unusable.
fn upstream_tls(opts: &GwOptions, client_cert: bool) -> Option<Arc<ClientConfig>> {
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(&opts.upstream_ca).ok()? {
        roots.add(cert.ok()?).ok()?;
    }
    if roots.is_empty() {
        return None;
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots);
    let config = if client_cert {
        let chain: Vec<CertificateDer> = CertificateDer::pem_file_iter(&opts.upstream_cert)
            .ok()?
            .collect::<Result<_, _>>()
            .ok()?;
        if chain.is_empty() {
            return None;
        }
        let key = PrivateKeyDer::from_pem_file(&opts.upstream_key).ok()?;
        builder.with_client_auth_cert(chain, key).ok()?
    } else {
        builder.with_no_client_auth()
    };
    Some(Arc::new(config))
}

/// Does the TLS handshake with the identity proxy. None when it does not complete.
fn tls_handshake(
    config: &Arc<ClientConfig>,
    host: &str,
    tcp: &TcpStream,
) -> Option<ClientConnection> {
    let name = ServerName::try_from(host.to_string()).ok()?;
    let mut conn = ClientConnection::new(Arc::clone(config), name).ok()?;
    conn.set_buffer_limit(None);
    tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).ok()?;
    tcp.set_write_timeout(Some(CONNECT_TIMEOUT)).ok()?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut io = tcp;
    while conn.is_handshaking() {
        if Instant::now() >= deadline {
            return None;
        }
        conn.complete_io(&mut io).ok()?;
    }
    tcp.set_read_timeout(None).ok()?;
    tcp.set_write_timeout(None).ok()?;
    Some(conn)
}

/// Copies both ways between two plain connections. Returns bytes up and down.
fn relay_plain(
    mut client: TcpStream,
    mut server: TcpStream,
    first_up: Vec<u8>,
    late: &[u8],
    idle: &Arc<Idle>,
) -> (i64, i64) {
    let (Ok(mut client_read), Ok(mut server_write)) = (client.try_clone(), server.try_clone())
    else {
        return (0, 0);
    };
    let up_idle = Arc::clone(idle);
    let upward = std::thread::spawn(move || {
        let n = pump(&mut client_read, &mut server_write, &first_up, &up_idle);
        let _ = server_write.shutdown(Shutdown::Write);
        n
    });
    let down = pump(&mut server, &mut client, late, idle);
    let _ = client.shutdown(Shutdown::Write);
    (upward.join().unwrap_or(0), down)
}

/// Moves decrypted bytes out of the TLS connection. True when the peer has closed.
fn drain_plaintext(conn: &mut ClientConnection, plain: &mut Vec<u8>) -> bool {
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match conn.reader().read(&mut chunk) {
            Ok(0) => return true,
            Ok(n) => plain.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return false,
            Err(_) => return true,
        }
    }
}

/// Copies both ways between the client and a TLS connection. Returns bytes up and down.
///
/// The TLS state is shared by two threads under a lock that is never held across a
/// blocking call: the upward thread encrypts under the lock and writes to the socket
/// outside it, and is the only writer of the socket; this thread reads the socket
/// outside the lock and decrypts under it.
fn relay_tls(
    mut client: TcpStream,
    conn: ClientConnection,
    tcp: TcpStream,
    first_up: Vec<u8>,
    late: &[u8],
    idle: &Arc<Idle>,
) -> (i64, i64) {
    let (Ok(mut client_read), Ok(mut tcp_write)) = (client.try_clone(), tcp.try_clone()) else {
        return (0, 0);
    };
    let conn = Arc::new(Mutex::new(conn));
    let shared = Arc::clone(&conn);
    let up_idle = Arc::clone(idle);
    let upward = std::thread::spawn(move || {
        let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
        let mut total = 0i64;
        let mut pending = first_up;
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            let mut wire = Vec::new();
            {
                let mut tls = lock();
                if tls.writer().write_all(&pending).is_err() {
                    break;
                }
                while tls.wants_write() {
                    if tls.write_tls(&mut wire).is_err() {
                        break;
                    }
                }
            }
            if tcp_write.write_all(&wire).is_err() {
                break;
            }
            total += pending.len() as i64;
            pending.clear();
            match client_read.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    up_idle.touch();
                    pending.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let mut wire = Vec::new();
        {
            let mut tls = lock();
            tls.send_close_notify();
            while tls.wants_write() {
                if tls.write_tls(&mut wire).is_err() {
                    break;
                }
            }
        }
        let _ = tcp_write.write_all(&wire);
        let _ = tcp_write.shutdown(Shutdown::Write);
        total
    });
    let lock = || conn.lock().unwrap_or_else(|e| e.into_inner());
    let mut down = 0i64;
    if client.write_all(late).is_ok() {
        down += late.len() as i64;
        let mut cipher = vec![0u8; 16 * 1024];
        let mut plain = Vec::new();
        // bytes may already wait inside the TLS connection from the handshake phase
        let mut closed = drain_plaintext(&mut lock(), &mut plain);
        loop {
            if !plain.is_empty() {
                if client.write_all(&plain).is_err() {
                    break;
                }
                down += plain.len() as i64;
                plain.clear();
            }
            if closed {
                break;
            }
            let n = match (&tcp).read(&mut cipher) {
                Ok(0) => break,
                Ok(n) => {
                    idle.touch();
                    n
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let mut rest = &cipher[..n];
            let mut tls = lock();
            while !rest.is_empty() && !closed {
                match tls.read_tls(&mut rest) {
                    Ok(taken) if taken > 0 && tls.process_new_packets().is_ok() => {
                        closed = drain_plaintext(&mut tls, &mut plain);
                    }
                    _ => closed = true,
                }
            }
        }
    }
    let _ = client.shutdown(Shutdown::Write);
    (upward.join().unwrap_or(0), down)
}

impl Gateway {
    fn log(&self, event: &str, fields: &[(&str, Field)]) {
        let secs = now_secs();
        let day = secs.rem_euclid(86_400);
        let time = format!(
            "{}T{:02}:{:02}:{:02}Z",
            date_of(secs),
            day / 3600,
            day % 3600 / 60,
            day % 60
        );
        let mut line = String::from("{\"time\":");
        quote_json(&mut line, &time);
        line.push_str(",\"event\":");
        quote_json(&mut line, event);
        for (key, value) in fields {
            line.push(',');
            quote_json(&mut line, key);
            line.push(':');
            match value {
                Field::Text(text) => quote_json(&mut line, text),
                Field::Number(n) => line.push_str(&n.to_string()),
            }
        }
        line.push_str("}\n");
        let _guard = self.out.lock();
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(line.as_bytes());
        let _ = stdout.flush();
    }

    fn dial(&self, host_port: &str) -> Option<TcpStream> {
        let address = self
            .opts
            .connect_to
            .get(host_port)
            .map_or(host_port, String::as_str);
        let addresses: Vec<SocketAddr> = address.to_socket_addrs().ok()?.collect();
        addresses
            .iter()
            .find_map(|a| TcpStream::connect_timeout(a, CONNECT_TIMEOUT).ok())
    }

    /// Runs the helper for one upstream connection.
    fn credential(&self) -> Option<String> {
        let mut child = Command::new(&self.opts.helper)
            .arg(&self.auth_type)
            .arg(&self.upstream)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.read_to_end(&mut out);
            let _ = sender.send(out);
        });
        let deadline = Instant::now() + HELPER_TIMEOUT;
        let out = receiver.recv_timeout(HELPER_TIMEOUT).ok();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if out.is_some() && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        if !status?.success() {
            return None;
        }
        valid_credential(&out?, &self.auth_type)
    }

    fn handle(&self, id: i64, mut client: TcpStream) {
        let client_ip = match client.peer_addr() {
            Ok(SocketAddr::V4(a)) => *a.ip(),
            _ => Ipv4Addr::UNSPECIFIED,
        };
        let client_text = client_ip.to_string();
        let finish =
            |client: &mut TcpStream, seen: &Seen, decision: &str, reason: &str, status: u16| {
                self.log(
                    "connect",
                    &[
                        ("id", Field::Number(id)),
                        ("client", Field::Text(&client_text)),
                        ("method", Field::Text(&seen.method)),
                        ("host", Field::Text(&seen.host)),
                        ("port", Field::Number(seen.port)),
                        ("decision", Field::Text(decision)),
                        ("route", Field::Text(seen.route)),
                        ("reason", Field::Text(reason)),
                    ],
                );
                if status != 0 {
                    let _ = client.write_all(
                        format!(
                        "HTTP/1.1 {status} {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        status_text(status)
                    )
                        .as_bytes(),
                    );
                }
            };
        let mut seen = Seen::default();
        if let Some((network, mask)) = self.opts.allow_from {
            if u32::from(client_ip) & mask != network {
                finish(&mut client, &seen, "deny", "client", 0);
                return;
            }
        }
        let (mut head, early) = match read_head(&mut &client, &client, self.opts.head_timeout) {
            Ok(parts) => parts,
            Err(HeadError::Timeout) => {
                finish(&mut client, &seen, "deny", "timeout", 408);
                return;
            }
            Err(HeadError::Bad) => {
                finish(&mut client, &seen, "deny", "bad-request", 400);
                return;
            }
        };
        let parts = first_line(&head);
        if parts.len() != 3
            || parts[0].is_empty()
            || parts[1].is_empty()
            || (parts[2] != "HTTP/1.1" && parts[2] != "HTTP/1.0")
        {
            finish(&mut client, &seen, "deny", "bad-request", 400);
            return;
        }
        let forward = FORWARD_METHODS.contains(&parts[0].as_str());
        if parts[0] != "CONNECT" && !forward {
            finish(&mut client, &seen, "deny", "method", 405);
            return;
        }
        seen.method = parts[0].clone();
        let mut path = String::new();
        let split = if forward {
            parts[1].strip_prefix("http://").map(|rest| {
                let end = rest.find(['/', '?']).unwrap_or(rest.len());
                path = rest[end..].to_string();
                if !path.starts_with('/') {
                    path.insert(0, '/');
                }
                rest[..end].rsplit_once(':').unwrap_or((&rest[..end], "80"))
            })
        } else {
            parts[1].rsplit_once(':')
        };
        let target_parts = split
            .filter(|(h, _)| valid_gateway_host(h))
            .and_then(|(h, p)| Some((h, p, parse_port(p, false)?)));
        let Some((raw_host, raw_port, port_number)) = target_parts else {
            finish(&mut client, &seen, "deny", "bad-request", 400);
            return;
        };
        let host = raw_host.to_ascii_lowercase();
        let port = i64::from(port_number);
        let target = format!("{host}:{raw_port}");
        if forward {
            let request_line = format!("{} {path} {}", seen.method, parts[2]);
            let host_header = if port == 80 { &host } else { &target };
            match forward_head(&head, &request_line, host_header) {
                Some(new_head) => head = new_head,
                None => {
                    finish(&mut client, &seen, "deny", "bad-request", 400);
                    return;
                }
            }
        }
        seen.host = host.clone();
        seen.port = port;
        if self.via.contains(&host) {
            if port != 443 {
                finish(&mut client, &seen, "deny", "port", 403);
                return;
            }
            seen.route = if self.upstream.is_empty() {
                "direct"
            } else {
                "proxy"
            };
        } else if let Some(entry) = self.direct.get(&host) {
            let today = if self.opts.fixed_now {
                self.opts.policy.now.clone()
            } else {
                date_of(now_secs())
            };
            if entry.expires < today {
                finish(&mut client, &seen, "deny", "host", 403);
                return;
            }
            if !entry.ports.contains(&port) {
                finish(&mut client, &seen, "deny", "port", 403);
                return;
            }
            seen.route = "direct";
        } else {
            finish(&mut client, &seen, "deny", "host", 403);
            return;
        }
        let mut late = Vec::new();
        let server;
        if seen.route == "direct" {
            let Some(stream) = self.dial(&target) else {
                finish(&mut client, &seen, "error", "connect-failed", 502);
                return;
            };
            server = Server::Plain(stream);
        } else {
            let mut auth_line = String::new();
            if !self.auth_type.is_empty() {
                let Some(value) = self.credential() else {
                    finish(&mut client, &seen, "error", "upstream-auth", 502);
                    return;
                };
                auth_line = format!("Proxy-Authorization: {value}\r\n");
            }
            let Some(tcp) = self.dial(&self.upstream) else {
                finish(&mut client, &seen, "error", "upstream-unreachable", 502);
                return;
            };
            let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth_line}\r\n");
            let timeout = self.opts.head_timeout;
            let answer;
            match &self.tls {
                None => {
                    answer = (&tcp)
                        .write_all(request.as_bytes())
                        .ok()
                        .and_then(|()| read_head(&mut &tcp, &tcp, timeout).ok());
                    server = Server::Plain(tcp);
                }
                Some(config) => {
                    let Some(mut conn) = tls_handshake(config, &self.upstream_host, &tcp) else {
                        finish(&mut client, &seen, "error", "upstream-tls", 502);
                        return;
                    };
                    {
                        let mut io = &tcp;
                        let mut stream = rustls::Stream::new(&mut conn, &mut io);
                        answer = stream
                            .write_all(request.as_bytes())
                            .and_then(|()| stream.flush())
                            .ok()
                            .and_then(|()| read_head(&mut stream, &tcp, timeout).ok());
                    }
                    server = Server::Tls(Box::new(conn), tcp);
                }
            }
            let status = answer
                .as_ref()
                .map(|(head, _)| first_line(head))
                .and_then(|parts| parts.get(1).cloned())
                .unwrap_or_default();
            match answer {
                Some((_, rest)) if status.len() == 3 && status.starts_with('2') => late = rest,
                _ => {
                    let reason = if status == "407" {
                        "upstream-auth"
                    } else {
                        "upstream-refused"
                    };
                    finish(&mut client, &seen, "error", reason, 502);
                    return;
                }
            }
        }
        finish(&mut client, &seen, "allow", "ok", 0);
        // A forward sends its new head to the target; a tunnel answers the client.
        let (mut up, mut down) = (0, 0);
        let head_length = if forward { head.len() as i64 } else { 0 };
        let first_up = if forward {
            head.extend_from_slice(&early);
            head
        } else {
            early
        };
        let started = forward
            || client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .is_ok();
        let idle = Arc::new(Idle {
            start: Instant::now(),
            last_ms: AtomicU64::new(0),
            fired: AtomicBool::new(false),
        });
        if started {
            let timeout = self.opts.idle_timeout;
            (up, down) = match server {
                Server::Plain(tcp) => {
                    let _watch = watch_idle(&idle, timeout, &client, &tcp);
                    relay_plain(client, tcp, first_up, &late, &idle)
                }
                Server::Tls(conn, tcp) => {
                    let _watch = watch_idle(&idle, timeout, &client, &tcp);
                    relay_tls(client, *conn, tcp, first_up, &late, &idle)
                }
            };
            up = (up - head_length).max(0);
        }
        let reason = if idle.fired.load(Ordering::Relaxed) {
            "idle"
        } else {
            "end"
        };
        self.log(
            "close",
            &[
                ("id", Field::Number(id)),
                ("bytesUp", Field::Number(up)),
                ("bytesDown", Field::Number(down)),
                ("reason", Field::Text(reason)),
            ],
        );
    }
}

/// Runs `devfence gw` and returns the exit code. It only returns on failure.
pub fn main(args: &[String]) -> i32 {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(message) => {
            eprint!("devfence: {message}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let mut c = Checker::default();
    let eff = match evaluate(&mut c, &opts.policy) {
        Ok(eff) => eff,
        Err(Stop::Unreadable) => {
            eprintln!("devfence: cannot read {}", opts.policy.file);
            return EXIT_IO;
        }
        Err(Stop::Internal(message)) => {
            eprintln!("devfence: internal error: {message}");
            return EXIT_INTERNAL;
        }
    };
    let mut stderr = String::new();
    let code = report(&mut c, &opts.policy.format, &mut stderr);
    eprint!("{stderr}");
    let Some(eff) = eff.filter(|_| code == EXIT_OK) else {
        return code;
    };
    let mut upstream = String::new();
    let mut upstream_host = String::new();
    let mut auth_type = String::new();
    let mut tls = None;
    if eff.has_proxy {
        let (rest, secure) = match eff.proxy_url.strip_prefix("https://") {
            Some(rest) => (rest, true),
            None => (eff.proxy_url.trim_start_matches("http://"), false),
        };
        upstream = rest.to_string();
        match rest.split_once(':') {
            Some((host, _)) => upstream_host = host.to_string(),
            None => {
                upstream_host = rest.to_string();
                upstream.push_str(if secure { ":443" } else { ":80" });
            }
        }
        let mtls = eff.auth_type == "mtls";
        if mtls && (!secure || opts.upstream_cert.is_empty()) {
            eprintln!("devfence: auth type mtls needs an https identity proxy, --upstream-cert and --upstream-key");
            return EXIT_GATEWAY;
        }
        if secure {
            if opts.upstream_ca.is_empty() {
                eprintln!("devfence: an https identity proxy needs --upstream-ca");
                return EXIT_GATEWAY;
            }
            tls = upstream_tls(&opts, mtls);
            if tls.is_none() {
                eprintln!("devfence: cannot set up TLS to the identity proxy: a certificate or key file is unusable");
                return EXIT_GATEWAY;
            }
        }
        if eff.auth_type == "kerberos" || eff.auth_type == "basic-from-keychain" {
            let is_file = std::fs::metadata(&opts.helper).is_ok_and(|m| m.is_file());
            if opts.helper.is_empty() || !is_file {
                eprintln!(
                    "devfence: auth type {} needs --upstream-auth-helper naming a file",
                    eff.auth_type
                );
                return EXIT_GATEWAY;
            }
            auth_type = eff.auth_type.clone();
        }
    }
    let listener = match TcpListener::bind(&opts.listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("devfence: cannot listen on {}: {e}", opts.listen);
            return EXIT_GATEWAY;
        }
    };
    let address = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let gateway = Arc::new(Gateway {
        opts,
        via: eff.via.iter().cloned().collect(),
        direct: eff
            .direct
            .iter()
            .map(|d| (d.host.clone(), d.clone()))
            .collect(),
        upstream,
        auth_type,
        tls,
        upstream_host,
        out: Mutex::new(()),
    });
    gateway.log(
        "listening",
        &[
            ("address", Field::Text(&address)),
            ("policy", Field::Text(&eff.name)),
            ("upstream", Field::Text(&gateway.upstream)),
        ],
    );
    let mut id = 0;
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                id += 1;
                let gateway = Arc::clone(&gateway);
                std::thread::spawn(move || gateway.handle(id, stream));
            }
            Err(e) => {
                eprintln!("devfence: accept: {e}");
                return EXIT_INTERNAL;
            }
        }
    }
    EXIT_INTERNAL
}
