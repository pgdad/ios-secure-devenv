//! The guest self-test, as in spec/doctor.md.

use crate::cli::{
    evaluate, report, today, valid_home, valid_ipv4, Options, Stop, EXIT_INTERNAL, EXIT_IO,
    EXIT_OK, EXIT_USAGE,
};
use crate::gw::{parse_port, valid_gateway_host};
use crate::policy::{valid_date, Checker, Effective};
use crate::render::{effective_hosts, render_claude, render_nono};
use crate::value::{canonical_json, object, s, Value};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

const EXIT_DOCTOR: i32 = 9;

const USAGE: &str = "usage:
  devfence doctor [--gateway <host>:<port>] [--profile-dir <dir>] [--managed-settings <file>]
                  [--direct-probe <ipv4>:<port>] [--dns-probe <ipv4>:<port>] [--timeout <seconds>] [--sandboxed]
                  [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                  (--trusted-keys <file> | --no-verify-signature) <file>
";

struct DoctorOptions {
    policy: Options,
    gateway: String,
    profile_dir: String,
    settings: String,
    direct_probe: String,
    dns_probe: String,
    timeout: Duration,
    sandboxed: bool,
    /// The gateway's IPv4 addresses, looked up once.
    addresses: Vec<SocketAddr>,
}

/// Checks <host>:<port>; with ip_only the host must be an IPv4 address.
fn valid_host_port(text: &str, ip_only: bool) -> bool {
    let Some((host, port)) = text.rsplit_once(':') else {
        return false;
    };
    if parse_port(port, false).is_none() {
        return false;
    }
    if ip_only {
        valid_ipv4(host)
    } else {
        valid_gateway_host(host)
    }
}

fn parse_args(args: &[String]) -> Result<DoctorOptions, String> {
    let mut d = DoctorOptions {
        policy: Options {
            command: "doctor".into(),
            format: "text".into(),
            ..Default::default()
        },
        gateway: "gateway.devfence:3128".into(),
        profile_dir: "/Library/DevFence/profiles".into(),
        settings: "/Library/Application Support/ClaudeCode/managed-settings.json".into(),
        direct_probe: "1.1.1.1:443".into(),
        dns_probe: "1.1.1.1:53".into(),
        timeout: Duration::from_secs(3),
        sandboxed: false,
        addresses: Vec::new(),
    };
    let mut timeout = "3".to_string();
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--no-verify-signature" => d.policy.no_verify = true,
            "--sandboxed" => d.sandboxed = true,
            "--gateway" | "--profile-dir" | "--managed-settings" | "--direct-probe"
            | "--dns-probe" | "--timeout" | "--policy-dir" | "--now" | "--format"
            | "--min-serials" | "--trusted-keys" => {
                if i + 1 >= args.len() {
                    return Err(format!("{a} needs a value"));
                }
                if !d.policy.given.insert(a.to_string()) {
                    return Err(format!("{a} given twice"));
                }
                i += 1;
                let value = args[i].clone();
                match a {
                    "--gateway" => d.gateway = value,
                    "--profile-dir" => d.profile_dir = value,
                    "--managed-settings" => d.settings = value,
                    "--direct-probe" => d.direct_probe = value,
                    "--dns-probe" => d.dns_probe = value,
                    "--timeout" => timeout = value,
                    "--policy-dir" => d.policy.policy_dir = value,
                    "--now" => d.policy.now = value,
                    "--format" => d.policy.format = value,
                    "--min-serials" => d.policy.min_serials = value,
                    _ => d.policy.trusted_keys = value,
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
    if !valid_host_port(&d.gateway, false) {
        return Err("--gateway must be <host>:<port>".into());
    }
    if !valid_host_port(&d.direct_probe, true) || !valid_host_port(&d.dns_probe, true) {
        return Err("--direct-probe and --dns-probe must be <ipv4>:<port>".into());
    }
    match parse_port(&timeout, false) {
        Some(seconds) if seconds <= 60 => d.timeout = Duration::from_secs(seconds.into()),
        _ => return Err("--timeout must be a whole number from 1 to 60".into()),
    }
    if d.profile_dir.is_empty() || d.settings.is_empty() {
        return Err("--profile-dir and --managed-settings need a value".into());
    }
    let o = &mut d.policy;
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
    if !o.given.contains("--policy-dir") {
        o.policy_dir = match Path::new(&o.file).parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
            _ => ".".into(),
        };
    }
    if !o.given.contains("--now") {
        o.now = today();
    }
    Ok(d)
}

/// Why the file does not match the wanted bytes, if it does not.
pub(crate) fn mismatch(path: &str, want: &str) -> Option<String> {
    let Some(meta) = std::fs::metadata(path).ok().filter(|m| m.is_file()) else {
        return Some(format!("{path} is missing or not a file"));
    };
    if meta.permissions().mode() & 0o022 != 0 {
        return Some(format!("{path} is writable by group or others"));
    }
    match std::fs::read(path) {
        Ok(data) if data == want.as_bytes() => None,
        _ => Some(format!("{path} differs from the policy")),
    }
}

/// Asks the gateway for a tunnel. Returns the status, 0 for no usable answer and -1
/// when the gateway cannot be reached.
fn connect_probe(gateway: &[SocketAddr], target: &str, timeout: Duration) -> i32 {
    let Some(mut conn) = gateway
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, timeout).ok())
    else {
        return -1;
    };
    let _ = conn.set_read_timeout(Some(timeout));
    let _ = conn.set_write_timeout(Some(timeout));
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    if conn.write_all(request.as_bytes()).is_err() {
        return 0;
    }
    let mut answer = Vec::new();
    let mut chunk = [0u8; 64];
    while answer.len() < 12 {
        match conn.read(&mut chunk) {
            Ok(n) if n > 0 => answer.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    if answer.len() < 12 || (&answer[..9] != b"HTTP/1.1 " && &answer[..9] != b"HTTP/1.0 ") {
        return 0;
    }
    let mut status = 0;
    for c in &answer[9..12] {
        if !c.is_ascii_digit() {
            return 0;
        }
        status = status * 10 + i32::from(c - b'0');
    }
    status
}

/// One query for the A record of example.com.
const DNS_QUERY: &[u8] =
    b"\xdf\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";

fn dns_answered(probe: &str, timeout: Duration) -> bool {
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return false;
    };
    let _ = socket.set_read_timeout(Some(timeout));
    if socket.connect(probe).is_err() || socket.send(DNS_QUERY).is_err() {
        return false;
    }
    socket.recv(&mut [0u8; 512]).is_ok()
}

#[derive(PartialEq)]
pub(crate) enum PathState {
    Absent,
    Denied,
    Readable,
}

pub(crate) fn path_state(path: &str) -> PathState {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return PathState::Absent,
        Err(_) => return PathState::Denied,
    };
    let readable = if meta.is_dir() {
        std::fs::read_dir(path).is_ok_and(|mut entries| !matches!(entries.next(), Some(Err(_))))
    } else {
        std::fs::File::open(path).is_ok_and(|mut f| f.read(&mut [0u8; 1]).is_ok())
    };
    if readable {
        PathState::Readable
    } else {
        PathState::Denied
    }
}

type Verdict = (&'static str, String);

fn verdict(problems: Vec<String>) -> Verdict {
    if problems.is_empty() {
        ("pass", String::new())
    } else {
        ("fail", problems.join("; "))
    }
}

fn probe_all(d: &DoctorOptions, targets: &[String], want_allowed: bool) -> Verdict {
    let mut problems = Vec::new();
    for target in targets {
        let status = connect_probe(&d.addresses, target, d.timeout);
        let allowed = (200..=299).contains(&status);
        if status == -1 {
            problems.push(format!("cannot reach the gateway for {target}"));
        } else if status == 0 {
            problems.push(format!("no usable answer for {target}"));
        } else if allowed != want_allowed {
            problems.push(format!("{target} answered {status}"));
        }
    }
    verdict(problems)
}

fn run_check(id: &str, d: &DoctorOptions, eff: &Effective, home: &str) -> Verdict {
    let bedrock = eff.has_claude && eff.provider == "bedrock";
    match id {
        "profiles" => {
            let mut problems = Vec::new();
            for profile in ["agent", "test"] {
                let path = Path::new(&d.profile_dir)
                    .join(format!("nono-{profile}.json"))
                    .to_string_lossy()
                    .into_owned();
                problems.extend(mismatch(&path, &render_nono(eff, profile, home)));
            }
            verdict(problems)
        }
        "managed-settings" => {
            if !eff.has_claude {
                return ("skip", "the policy has no agents.claude".into());
            }
            verdict(
                mismatch(&d.settings, &render_claude(eff))
                    .into_iter()
                    .collect(),
            )
        }
        "no-subscription" => {
            if !bedrock {
                return ("skip", "the provider is not bedrock".into());
            }
            let mut problems = Vec::new();
            for name in [
                "/.claude/.credentials.json",
                "/.config/devfence/claude-token",
            ] {
                let path = format!("{home}{name}");
                if std::fs::symlink_metadata(&path).is_ok() {
                    problems.push(format!("{path} exists"));
                }
            }
            for name in ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"] {
                if std::env::var_os(name).is_some_and(|v| !v.is_empty()) {
                    problems.push(format!("{name} is set"));
                }
            }
            verdict(problems)
        }
        "gateway-allows" => {
            let mut ports: BTreeMap<&str, i64> = BTreeMap::new();
            for host in &eff.via {
                ports.insert(host, 443);
            }
            for entry in &eff.direct {
                if let Some(lowest) = entry.ports.iter().min() {
                    ports.insert(&entry.host, *lowest);
                }
            }
            if ports.is_empty() {
                return ("skip", "the policy allows no host".into());
            }
            let targets: Vec<String> = effective_hosts(eff)
                .iter()
                .filter_map(|host| {
                    ports
                        .get(host.as_str())
                        .map(|port| format!("{host}:{port}"))
                })
                .collect();
            probe_all(d, &targets, true)
        }
        "gateway-refuses" => {
            let mut targets = vec!["devfence-doctor.invalid:443".to_string()];
            if bedrock {
                for host in ["api.anthropic.com", "claude.ai", "platform.claude.com"] {
                    targets.push(format!("{host}:443"));
                }
            }
            probe_all(d, &targets, false)
        }
        "direct-blocked" => {
            let opened = d
                .direct_probe
                .parse::<SocketAddr>()
                .is_ok_and(|a| TcpStream::connect_timeout(&a, d.timeout).is_ok());
            if opened {
                let probe = &d.direct_probe;
                return ("fail", format!("a direct connection to {probe} opened"));
            }
            ("pass", String::new())
        }
        "dns-blocked" => {
            if dns_answered(&d.dns_probe, d.timeout) {
                let probe = &d.dns_probe;
                return ("fail", format!("a DNS query to {probe} was answered"));
            }
            ("pass", String::new())
        }
        _ => {
            let mut paths: Vec<String> = [
                "~/.aws",
                "~/.config/devfence",
                "~/.ssh",
                "~/Library/Keychains",
            ]
            .iter()
            .map(|p| p.to_string())
            .collect();
            paths.extend(
                eff.agent_rules
                    .iter()
                    .filter(|r| r.access == "none")
                    .map(|r| r.path.clone()),
            );
            paths.sort();
            let mut problems = Vec::new();
            let mut denied = 0;
            for path in paths {
                let path = if path == "~" || path.starts_with("~/") {
                    format!("{home}{}", &path[1..])
                } else {
                    path
                };
                match path_state(&path) {
                    PathState::Readable => problems.push(format!("{path} can be read")),
                    PathState::Denied => denied += 1,
                    PathState::Absent => {}
                }
            }
            if problems.is_empty() && denied == 0 {
                return ("skip", "no denied path exists".into());
            }
            verdict(problems)
        }
    }
}

/// Runs `devfence doctor` and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    let mut d = match parse_args(args) {
        Ok(d) => d,
        Err(message) => {
            eprint!("devfence: {message}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let mut c = Checker::default();
    let eff = match evaluate(&mut c, &d.policy) {
        Ok(eff) => eff,
        Err(Stop::Unreadable) => {
            eprintln!("devfence: cannot read {}", d.policy.file);
            return EXIT_IO;
        }
        Err(Stop::Internal(message)) => {
            eprintln!("devfence: internal error: {message}");
            return EXIT_INTERNAL;
        }
    };
    let mut stderr = String::new();
    let code = report(&mut c, &d.policy.format, &mut stderr);
    eprint!("{stderr}");
    let Some(eff) = eff.filter(|_| code == EXIT_OK) else {
        return code;
    };
    let home = std::env::var("HOME").unwrap_or_default();
    if !valid_home(&home) {
        eprintln!("devfence: HOME is not set to a usable folder");
        return EXIT_DOCTOR;
    }
    // The lookup is done once and without the timeout: with DNS blocked it can be slow.
    if !d.sandboxed {
        if let Ok(found) = d.gateway.to_socket_addrs() {
            d.addresses = found.filter(SocketAddr::is_ipv4).collect();
        }
    }
    let mut ok = true;
    let mut list = Vec::new();
    for id in [
        "profiles",
        "managed-settings",
        "no-subscription",
        "gateway-allows",
        "gateway-refuses",
        "direct-blocked",
        "dns-blocked",
        "denied-paths",
    ] {
        let (status, detail) = if d.sandboxed == (id == "denied-paths") {
            run_check(id, &d, &eff, &home)
        } else if d.sandboxed {
            ("skip", "not checked inside the sandbox".to_string())
        } else {
            (
                "skip",
                "run with --sandboxed inside devfence run".to_string(),
            )
        };
        ok = ok && status != "fail";
        list.push(object(vec![
            ("detail", s(&detail)),
            ("id", s(id)),
            ("status", s(status)),
        ]));
    }
    print!(
        "{}",
        canonical_json(&object(vec![
            ("checks", Value::Arr(list)),
            ("ok", Value::Bool(ok)),
        ]))
    );
    if ok {
        EXIT_OK
    } else {
        EXIT_DOCTOR
    }
}
