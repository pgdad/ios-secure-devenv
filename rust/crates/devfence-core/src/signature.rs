//! Policy signatures, as in the Signature section of spec/policy.md.

use crate::policy::Checker;
use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};
use regex::Regex;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

const SIGNED_PREFIX: &[u8] = b"devfence-policy-v1\n";

/// Standard base64 with padding, canonical only: unused bits must be zero.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|b| **b == b'=').count();
    if padding > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for b in &bytes[..bytes.len() - padding] {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0 && count == 2 * padding as u32).then_some(out)
}

/// Reads a trusted keys file. None when it is unreadable or invalid.
pub(crate) fn load_trusted_keys(path: &str) -> Option<BTreeMap<String, Vec<u8>>> {
    let data = std::fs::read(path).ok()?;
    let text = std::str::from_utf8(&data).ok()?;
    let pattern = Regex::new(r"\A([a-z0-9][a-z0-9-]{0,62}) ([A-Za-z0-9+/]{43}=)\z").ok()?;
    let mut keys = BTreeMap::new();
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let m = pattern.captures(line)?;
        let key = decode_base64(&m[2])?;
        if keys.insert(m[1].to_string(), key).is_some() {
            return None;
        }
    }
    Some(keys)
}

/// Reads a serial record. A missing file is an empty record when `missing_ok`.
pub(crate) fn load_serials(path: &str, missing_ok: bool) -> Option<BTreeMap<String, i64>> {
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(e) if missing_ok && e.kind() == ErrorKind::NotFound => return Some(BTreeMap::new()),
        Err(_) => return None,
    };
    let text = std::str::from_utf8(&data).ok()?;
    let pattern = Regex::new(r"\A([a-z][a-z0-9-]{0,62}) ([1-9][0-9]{0,11})\z").ok()?;
    let mut serials = BTreeMap::new();
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let m = pattern.captures(line)?;
        if serials
            .insert(m[1].to_string(), m[2].parse().ok()?)
            .is_some()
        {
            return None;
        }
    }
    Some(serials)
}

/// Adds DF-S005 when the policy is older than the record allows.
pub(crate) fn check_serial(c: &mut Checker, name: &str, serial: i64) {
    c.read.push((name.to_string(), serial));
    let newest = c.serials.as_ref().and_then(|s| s.get(name).copied());
    if let Some(newest) = newest.filter(|newest| serial < *newest) {
        let message = format!("serial {serial} is lower than the newest accepted serial {newest}");
        c.add("error", "DF-S005", name, "", &message);
    }
}

/// Replaces the serial record with one raised to the policies that were read.
pub(crate) fn write_serials(c: &Checker, path: &str) -> std::io::Result<()> {
    let mut serials = c.serials.clone().unwrap_or_default();
    for (name, serial) in &c.read {
        if *serial > serials.get(name).copied().unwrap_or(0) {
            serials.insert(name.clone(), *serial);
        }
    }
    let text: String = serials
        .iter()
        .map(|(name, serial)| format!("{name} {serial}\n"))
        .collect();
    let target = Path::new(path);
    let folder = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let tmp = folder.join(format!(".min-serials-{}", std::process::id()));
    let written = std::fs::write(&tmp, text)
        .and_then(|_| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        })
        .and_then(|_| std::fs::rename(&tmp, target));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Verifies `<path>.sig` over the policy bytes and adds DF-S001 or DF-S002.
pub(crate) fn check_signature(
    c: &mut Checker,
    policy: &str,
    path: &Path,
    data: &[u8],
    keys: &BTreeMap<String, Vec<u8>>,
) {
    let mut name = path.as_os_str().to_owned();
    name.push(".sig");
    let file = match std::fs::read(&name) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            c.add("error", "DF-S001", policy, "", "signature file is missing");
            return;
        }
        Err(_) => Vec::new(),
    };
    let pattern = Regex::new(
        r"\Adevfence-signature-v1\nkey: ([a-z0-9][a-z0-9-]{0,62})\nsignature: ([A-Za-z0-9+/]{86}==)\n\z",
    );
    let parsed = std::str::from_utf8(&file)
        .ok()
        .zip(pattern.ok())
        .and_then(|(text, pattern)| {
            let m = pattern.captures(text)?;
            Some((m[1].to_string(), m[2].to_string()))
        });
    let Some((key_id, encoded)) = parsed else {
        let message = "the signature file is not a devfence-signature-v1 file";
        c.add("error", "DF-S002", policy, "", message);
        return;
    };
    let (Some(signature), Some(key)) = (decode_base64(&encoded), keys.get(&key_id)) else {
        let message = "the signature names a key that is not trusted, or is not canonical base64";
        c.add("error", "DF-S002", policy, "", message);
        return;
    };
    let mut message = SIGNED_PREFIX.to_vec();
    message.extend_from_slice(data);
    if UnparsedPublicKey::new(&ED25519, key)
        .verify(&message, &signature)
        .is_err()
    {
        let text = "the signature does not match the policy";
        c.add("error", "DF-S002", policy, "", text);
    }
}
