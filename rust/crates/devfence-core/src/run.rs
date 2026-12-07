//! The guest launcher, as in spec/run.md.

use crate::cli::{evaluate, report, today, valid_home, Options, Stop, EXIT_INTERNAL, EXIT_IO};
use crate::policy::{valid_date, Checker};
use crate::render::{render_claude, render_nono};
use crate::value::{canonical_json, object, s, str_list};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const EXIT_OK: i32 = 0;
const EXIT_USAGE: i32 = 2;
const EXIT_RUN: i32 = 8;
const SHARES_ROOT: &str = "/Volumes/My Shared Files/";

const USAGE: &str = "usage:
  devfence run [--profile agent|test] [--profile-dir <dir>] [--nono <program>] [--dry-run]
               [--policy <file> (--trusted-keys <file> | --no-verify-signature) [--min-serials <file>]
                [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--managed-settings <file>]]
               -- <command> [<argument>...]
";

const POLICY_FLAGS: [&str; 5] = [
    "--trusted-keys",
    "--min-serials",
    "--policy-dir",
    "--now",
    "--managed-settings",
];

struct RunOptions {
    profile: String,
    profile_dir: String,
    nono: String,
    settings: String,
    dry_run: bool,
    command: Vec<String>,
    /// Used when `--policy` is given.
    policy: Options,
    has_policy: bool,
}

fn parse_args(args: &[String]) -> Result<RunOptions, String> {
    let mut r = RunOptions {
        profile: "agent".into(),
        profile_dir: "/Library/DevFence/profiles".into(),
        nono: "/opt/homebrew/bin/nono".into(),
        settings: "/Library/Application Support/ClaudeCode/managed-settings.json".into(),
        dry_run: false,
        command: Vec::new(),
        policy: Options {
            command: "run".into(),
            format: "text".into(),
            ..Default::default()
        },
        has_policy: false,
    };
    let mut given: BTreeSet<String> = BTreeSet::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--" => {
                r.command = args[i + 1..].to_vec();
                if r.command.is_empty() {
                    break;
                }
                if r.profile != "agent" && r.profile != "test" {
                    return Err("--profile must be agent or test".into());
                }
                if r.profile_dir.is_empty() || r.nono.is_empty() {
                    return Err("--profile-dir and --nono need a value".into());
                }
                r.has_policy = given.contains("--policy");
                let o = &mut r.policy;
                if !r.has_policy {
                    if o.no_verify || POLICY_FLAGS.iter().any(|f| given.contains(*f)) {
                        return Err("the policy flags need --policy".into());
                    }
                    return Ok(r);
                }
                if o.file.is_empty() {
                    return Err("--policy needs a value".into());
                }
                if r.settings.is_empty() {
                    return Err("--managed-settings needs a value".into());
                }
                if given.contains("--now") && !valid_date(&o.now) {
                    return Err("--now must be a date, YYYY-MM-DD".into());
                }
                if given.contains("--trusted-keys") == o.no_verify {
                    return Err(
                        "exactly one of --trusted-keys and --no-verify-signature is needed".into(),
                    );
                }
                if !given.contains("--policy-dir") {
                    o.policy_dir = match Path::new(&o.file).parent() {
                        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
                        _ => ".".into(),
                    };
                }
                if !given.contains("--now") {
                    o.now = today();
                }
                o.given = given;
                return Ok(r);
            }
            "--dry-run" => r.dry_run = true,
            "--no-verify-signature" => r.policy.no_verify = true,
            "--profile" | "--profile-dir" | "--nono" | "--policy" | "--trusted-keys"
            | "--min-serials" | "--policy-dir" | "--now" | "--managed-settings" => {
                if i + 1 >= args.len() {
                    return Err(format!("{a} needs a value"));
                }
                if !given.insert(a.to_string()) {
                    return Err(format!("{a} given twice"));
                }
                i += 1;
                let value = args[i].clone();
                match a {
                    "--profile" => r.profile = value,
                    "--profile-dir" => r.profile_dir = value,
                    "--nono" => r.nono = value,
                    "--managed-settings" => r.settings = value,
                    "--policy" => r.policy.file = value,
                    "--trusted-keys" => r.policy.trusted_keys = value,
                    "--min-serials" => r.policy.min_serials = value,
                    "--policy-dir" => r.policy.policy_dir = value,
                    _ => r.policy.now = value,
                }
            }
            _ => return Err(format!("unexpected {a} before --")),
        }
        i += 1;
    }
    Err("a command is needed after --".into())
}

/// Whether the working folder may be made writable.
fn project_folder(home: &str) -> bool {
    let Ok(cwd) = std::env::current_dir().and_then(std::fs::canonicalize) else {
        return false;
    };
    if let Ok(work) = std::fs::canonicalize(Path::new(home).join("work")) {
        if cwd.starts_with(&work) {
            return true;
        }
    }
    // a share or below one: /Volumes/My Shared Files/<share>[/...]
    cwd.to_str()
        .and_then(|text| text.strip_prefix(SHARES_ROOT))
        .is_some_and(|rest| !rest.is_empty())
}

fn fail(message: &str) -> i32 {
    eprintln!("devfence: {message}");
    EXIT_RUN
}

/// Runs `devfence run` and returns the exit code. It only returns on failure or dry run.
pub fn main(args: &[String]) -> i32 {
    let r = match parse_args(args) {
        Ok(r) => r,
        Err(message) => {
            eprint!("devfence: {message}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let mut eff = None;
    if r.has_policy {
        let mut c = Checker::default();
        eff = match evaluate(&mut c, &r.policy) {
            Ok(eff) => eff,
            Err(Stop::Unreadable) => {
                eprintln!("devfence: cannot read {}", r.policy.file);
                return EXIT_IO;
            }
            Err(Stop::Internal(message)) => {
                eprintln!("devfence: internal error: {message}");
                return EXIT_INTERNAL;
            }
        };
        let mut stderr = String::new();
        let code = report(&mut c, &r.policy.format, &mut stderr);
        eprint!("{stderr}");
        if code != EXIT_OK || eff.is_none() {
            return code;
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return fail("HOME is not set");
    }
    if !project_folder(&home) {
        return fail("run from inside ~/work or a VM share");
    }
    let profile = Path::new(&r.profile_dir)
        .join(format!("nono-{}.json", r.profile))
        .to_string_lossy()
        .into_owned();
    let usable = std::fs::metadata(&profile)
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o022 == 0);
    if !usable {
        return fail(&format!(
            "profile {profile} is missing or writable by group or others"
        ));
    }
    if let Some(eff) = &eff {
        if !valid_home(&home) {
            return fail("HOME is not set to a usable folder");
        }
        let same = std::fs::read(&profile)
            .is_ok_and(|data| data == render_nono(eff, &r.profile, &home).as_bytes());
        if !same {
            return fail(&format!("profile {profile} differs from the policy"));
        }
        if eff.has_claude {
            if let Some(problem) = crate::doctor::mismatch(&r.settings, &render_claude(eff)) {
                return fail(&format!("managed settings: {problem}"));
            }
        }
    }
    let mut command = vec![r.nono.clone(), "run".to_string()];
    let flags: &[&str] = if r.profile == "test" {
        &["-s", "--profile", &profile, "--allow-cwd", "--"]
    } else {
        &[
            "--profile",
            &profile,
            "--allow-cwd",
            "--audit-integrity",
            "--",
        ]
    };
    command.extend(flags.iter().map(|f| f.to_string()));
    command.extend(r.command.iter().cloned());
    let mut set = vec![("CLAUDE_CONFIG_DIR", format!("{home}/.claude"))];
    if r.profile == "agent" && std::env::var("HERDR_ENV").is_ok_and(|v| v == "1") {
        set.push(("HERDR_AGENT", "claude".to_string()));
    }
    if r.dry_run {
        let environment = object(set.iter().map(|(name, value)| (*name, s(value))).collect());
        print!(
            "{}",
            canonical_json(&object(vec![
                ("command", str_list(&command)),
                ("environment", environment),
            ]))
        );
        return EXIT_OK;
    }
    let error = Command::new(&command[0])
        .args(&command[1..])
        .envs(set.iter().map(|(name, value)| (*name, value.as_str())))
        .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
        .env_remove("ANTHROPIC_API_KEY")
        .exec();
    fail(&format!("cannot run {}: {error}", r.nono))
}

/// `devfence guard`: exit 0 only inside the sandbox, else 2 (spec/run.md).
pub fn guard(args: &[String]) -> i32 {
    let home = std::env::var("HOME").unwrap_or_default();
    let inside = args.is_empty()
        && !home.is_empty()
        && crate::doctor::path_state(&format!("{home}/Library/Keychains"))
            == crate::doctor::PathState::Denied;
    if inside {
        return EXIT_OK;
    }
    eprintln!(
        "devfence: this process is not inside the nono sandbox; start Claude Code with claude-safe"
    );
    EXIT_USAGE
}
