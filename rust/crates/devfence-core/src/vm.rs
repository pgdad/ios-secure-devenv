//! VM control, as in spec/vm.md.

use crate::cli::{
    evaluate, report, today, Options, Stop, EXIT_INTERNAL, EXIT_IO, EXIT_OK, EXIT_USAGE,
};
use crate::policy::{valid_date, Checker};
use crate::render::{sorted_shares, tart_args};
use crate::value::{canonical_json, object, parse_yaml, s, str_list, Value};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const EXIT_VM: i32 = 7;

const USAGE: &str = "usage:
  devfence vm up     [--name <vm>] [--tart <program>] [--headless] [--dry-run] [--policy-dir <dir>]
                     [--now <YYYY-MM-DD>] [--format text|json] (--trusted-keys <file> | --no-verify-signature) <file>
  devfence vm status [--name <vm>] [--tart <program>]
  devfence vm down   [--name <vm>] [--tart <program>]
  devfence vm reset  [--name <vm>] [--tart <program>] [--yes] [--dry-run]
                     (--image <image> | [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                      (--trusted-keys <file> | --no-verify-signature) <file>)
";

struct VmOptions {
    policy: Options,
    action: String,
    name: String,
    tart: String,
    image: String,
    headless: bool,
    dry_run: bool,
    yes: bool,
    from_policy: bool,
}

fn valid_vm_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=63).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// A registry image pinned by digest: `<repository>@sha256:<64 hex digits>`.
fn pinned_image(image: &str) -> bool {
    let Some((repository, digest)) = image.split_once("@sha256:") else {
        return false;
    };
    let segment = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, b'.' | b'_' | b':' | b'-')
            })
    };
    let first = repository.as_bytes().first().copied().unwrap_or(b'/');
    image.len() <= 327
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && repository.split('/').count() >= 2
        && repository.split('/').all(segment)
        && digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn parse_args(args: &[String]) -> Result<VmOptions, String> {
    let action = match args.first().map(String::as_str) {
        Some(a @ ("up" | "status" | "down" | "reset")) => a.to_string(),
        _ => return Err("vm needs up, status, down or reset".into()),
    };
    let up = action == "up";
    let reset = action == "reset";
    let mut v = VmOptions {
        policy: Options {
            command: "render".into(),
            target: "vm".into(),
            format: "text".into(),
            ..Default::default()
        },
        action,
        name: "ios-dev".into(),
        tart: "tart".into(),
        image: String::new(),
        headless: false,
        dry_run: false,
        yes: false,
        from_policy: false,
    };
    let mut positional = Vec::new();
    let rest = &args[1..];
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i].as_str();
        let policy_flag = matches!(
            a,
            "--policy-dir" | "--now" | "--format" | "--trusted-keys" | "--min-serials"
        );
        match a {
            "--no-verify-signature" if up || reset => v.policy.no_verify = true,
            "--headless" if up => v.headless = true,
            "--dry-run" if up || reset => v.dry_run = true,
            "--yes" if reset => v.yes = true,
            _ if a == "--name"
                || a == "--tart"
                || ((up || reset) && policy_flag)
                || (reset && a == "--image") =>
            {
                if i + 1 >= rest.len() {
                    return Err(format!("{a} needs a value"));
                }
                if !v.policy.given.insert(a.to_string()) {
                    return Err(format!("{a} given twice"));
                }
                i += 1;
                let value = rest[i].clone();
                match a {
                    "--name" => v.name = value,
                    "--tart" => v.tart = value,
                    "--image" => v.image = value,
                    "--policy-dir" => v.policy.policy_dir = value,
                    "--now" => v.policy.now = value,
                    "--format" => v.policy.format = value,
                    "--min-serials" => v.policy.min_serials = value,
                    _ => v.policy.trusted_keys = value,
                }
            }
            _ if a.starts_with('-') => return Err(format!("unknown flag {a}")),
            _ => positional.push(a.to_string()),
        }
        i += 1;
    }
    if !valid_vm_name(&v.name) {
        return Err("--name is not a valid VM name".into());
    }
    if v.tart.is_empty() {
        return Err("--tart needs a program".into());
    }
    if !up && !reset {
        if !positional.is_empty() {
            return Err(format!("vm {} takes no policy file", v.action));
        }
        return Ok(v);
    }
    let image_given = v.policy.given.contains("--image");
    if reset && positional.is_empty() {
        if !image_given {
            return Err("vm reset needs --image or a policy file".into());
        }
        let policy_flag_given = [
            "--policy-dir",
            "--now",
            "--format",
            "--trusted-keys",
            "--min-serials",
        ]
        .iter()
        .any(|flag| v.policy.given.contains(*flag));
        if v.policy.no_verify || policy_flag_given {
            return Err("policy flags need a policy file".into());
        }
        if !valid_vm_name(&v.image) && !pinned_image(&v.image) {
            return Err(
                "--image must be a local VM name or a registry image pinned with @sha256:<digest>"
                    .into(),
            );
        }
        if v.image == v.name {
            return Err("--image and --name are the same VM".into());
        }
        return Ok(v);
    }
    if reset && image_given {
        return Err(
            "--image cannot be given with a policy file; the policy names the image".into(),
        );
    }
    v.from_policy = true;
    if positional.len() != 1 {
        return Err("exactly one policy file is needed".into());
    }
    let o = &mut v.policy;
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
    Ok(v)
}

/// Turns the JSON escape `\/` into `/`. Tart writes registry image names that way, and
/// the YAML reader used for the list does not know the escape.
fn unescape_slashes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('/') => out.push('/'),
                Some(next) => {
                    out.push(c);
                    out.push(next);
                }
                None => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Reads the VM list.
fn vm_list(tart: &str) -> Result<Vec<Value>, String> {
    let output = Command::new(tart)
        .args(["list", "--format", "json"])
        .output()
        .map_err(|e| format!("cannot run {tart} list: {e}"))?;
    if !output.status.success() {
        return Err(format!("cannot run {tart} list: {}", output.status));
    }
    let parsed = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|text| parse_yaml(&unescape_slashes(text)).ok());
    let Some(Value::Arr(list)) = parsed else {
        return Err(format!("{tart} list did not print a JSON list"));
    };
    Ok(list)
}

/// Finds a local VM in the list. Ok(None) when there is none.
fn vm_state(list: &[Value], tart: &str, name: &str) -> Result<Option<String>, String> {
    for entry in list {
        if !matches!(entry, Value::Obj(_)) {
            return Err(format!("{tart} list did not print a list of objects"));
        }
        if entry.str("Name") == Some(name) && entry.str("Source") == Some("local") {
            return match entry.str("State") {
                Some(state) => Ok(Some(state.to_string())),
                None => Err(format!("{tart} list gave no State for {name}")),
            };
        }
    }
    Ok(None)
}

/// Runs the command in place of this process. It only returns on failure.
fn replace_with(command: &[String]) -> i32 {
    let error = Command::new(&command[0]).args(&command[1..]).exec();
    eprintln!("devfence: cannot run {}: {error}", command[0]);
    EXIT_VM
}

fn expand_home(path: &str) -> String {
    if path == "~" || path.starts_with("~/") {
        return std::env::var("HOME").unwrap_or_default() + &path[1..];
    }
    path.to_string()
}

/// Runs one Tart step and reports whether it ended with exit code 0.
fn run_and_wait(command: &[String]) -> bool {
    match Command::new(&command[0]).args(&command[1..]).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("devfence: {} {} failed: {status}", command[0], command[1]);
            false
        }
        Err(error) => {
            eprintln!("devfence: cannot run {}: {error}", command[0]);
            false
        }
    }
}

fn reset(v: &VmOptions, list: &[Value], state: Option<String>) -> i32 {
    if state.as_deref() == Some("running") {
        eprintln!("devfence: VM {} is running; stop it first", v.name);
        return EXIT_VM;
    }
    let remote = pinned_image(&v.image);
    if !remote {
        match vm_state(list, &v.tart, &v.image) {
            Err(message) => {
                eprintln!("devfence: {message}");
                return EXIT_VM;
            }
            Ok(None) => {
                eprintln!(
                    "devfence: there is no local VM named {} to use as the image",
                    v.image
                );
                return EXIT_VM;
            }
            Ok(Some(image_state)) if image_state == "running" => {
                eprintln!(
                    "devfence: the image VM {} is running; stop it first",
                    v.image
                );
                return EXIT_VM;
            }
            Ok(Some(_)) => {}
        }
    }
    let step = |words: &[&str]| -> Vec<String> {
        std::iter::once(v.tart.as_str())
            .chain(words.iter().copied())
            .map(str::to_string)
            .collect()
    };
    let mut steps = Vec::new();
    if remote {
        steps.push(step(&["pull", &v.image]));
    }
    if state.is_some() {
        steps.push(step(&["delete", &v.name]));
    }
    steps.push(step(&["clone", &v.image, &v.name]));
    if v.dry_run {
        let commands = Value::Arr(steps.iter().map(|s| str_list(s)).collect());
        print!("{}", canonical_json(&object(vec![("commands", commands)])));
        return EXIT_OK;
    }
    if state.is_some() && !v.yes {
        eprintln!(
            "devfence: VM {} exists; reset deletes it and everything in it. Give --yes to go on",
            v.name
        );
        return EXIT_VM;
    }
    let (last, before) = steps.split_last().expect("there is always a clone step");
    for step in before {
        if !run_and_wait(step) {
            return EXIT_VM;
        }
    }
    replace_with(last)
}

/// Runs `devfence vm` and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    let mut v = match parse_args(args) {
        Ok(v) => v,
        Err(message) => {
            eprint!("devfence: {message}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let mut shares = Vec::new();
    if v.from_policy {
        let mut c = Checker::default();
        let eff = match evaluate(&mut c, &v.policy) {
            Ok(eff) => eff,
            Err(Stop::Unreadable) => {
                eprintln!("devfence: cannot read {}", v.policy.file);
                return EXIT_IO;
            }
            Err(Stop::Internal(message)) => {
                eprintln!("devfence: internal error: {message}");
                return EXIT_INTERNAL;
            }
        };
        let mut stderr = String::new();
        let code = report(&mut c, &v.policy.format, &mut stderr);
        eprint!("{stderr}");
        let Some(eff) = eff.filter(|_| code == EXIT_OK) else {
            return code;
        };
        shares = sorted_shares(&eff);
        if v.action == "reset" {
            if eff.image.is_empty() {
                eprintln!("devfence: the policy names no image (vm.image)");
                return EXIT_VM;
            }
            v.image = eff.image.clone();
        }
    }
    let listed = vm_list(&v.tart)
        .and_then(|list| vm_state(&list, &v.tart, &v.name).map(|state| (list, state)));
    let (list, state) = match listed {
        Ok(found) => found,
        Err(message) => {
            eprintln!("devfence: {message}");
            return EXIT_VM;
        }
    };
    if v.action == "reset" {
        return reset(&v, &list, state);
    }
    if v.action == "status" {
        let state = state.unwrap_or_else(|| "missing".to_string());
        print!(
            "{}",
            canonical_json(&object(vec![("name", s(&v.name)), ("state", s(&state))]))
        );
        return EXIT_OK;
    }
    let Some(state) = state else {
        eprintln!("devfence: there is no VM named {}", v.name);
        return EXIT_VM;
    };
    if v.action == "down" {
        if state != "running" {
            return EXIT_OK;
        }
        return replace_with(&[v.tart.clone(), "stop".to_string(), v.name.clone()]);
    }
    if state == "running" {
        eprintln!("devfence: VM {} is already running", v.name);
        return EXIT_VM;
    }
    for (name, host_path, _) in &mut shares {
        *host_path = expand_home(host_path);
        if !Path::new(host_path.as_str()).is_dir() {
            eprintln!("devfence: share {name}: {host_path} is not an existing folder");
            return EXIT_VM;
        }
    }
    let mut command = vec![v.tart.clone(), "run".to_string(), v.name.clone()];
    if v.headless {
        command.push("--no-graphics".to_string());
    }
    command.extend(tart_args(&shares));
    if v.dry_run {
        print!(
            "{}",
            canonical_json(&object(vec![("command", str_list(&command))]))
        );
        return EXIT_OK;
    }
    replace_with(&command)
}
