//! Watch for agent processes outside the sandbox, as in spec/watch.md.

use crate::cli::{EXIT_OK, EXIT_USAGE};
use crate::value::{canonical_json, object, s, Value};
use std::collections::BTreeMap;
use std::process::Command;

const EXIT_UNSANDBOXED: i32 = 11;
const EXIT_PROCESS_LIST: i32 = 12;

const USAGE: &str = "usage:
  devfence watch --uid <number> [--ps <program>] [--agent <name>]... [--sandbox <path>]...
";

struct Process {
    ppid: i64,
    uid: i64,
    comm: String,
}

fn number(text: &str) -> Option<i64> {
    ((1..=10).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// Splits one line of the process list into pid, ppid, uid and command.
fn parse_line(line: &str) -> Option<(i64, Process)> {
    let mut rest = line.trim_start_matches(' ');
    let mut numbers = [0i64; 3];
    for (i, slot) in numbers.iter_mut().enumerate() {
        let end = rest.find(' ')?;
        // the user id alone may be negative: macOS shows nobody as -2
        *slot = match rest[..end].strip_prefix('-') {
            Some(digits) if i == 2 => -number(digits)?,
            _ => number(&rest[..end])?,
        };
        rest = rest[end..].trim_start_matches(' ');
    }
    if rest.is_empty() {
        return None;
    }
    let process = Process {
        ppid: numbers[1],
        uid: numbers[2],
        comm: rest.to_string(),
    };
    Some((numbers[0], process))
}

fn usage(message: &str) -> i32 {
    eprint!("devfence: {message}\n{USAGE}");
    EXIT_USAGE
}

fn bad(message: &str) -> i32 {
    eprintln!("devfence: {message}");
    EXIT_PROCESS_LIST
}

/// Runs `devfence watch` and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    let (mut uid, mut ps) = (None, None);
    let (mut agents, mut sandboxes) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !matches!(a, "--uid" | "--ps" | "--agent" | "--sandbox") {
            return usage(&format!("unknown argument {a}"));
        }
        if i + 1 >= args.len() || args[i + 1].is_empty() {
            return usage(&format!("{a} needs a value"));
        }
        i += 1;
        let value = args[i].clone();
        match a {
            "--uid" => {
                if uid.is_some() {
                    return usage("--uid given twice");
                }
                let Some(n) = number(&value) else {
                    return usage("--uid must be a number");
                };
                uid = Some(n);
            }
            "--ps" => {
                if ps.is_some() {
                    return usage("--ps given twice");
                }
                ps = Some(value);
            }
            "--agent" => {
                if value.contains('/') {
                    return usage("--agent is a program name without /");
                }
                agents.push(value);
            }
            _ => {
                if !value.starts_with('/') {
                    return usage("--sandbox must be an absolute path");
                }
                sandboxes.push(value);
            }
        }
        i += 1;
    }
    let Some(uid) = uid else {
        return usage("--uid is needed");
    };
    let ps = ps.unwrap_or_else(|| "/bin/ps".to_string());
    if agents.is_empty() {
        agents.push("claude".to_string());
    }
    if sandboxes.is_empty() {
        sandboxes.push("/opt/homebrew/bin/nono".to_string());
    }

    let output = match Command::new(&ps)
        .args(["-axo", "pid=,ppid=,uid=,comm="])
        .output()
    {
        Ok(output) if output.status.success() => output,
        Ok(output) => return bad(&format!("cannot run {ps}: {}", output.status)),
        Err(error) => return bad(&format!("cannot run {ps}: {error}")),
    };
    let Ok(text) = std::str::from_utf8(&output.stdout) else {
        return bad("the process list is not UTF-8");
    };
    let mut processes = BTreeMap::new();
    for line in text.split('\n').filter(|line| !line.is_empty()) {
        let Some((pid, process)) = parse_line(line) else {
            return bad("the process list has a line of another shape");
        };
        if processes.insert(pid, process).is_some() {
            return bad("the process list names a process twice");
        }
    }

    let mut found = Vec::new();
    for (pid, p) in &processes {
        let name = p.comm.rsplit('/').next().unwrap_or(&p.comm);
        if p.uid != uid || !agents.iter().any(|a| a == name) {
            continue;
        }
        let mut sandboxed = false;
        let mut parent = p.ppid;
        for _ in 0..processes.len() {
            let Some(ancestor) = processes.get(&parent) else {
                break;
            };
            if sandboxes.contains(&ancestor.comm) {
                sandboxed = true;
                break;
            }
            parent = ancestor.ppid;
        }
        if !sandboxed {
            found.push(object(vec![
                ("comm", s(&p.comm)),
                ("pid", Value::Int(*pid)),
                ("ppid", Value::Int(p.ppid)),
            ]));
        }
    }
    let count = found.len();
    print!(
        "{}",
        canonical_json(&object(vec![("unsandboxed", Value::Arr(found))]))
    );
    if count > 0 {
        eprintln!("devfence: {count} agent process(es) outside the sandbox");
        return EXIT_UNSANDBOXED;
    }
    EXIT_OK
}
