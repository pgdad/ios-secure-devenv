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
