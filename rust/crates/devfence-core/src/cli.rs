//! The command line contract of spec/cli.md.

use crate::policy::{valid_date, Checker, Doc, Effective};
use crate::render;
use crate::schema::schema_failures;
use crate::signature::{
    check_serial, check_signature, load_serials, load_trusted_keys, write_serials,
};
use crate::value::{parse_yaml, quote_json, Value};
use std::collections::BTreeSet;
use std::path::Path;

pub const VERSION: &str = "0.1.0";

pub(crate) const EXIT_OK: i32 = 0;
pub(crate) const EXIT_INTERNAL: i32 = 1;
pub(crate) const EXIT_USAGE: i32 = 2;
const EXIT_POLICY: i32 = 3;
const EXIT_SIGNATURE: i32 = 4;
pub(crate) const EXIT_IO: i32 = 5;

const SCHEMA: &str = include_str!("../../../../spec/policy.schema.json");

const USAGE: &str = "usage:
  devfence policy validate [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json] [--min-serials <file>]
                           (--trusted-keys <file> | --no-verify-signature) <file>
  devfence policy accept   --min-serials <file> [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                           (--trusted-keys <file> | --no-verify-signature) <file>
  devfence policy render --target nono-agent|nono-test|claude|gw|vm|pf [--policy-dir <dir>] [--now <YYYY-MM-DD>]
                         [--format text|json] [--min-serials <file>] (--trusted-keys <file> | --no-verify-signature) [--guest-home <path>]
                         [--vm-net <cidr> --host-ip <ipv4> [--interface <name>]] <file>
  devfence gw ... (see spec/gw.md)
  devfence vm up|status|down ... (see spec/vm.md)
  devfence run [--profile agent|test] -- <command>... (see spec/run.md)
  devfence doctor ... <file> (see spec/doctor.md)
  devfence watch --uid <number> ... (see spec/watch.md)
  devfence guard (see spec/run.md)
  devfence audit export ... (see spec/audit.md)
  devfence version
";

pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) command: String,
    pub(crate) file: String,
    pub(crate) policy_dir: String,
    pub(crate) now: String,
    pub(crate) format: String,
    pub(crate) target: String,
    pub(crate) guest_home: String,
    pub(crate) vm_net: String,
    pub(crate) host_ip: String,
    pub(crate) iface: String,
    pub(crate) no_verify: bool,
    pub(crate) trusted_keys: String,
    pub(crate) min_serials: String,
    pub(crate) given: BTreeSet<String>,
}

pub(crate) fn valid_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            (1..=3).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u32>().is_ok_and(|n| n <= 255)
        })
}

pub(crate) fn valid_cidr(s: &str) -> bool {
    let Some((ip, prefix)) = s.split_once('/') else {
        return false;
    };
    valid_ipv4(ip)
        && !prefix.is_empty()
        && prefix.len() <= 2
        && prefix
            .parse::<u32>()
            .is_ok_and(|n| n <= 32 && n.to_string() == prefix)
}

fn valid_iface(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 15
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub(crate) fn valid_home(s: &str) -> bool {
    let bad = |c: char| (c as u32) < 0x20 || c == '"' || c == '\\';
    s.starts_with('/') && s.chars().count() >= 2 && !s.ends_with('/') && !s.chars().any(bad)
}

/// Today's date in UTC as YYYY-MM-DD.
pub(crate) fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    date_of(secs)
}

/// The UTC date of a Unix time as YYYY-MM-DD.
pub(crate) fn date_of(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    if args.len() < 2
        || args[0] != "policy"
        || !matches!(args[1].as_str(), "validate" | "render" | "accept")
    {
        return Err("unknown command".into());
    }
    let mut o = Options {
        command: args[1].clone(),
        format: "text".into(),
        guest_home: "/Users/dev".into(),
        iface: "bridge100".into(),
        ..Default::default()
    };
    let render_only = [
        "--target",
        "--guest-home",
        "--vm-net",
        "--host-ip",
        "--interface",
    ];
    let mut positional = Vec::new();
    let rest = &args[2..];
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i].as_str();
        match a {
            "--no-verify-signature" => o.no_verify = true,
            "--policy-dir" | "--now" | "--format" | "--target" | "--guest-home" | "--vm-net"
            | "--host-ip" | "--interface" | "--trusted-keys" | "--min-serials" => {
                if i + 1 >= rest.len() {
                    return Err(format!("{a} needs a value"));
                }
                if o.given.contains(a) {
                    return Err(format!("{a} given twice"));
                }
                if render_only.contains(&a) && o.command != "render" {
                    return Err(format!("{a} is only for policy render"));
                }
                o.given.insert(a.to_string());
                i += 1;
                let value = rest[i].clone();
                match a {
                    "--policy-dir" => o.policy_dir = value,
                    "--trusted-keys" => o.trusted_keys = value,
                    "--min-serials" => o.min_serials = value,
                    "--now" => o.now = value,
                    "--format" => o.format = value,
                    "--target" => o.target = value,
                    "--guest-home" => o.guest_home = value,
                    "--vm-net" => o.vm_net = value,
                    "--host-ip" => o.host_ip = value,
                    _ => o.iface = value,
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
    if o.command == "accept" && !o.given.contains("--min-serials") {
        return Err("policy accept needs --min-serials".into());
    }
    if !valid_home(&o.guest_home) {
        return Err("--guest-home must be an absolute path".into());
    }
    if o.command == "render" {
        match o.target.as_str() {
            "nono-agent" | "nono-test" | "claude" | "gw" | "vm" => {
                if ["--vm-net", "--host-ip", "--interface"]
                    .iter()
                    .any(|f| o.given.contains(*f))
                {
                    return Err(
                        "--vm-net, --host-ip and --interface are only for --target pf".into(),
                    );
                }
            }
            "pf" => {
                if !valid_cidr(&o.vm_net) || !valid_ipv4(&o.host_ip) || !valid_iface(&o.iface) {
                    return Err("--target pf needs a valid --vm-net and --host-ip".into());
                }
            }
            _ => {
                return Err(
                    "--target must be one of nono-agent, nono-test, claude, gw, vm, pf".into(),
                )
            }
        }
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
    Ok(o)
}

/// Parses and schema-checks one file. None when diagnostics were added.
fn load_doc(c: &mut Checker, schema: &Value, data: &[u8], fallback_name: &str) -> Option<Doc> {
    let parsed = std::str::from_utf8(data)
        .map_err(|e| e.to_string())
        .and_then(parse_yaml);
    let value = match parsed {
        Ok(v) => v,
        Err(message) => {
            c.add(
                "error",
                "DF-P002",
                fallback_name,
                "",
                &format!("not valid policy YAML: {message}"),
            );
            return None;
        }
    };
    let name = value
        .obj("metadata")
        .and_then(|m| m.str("name"))
        .unwrap_or(fallback_name)
        .to_string();
    let failures = schema_failures(schema, &value);
    for pointer in &failures {
        c.add(
            "error",
            "DF-P001",
            &name,
            pointer,
            "does not match the policy schema",
        );
    }
    failures.is_empty().then(|| Doc::new(&value))
}

pub(crate) enum Stop {
    Unreadable,
    Internal(String),
}

/// Runs policy.md's evaluation order. Ok(None) when errors stop it.
pub(crate) fn evaluate(c: &mut Checker, o: &Options) -> Result<Option<Effective>, Stop> {
    let schema = parse_yaml(SCHEMA).map_err(|e| Stop::Internal(format!("embedded schema: {e}")))?;
    let data = std::fs::read(&o.file).map_err(|_| Stop::Unreadable)?;
    let Some(top) = load_doc(c, &schema, &data, "") else {
        return Ok(None);
    };
    if o.no_verify && top.env != "development" {
        c.add(
            "error",
            "DF-S003",
            &top.name,
            "",
            "--no-verify-signature is only allowed for development policies",
        );
    }
    let mut keys = None;
    if !o.no_verify {
        keys = load_trusted_keys(&o.trusted_keys);
        match &keys {
            Some(keys) => check_signature(c, &top.name, Path::new(&o.file), &data, keys),
            None => c.add(
                "error",
                "DF-S004",
                "",
                "",
                "the trusted keys file cannot be read or is invalid",
            ),
        }
    }
    if o.given.contains("--min-serials") {
        c.serials = load_serials(&o.min_serials, o.command == "accept");
        if c.serials.is_none() {
            let message = "the serial record cannot be read or is invalid";
            c.add("error", "DF-S006", "", "", message);
        }
    }
    check_serial(c, &top.name, top.serial);
    let mut baseline: Option<Doc> = None;
    if let Some(name) = top.extends.first() {
        let Ok(base_data) = std::fs::read(Path::new(&o.policy_dir).join(format!("{name}.yaml")))
        else {
            c.add(
                "error",
                "DF-P010",
                &top.name,
                "/metadata/extends/0",
                &format!("baseline {name} not found"),
            );
            return Ok(None);
        };
        let base_path = Path::new(&o.policy_dir).join(format!("{name}.yaml"));
        let Some(base) = load_doc(c, &schema, &base_data, name) else {
            return Ok(None);
        };
        if let Some(keys) = &keys {
            check_signature(c, &base.name, &base_path, &base_data, keys);
        }
        check_serial(c, &base.name, base.serial);
        let mut stop = false;
        if &base.name != name {
            c.add(
                "error",
                "DF-P013",
                &top.name,
                "/metadata/extends/0",
                "baseline file name and metadata.name differ",
            );
            stop = true;
        }
        if !base.extends.is_empty() {
            c.add(
                "error",
                "DF-P012",
                &top.name,
                "/metadata/extends/0",
                "the baseline itself has extends",
            );
            stop = true;
        }
        if stop {
            return Ok(None);
        }
        baseline = Some(base);
    }
    let before = c.error_count();
    let (base, overlay) = match &baseline {
        Some(b) => (b, Some(&top)),
        None => (&top, None),
    };
    c.own_checks(base, None);
    if let Some(overlay) = overlay {
        if c.error_count() > before {
            return Ok(None);
        }
        c.own_checks(overlay, Some(base));
        c.overlay_checks(overlay, base);
    }
    if c.error_count() > before {
        return Ok(None);
    }
    let eff = c.resolve(overlay, base, &o.now);
    if o.command == "render" && o.target == "vm" && overlay.is_none() {
        for (i, share) in base.shares.as_deref().unwrap_or(&[]).iter().enumerate() {
            if share.host_path.is_none() {
                c.add(
                    "error",
                    "DF-P035",
                    &base.name,
                    &format!("/filesystem/shares/{i}"),
                    "share has no hostPath",
                );
            }
        }
    }
    if c.error_count() > 0 {
        return Ok(None);
    }
    Ok(Some(eff))
}

pub(crate) fn report(c: &mut Checker, format: &str, stderr: &mut String) -> i32 {
    c.diags
        .sort_by(|a, b| (&a.policy, &a.pointer, a.code).cmp(&(&b.policy, &b.pointer, b.code)));
    c.diags
        .dedup_by(|a, b| a.policy == b.policy && a.pointer == b.pointer && a.code == b.code);
    let (mut policy_errors, mut signature_errors) = (false, false);
    for d in &c.diags {
        if d.severity == "error" {
            if d.code.starts_with("DF-S") {
                signature_errors = true;
            } else {
                policy_errors = true;
            }
        }
        if format == "json" {
            for (i, (key, value)) in [
                ("severity", d.severity),
                ("code", d.code),
                ("policy", &d.policy),
                ("pointer", &d.pointer),
                ("message", &d.message),
            ]
            .iter()
            .enumerate()
            {
                stderr.push_str(if i == 0 { "{" } else { "," });
                quote_json(stderr, key);
                stderr.push(':');
                quote_json(stderr, value);
            }
            stderr.push_str("}\n");
        } else {
            stderr.push_str(&format!(
                "{} {} {}#{}: {}\n",
                d.severity, d.code, d.policy, d.pointer, d.message
            ));
        }
    }
    if policy_errors {
        EXIT_POLICY
    } else if signature_errors {
        EXIT_SIGNATURE
    } else {
        EXIT_OK
    }
}

/// Runs the command line.
pub fn run(args: &[String]) -> Outcome {
    let mut out = Outcome {
        code: EXIT_OK,
        stdout: String::new(),
        stderr: String::new(),
    };
    if args.len() == 1 && args[0] == "version" {
        out.stdout = format!("devfence {VERSION}\n");
        return out;
    }
    let o = match parse_args(args) {
        Ok(o) => o,
        Err(message) => {
            out.stderr = format!("devfence: {message}\n{USAGE}");
            out.code = EXIT_USAGE;
            return out;
        }
    };
    let mut c = Checker::default();
    let eff = match evaluate(&mut c, &o) {
        Ok(eff) => eff,
        Err(Stop::Unreadable) => {
            out.stderr = format!("devfence: cannot read {}\n", o.file);
            out.code = EXIT_IO;
            return out;
        }
        Err(Stop::Internal(message)) => {
            out.stderr = format!("devfence: internal error: {message}\n");
            out.code = EXIT_INTERNAL;
            return out;
        }
    };
    out.code = report(&mut c, &o.format, &mut out.stderr);
    if out.code == EXIT_OK && eff.is_some() && o.command == "accept" {
        if let Err(error) = write_serials(&c, &o.min_serials) {
            out.stderr.push_str(&format!(
                "devfence: cannot write {}: {error}\n",
                o.min_serials
            ));
            out.code = EXIT_IO;
        }
    }
    if out.code != EXIT_OK || o.command != "render" {
        return out;
    }
    if let Some(eff) = eff {
        out.stdout = match o.target.as_str() {
            "nono-agent" => render::render_nono(&eff, "agent", &o.guest_home),
            "nono-test" => render::render_nono(&eff, "test", &o.guest_home),
            "claude" => render::render_claude(&eff),
            "gw" => render::render_gateway(&eff),
            "vm" => render::render_vm(&eff),
            _ => render::render_pf(&eff, &o.vm_net, &o.host_ip, &o.iface),
        };
    }
    out
}
