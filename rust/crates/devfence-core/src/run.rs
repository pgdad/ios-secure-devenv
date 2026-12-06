//! The guest launcher, as in spec/run.md.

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
  devfence run [--profile agent|test] [--profile-dir <dir>] [--nono <program>] [--dry-run] -- <command> [<argument>...]
";

struct RunOptions {
    profile: String,
    profile_dir: String,
    nono: String,
    dry_run: bool,
    command: Vec<String>,
}

fn parse_args(args: &[String]) -> Result<RunOptions, String> {
    let mut r = RunOptions {
        profile: "agent".into(),
        profile_dir: "/Library/DevFence/profiles".into(),
        nono: "/opt/homebrew/bin/nono".into(),
        dry_run: false,
        command: Vec::new(),
    };
    let mut given = BTreeSet::new();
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
                return Ok(r);
            }
            "--dry-run" => r.dry_run = true,
            "--profile" | "--profile-dir" | "--nono" => {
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
                    _ => r.nono = value,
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
