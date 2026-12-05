//! The gateway of spec/gw.md.

use crate::cli::{
    date_of, evaluate, report, valid_cidr, valid_ipv4, Options, Stop, EXIT_INTERNAL, EXIT_IO,
    EXIT_OK, EXIT_USAGE,
};
use crate::policy::{valid_date, Checker, Direct};
use crate::render::GATEWAY_PORT;
use crate::value::quote_json;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EXIT_GATEWAY: i32 = 6;
const MAX_HEAD: usize = 8192;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const USAGE: &str = "usage:
  devfence gw --listen <ipv4>[:<port>] [--allow-from <cidr>] [--connect-to <host>:<port>=<ipv4>:<port>]...
              [--head-timeout <seconds>] [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
              [--no-verify-signature] <file>
";

struct GwOptions {
    policy: Options,
    listen: String,
    allow_from: Option<(u32, u32)>,
    connect_to: BTreeMap<String, String>,
    head_timeout: Duration,
    fixed_now: bool,
}

/// 1 to 5 digits without a leading zero; zero itself only when allowed.
fn parse_port(s: &str, zero_ok: bool) -> Option<u16> {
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

fn valid_gateway_host(s: &str) -> bool {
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
    let (mut listen, mut allow_from, mut head_timeout) =
        (String::new(), String::new(), String::new());
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--no-verify-signature" => o.no_verify = true,
            "--connect-to" | "--policy-dir" | "--now" | "--format" | "--listen"
            | "--allow-from" | "--head-timeout" => {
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
                        "--now" => o.now = value,
                        "--format" => o.format = value,
                        "--listen" => listen = value,
                        "--allow-from" => allow_from = value,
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
        fixed_now,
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
    out: Mutex<()>,
}

enum HeadError {
    Timeout,
    Bad,
}

/// Reads up to the first blank line. Returns the head and any bytes after it.
fn read_head(stream: &mut TcpStream, timeout: Duration) -> Result<(Vec<u8>, Vec<u8>), HeadError> {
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
        if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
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
    let _ = stream.set_read_timeout(None);
    result
}

fn first_line(head: &[u8]) -> Vec<String> {
    let end = head
        .windows(2)
        .position(|w| w == b"\r\n")
        .unwrap_or(head.len());
    String::from_utf8_lossy(&head[..end])
        .split(' ')
        .map(str::to_string)
        .collect()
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

/// Writes `first`, then copies until the source ends. Returns the bytes written.
fn pump(from: &mut TcpStream, to: &mut TcpStream, first: &[u8]) -> i64 {
    if to.write_all(first).is_err() {
        return 0;
    }
    let mut total = first.len() as i64;
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return total,
            Ok(n) => {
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

    fn handle(&self, id: i64, mut client: TcpStream) {
        let client_ip = match client.peer_addr() {
            Ok(SocketAddr::V4(a)) => *a.ip(),
            _ => Ipv4Addr::UNSPECIFIED,
        };
        let client_text = client_ip.to_string();
        let finish = |client: &mut TcpStream,
                      host: &str,
                      port: i64,
                      route: &str,
                      decision: &str,
                      reason: &str,
                      status: u16| {
            self.log(
                "connect",
                &[
                    ("id", Field::Number(id)),
                    ("client", Field::Text(&client_text)),
                    ("host", Field::Text(host)),
                    ("port", Field::Number(port)),
                    ("decision", Field::Text(decision)),
                    ("route", Field::Text(route)),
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
        if let Some((network, mask)) = self.opts.allow_from {
            if u32::from(client_ip) & mask != network {
                finish(&mut client, "", 0, "", "deny", "client", 0);
                return;
            }
        }
        let (head, early) = match read_head(&mut client, self.opts.head_timeout) {
            Ok(parts) => parts,
            Err(HeadError::Timeout) => {
                finish(&mut client, "", 0, "", "deny", "timeout", 408);
                return;
            }
            Err(HeadError::Bad) => {
                finish(&mut client, "", 0, "", "deny", "bad-request", 400);
                return;
            }
        };
        let parts = first_line(&head);
        if parts.len() != 3
            || parts[0].is_empty()
            || parts[1].is_empty()
            || (parts[2] != "HTTP/1.1" && parts[2] != "HTTP/1.0")
        {
            finish(&mut client, "", 0, "", "deny", "bad-request", 400);
            return;
        }
        if parts[0] != "CONNECT" {
            finish(&mut client, "", 0, "", "deny", "method", 405);
            return;
        }
        let target_parts = parts[1]
            .rsplit_once(':')
            .filter(|(h, _)| valid_gateway_host(h))
            .and_then(|(h, p)| Some((h, p, parse_port(p, false)?)));
        let Some((raw_host, raw_port, port_number)) = target_parts else {
            finish(&mut client, "", 0, "", "deny", "bad-request", 400);
            return;
        };
        let host = raw_host.to_ascii_lowercase();
        let port = i64::from(port_number);
        let target = format!("{host}:{raw_port}");
        let route;
        if self.via.contains(&host) {
            if port != 443 {
                finish(&mut client, &host, port, "", "deny", "port", 403);
                return;
            }
            route = if self.upstream.is_empty() {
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
                finish(&mut client, &host, port, "", "deny", "host", 403);
                return;
            }
            if !entry.ports.contains(&port) {
                finish(&mut client, &host, port, "", "deny", "port", 403);
                return;
            }
            route = "direct";
        } else {
            finish(&mut client, &host, port, "", "deny", "host", 403);
            return;
        }
        let mut late = Vec::new();
        let mut server;
        if route == "direct" {
            let Some(stream) = self.dial(&target) else {
                finish(
                    &mut client,
                    &host,
                    port,
                    route,
                    "error",
                    "connect-failed",
                    502,
                );
                return;
            };
            server = stream;
        } else {
            let Some(stream) = self.dial(&self.upstream) else {
                let reason = "upstream-unreachable";
                finish(&mut client, &host, port, route, "error", reason, 502);
                return;
            };
            server = stream;
            let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
            let answer = server
                .write_all(request.as_bytes())
                .ok()
                .and_then(|()| read_head(&mut server, self.opts.head_timeout).ok());
            let accepted = answer.and_then(|(head, rest)| {
                let status = first_line(&head);
                (status.len() >= 2 && status[1].len() == 3 && status[1].starts_with('2'))
                    .then_some(rest)
            });
            match accepted {
                Some(rest) => late = rest,
                None => {
                    let reason = "upstream-refused";
                    finish(&mut client, &host, port, route, "error", reason, 502);
                    return;
                }
            }
        }
        finish(&mut client, &host, port, route, "allow", "ok", 0);
        let (mut up, mut down) = (0, 0);
        let clones = (client.try_clone(), server.try_clone());
        if let (Ok(mut client_read), Ok(mut server_write)) = clones {
            if client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .is_ok()
            {
                let upward = std::thread::spawn(move || {
                    let n = pump(&mut client_read, &mut server_write, &early);
                    let _ = server_write.shutdown(Shutdown::Write);
                    n
                });
                down = pump(&mut server, &mut client, &late);
                let _ = client.shutdown(Shutdown::Write);
                up = upward.join().unwrap_or(0);
            }
        }
        self.log(
            "close",
            &[
                ("id", Field::Number(id)),
                ("bytesUp", Field::Number(up)),
                ("bytesDown", Field::Number(down)),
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
    if eff.has_proxy {
        match eff.proxy_url.strip_prefix("http://") {
            Some(rest) if eff.auth_type == "none" => {
                upstream = rest.to_string();
                if !upstream.contains(':') {
                    upstream.push_str(":80");
                }
            }
            _ => {
                eprintln!(
                    "devfence: the identity proxy needs {} with auth type {}, which is not supported yet",
                    eff.proxy_url.split(':').next().unwrap_or(""),
                    eff.auth_type
                );
                return EXIT_GATEWAY;
            }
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
