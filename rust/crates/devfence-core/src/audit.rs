//! Audit export, as in spec/audit.md.

use crate::cli::{date_of, EXIT_IO, EXIT_OK, EXIT_USAGE};
use std::io::Write;

const EXIT_AUDIT: i32 = 10;

const USAGE: &str = "usage:
  devfence audit export [--gateway-log <file>]... [--nono-dir <dir>]... [--watch-log <file>]...
                        [--since <time>] [--until <time>]
";

/// Copies one JSON value without the white space between tokens and remembers the
/// first top-level member with the wanted name.
struct Minifier<'a> {
    input: &'a [u8],
    pos: usize,
    out: Vec<u8>,
    want: &'a [u8],
    found: Option<Vec<u8>>,
}

impl Minifier<'_> {
    fn space(&mut self) {
        while matches!(self.peek(), b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn peek(&self) -> u8 {
        self.input.get(self.pos).copied().unwrap_or(0)
    }

    fn take(&mut self) -> u8 {
        let c = self.peek();
        if self.pos < self.input.len() {
            self.pos += 1;
            self.out.push(c);
        }
        c
    }

    fn digits(&mut self) -> bool {
        if !self.peek().is_ascii_digit() {
            return false;
        }
        while self.peek().is_ascii_digit() {
            self.take();
        }
        true
    }

    fn string(&mut self) -> bool {
        if self.take() != b'"' {
            return false;
        }
        while self.pos < self.input.len() {
            match self.take() {
                b'"' => return true,
                c if c < 0x20 => return false,
                b'\\' => match self.take() {
                    b'u' => {
                        for _ in 0..4 {
                            if !self.take().is_ascii_hexdigit() {
                                return false;
                            }
                        }
                    }
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                    _ => return false,
                },
                _ => {}
            }
        }
        false
    }

    fn value(&mut self, depth: usize) -> bool {
        self.space();
        let c = self.peek();
        match c {
            b'{' | b'[' => {
                if depth == 64 {
                    return false;
                }
                let closing = if c == b'{' { b'}' } else { b']' };
                self.take();
                self.space();
                if self.peek() == closing {
                    self.take();
                    return true;
                }
                loop {
                    self.space();
                    let mut capture = false;
                    if c == b'{' {
                        let start = self.out.len();
                        if !self.string() {
                            return false;
                        }
                        capture = depth == 0
                            && self.found.is_none()
                            && &self.out[start + 1..self.out.len() - 1] == self.want;
                        self.space();
                        if self.take() != b':' {
                            return false;
                        }
                    }
                    let start = self.out.len();
                    if !self.value(depth + 1) {
                        return false;
                    }
                    if capture {
                        self.found = Some(self.out[start..].to_vec());
                    }
                    self.space();
                    match self.take() {
                        b',' => {}
                        end if end == closing => return true,
                        _ => return false,
                    }
                }
            }
            b'"' => self.string(),
            b'-' | b'0'..=b'9' => {
                if c == b'-' {
                    self.take();
                }
                if self.peek() == b'0' {
                    self.take();
                } else if !self.digits() {
                    return false;
                }
                if self.peek() == b'.' {
                    self.take();
                    if !self.digits() {
                        return false;
                    }
                }
                if matches!(self.peek(), b'e' | b'E') {
                    self.take();
                    if matches!(self.peek(), b'+' | b'-') {
                        self.take();
                    }
                    return self.digits();
                }
                true
            }
            _ => {
                for word in [&b"true"[..], b"false", b"null"] {
                    if self.input[self.pos..].starts_with(word) {
                        self.pos += word.len();
                        self.out.extend_from_slice(word);
                        return true;
                    }
                }
                false
            }
        }
    }
}

/// The minified JSON object and the raw text of its member `want`, if it has one.
fn minify_object(input: &[u8], want: &str) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let mut m = Minifier {
        input,
        pos: 0,
        out: Vec::new(),
        want: want.as_bytes(),
        found: None,
    };
    m.space();
    if m.peek() != b'{' || !m.value(0) {
        return None;
    }
    m.space();
    (m.pos == input.len()).then_some((m.out, m.found))
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Milliseconds since 1970 in UTC for a time of spec/audit.md.
fn parse_time(text: &str) -> Option<i64> {
    let s = text.as_bytes();
    let num = |from: usize, to: usize| -> Option<i64> {
        let mut n = 0;
        for i in from..to {
            let c = *s.get(i)?;
            if !c.is_ascii_digit() {
                return None;
            }
            n = n * 10 + i64::from(c - b'0');
        }
        Some(n)
    };
    if s.len() < 20
        || s[4] != b'-'
        || s[7] != b'-'
        || s[10] != b'T'
        || s[13] != b':'
        || s[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if year < 1970 || !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day < 1 || day > days {
        return None;
    }
    let mut i = 19;
    let mut millis = 0;
    if s[i] == b'.' {
        i += 1;
        let start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            if i - start < 3 {
                millis = millis * 10 + i64::from(s[i] - b'0');
            }
            i += 1;
        }
        if i == start || i - start > 9 {
            return None;
        }
        for _ in (i - start)..3 {
            millis *= 10;
        }
    }
    let mut offset = 0;
    if i + 1 == s.len() && s[i] == b'Z' {
    } else if i + 6 == s.len() && (s[i] == b'+' || s[i] == b'-') && s[i + 3] == b':' {
        let (hh, mm) = (num(i + 1, i + 3)?, num(i + 4, i + 6)?);
        if hh > 23 || mm > 59 {
            return None;
        }
        offset = hh * 60 + mm;
        if s[i] == b'-' {
            offset = -offset;
        }
    } else {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    let ms = seconds * 1_000 + millis - offset * 60_000;
    (ms >= 0).then_some(ms)
}

fn format_time(ms: i64) -> String {
    let secs = ms / 1_000;
    let day = secs % 86_400;
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        date_of(secs),
        day / 3_600,
        day % 3_600 / 60,
        day % 60,
        ms % 1_000
    )
}

struct Record {
    ms: i64,
    source: u8, // 0 gateway, 1 nono, 2 watch
    record: Vec<u8>,
}

fn usage(message: &str) -> i32 {
    eprint!("devfence: {message}\n{USAGE}");
    EXIT_USAGE
}

/// Adds one record; on failure prints why and returns false.
fn add(records: &mut Vec<Record>, data: &[u8], member: &str, place: &str, source: u8) -> bool {
    let Some((record, raw)) = minify_object(data, member) else {
        eprintln!("devfence: {place}: not a JSON object, or nested too deep");
        return false;
    };
    let ms = raw
        .filter(|raw| raw.len() >= 2 && raw[0] == b'"' && !raw.contains(&b'\\'))
        .and_then(|raw| String::from_utf8(raw[1..raw.len() - 1].to_vec()).ok())
        .and_then(|text| parse_time(&text));
    match ms {
        Some(ms) => {
            records.push(Record { ms, source, record });
            true
        }
        None => {
            eprintln!("devfence: {place}: no valid time in member {member}");
            false
        }
    }
}

/// Runs `devfence audit` and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("export") {
        return usage("audit needs export");
    }
    let mut inputs: Vec<(u8, &str)> = Vec::new();
    let (mut since, mut until) = (None, None);
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if !matches!(
            a,
            "--gateway-log" | "--nono-dir" | "--watch-log" | "--since" | "--until"
        ) {
            return usage(&format!("unexpected {a}"));
        }
        if i + 1 >= args.len() {
            return usage(&format!("{a} needs a value"));
        }
        i += 1;
        let value = args[i].as_str();
        if a == "--gateway-log" || a == "--nono-dir" || a == "--watch-log" {
            if value.is_empty() {
                return usage(&format!("{a} needs a value"));
            }
            let source = match a {
                "--gateway-log" => 0,
                "--nono-dir" => 1,
                _ => 2,
            };
            inputs.push((source, value));
        } else {
            let bound = if a == "--until" {
                &mut until
            } else {
                &mut since
            };
            if bound.is_some() {
                return usage(&format!("{a} given twice"));
            }
            match parse_time(value) {
                Some(ms) => *bound = Some(ms),
                None => return usage(&format!("{a} is not a valid time")),
            }
        }
        i += 1;
    }
    if inputs.is_empty() {
        return usage("at least one --gateway-log, --nono-dir or --watch-log is needed");
    }
    let unreadable = |path: &str| {
        eprintln!("devfence: cannot read {path}");
        EXIT_IO
    };
    let mut records = Vec::new();
    for (source, path) in inputs {
        if source != 1 {
            let Ok(data) = std::fs::read(path) else {
                return unreadable(path);
            };
            for (n, line) in data.split(|c| *c == b'\n').enumerate() {
                let place = format!("{path}:{}", n + 1);
                if !line.is_empty() && !add(&mut records, line, "time", &place, source) {
                    return EXIT_AUDIT;
                }
            }
            continue;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return unreadable(path);
        };
        let mut names = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                return unreadable(path);
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") && !entry.path().is_dir() {
                names.push(name);
            }
        }
        names.sort();
        for name in names {
            let file = format!("{}/{name}", path.trim_end_matches('/'));
            let Ok(data) = std::fs::read(&file) else {
                return unreadable(&file);
            };
            if !add(&mut records, &data, "started", &file, 1) {
                return EXIT_AUDIT;
            }
        }
    }
    records.sort_by_key(|r| (r.ms, r.source));
    let mut out = Vec::new();
    for r in &records {
        if since.is_some_and(|s| r.ms < s) || until.is_some_and(|u| r.ms >= u) {
            continue;
        }
        let source = ["gateway", "nono", "watch"][usize::from(r.source)];
        let time = format_time(r.ms);
        out.extend_from_slice(
            format!(r#"{{"source":"{source}","time":"{time}","record":"#).as_bytes(),
        );
        out.extend_from_slice(&r.record);
        out.extend_from_slice(b"}\n");
    }
    let _ = std::io::stdout().write_all(&out);
    EXIT_OK
}
