//! JSON-model values, the YAML subset of spec/policy.md, and canonical JSON output.

use std::collections::BTreeMap;
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<Value>),
    Obj(BTreeMap<String, Value>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(m) => m.get(key),
            _ => None,
        }
    }
    pub fn obj(&self, key: &str) -> Option<&Value> {
        self.get(key).filter(|v| matches!(v, Value::Obj(_)))
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self, key: &str) -> Option<&Vec<Value>> {
        match self.get(key) {
            Some(Value::Arr(a)) => Some(a),
            _ => None,
        }
    }
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key) {
            Some(Value::Int(i)) => Some(*i),
            _ => None,
        }
    }
}

fn plain_scalar(s: &str) -> Value {
    match s {
        "" | "~" | "null" => return Value::Null,
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    let is_int = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    if is_int {
        if let Ok(i) = s.parse::<i64>() {
            return Value::Int(i);
        }
    }
    Value::Str(s.to_string())
}

struct Reader<'a> {
    parser: Parser<std::str::Chars<'a>>,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<Event, String> {
        self.parser
            .next_token()
            .map(|(event, _)| event)
            .map_err(|e| e.to_string())
    }

    fn node(&mut self, event: Event) -> Result<Value, String> {
        match event {
            Event::Alias(_) => Err("anchors and aliases are not allowed".into()),
            Event::Scalar(text, style, anchor, tag) => {
                check_plain_node(anchor, tag.is_some())?;
                Ok(match style {
                    TScalarStyle::Plain => plain_scalar(&text),
                    _ => Value::Str(text),
                })
            }
            Event::SequenceStart(anchor, tag) => {
                check_plain_node(anchor, tag.is_some())?;
                let mut items = Vec::new();
                loop {
                    match self.next()? {
                        Event::SequenceEnd => return Ok(Value::Arr(items)),
                        other => items.push(self.node(other)?),
                    }
                }
            }
            Event::MappingStart(anchor, tag) => {
                check_plain_node(anchor, tag.is_some())?;
                let mut map = BTreeMap::new();
                loop {
                    let key = match self.next()? {
                        Event::MappingEnd => return Ok(Value::Obj(map)),
                        Event::Scalar(text, _, 0, None) => text,
                        _ => return Err("mapping keys must be plain or quoted strings".into()),
                    };
                    if map.contains_key(&key) {
                        return Err(format!("duplicate key \"{key}\""));
                    }
                    let event = self.next()?;
                    let value = self.node(event)?;
                    map.insert(key, value);
                }
            }
            _ => Err("unsupported YAML node".into()),
        }
    }
}

fn check_plain_node(anchor: usize, tagged: bool) -> Result<(), String> {
    if anchor != 0 {
        return Err("anchors and aliases are not allowed".into());
    }
    if tagged {
        return Err("tags are not allowed".into());
    }
    Ok(())
}

/// Reads the YAML subset defined in spec/policy.md.
pub fn parse_yaml(text: &str) -> Result<Value, String> {
    if text.starts_with('\u{feff}') {
        return Err("the file must be UTF-8 without a byte-order mark".into());
    }
    if text.contains('\t') {
        return Err("tab characters are not allowed".into());
    }
    let mut reader = Reader {
        parser: Parser::new_from_str(text),
    };
    let mut result = None;
    loop {
        match reader.next()? {
            Event::StreamStart | Event::Nothing => {}
            Event::StreamEnd => return Ok(result.unwrap_or(Value::Null)),
            Event::DocumentStart => {
                if result.is_some() {
                    return Err("more than one YAML document".into());
                }
                let event = reader.next()?;
                result = Some(match event {
                    Event::DocumentEnd => Value::Null,
                    other => {
                        let value = reader.node(other)?;
                        match reader.next()? {
                            Event::DocumentEnd => value,
                            _ => return Err("unexpected content after the document".into()),
                        }
                    }
                });
            }
            _ => return Err("unexpected YAML event".into()),
        }
    }
}

/// Writes a JSON string with only the escapes JSON requires.
pub fn quote_json(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_json(out: &mut String, value: &Value, depth: usize) {
    let pad = "  ".repeat(depth + 1);
    let close = "  ".repeat(depth);
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Str(s) => quote_json(out, s),
        Value::Arr(items) if items.is_empty() => out.push_str("[]"),
        Value::Arr(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad);
                write_json(out, item, depth + 1);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&close);
            out.push(']');
        }
        Value::Obj(map) if map.is_empty() => out.push_str("{}"),
        Value::Obj(map) => {
            out.push_str("{\n");
            for (i, (key, item)) in map.iter().enumerate() {
                out.push_str(&pad);
                quote_json(out, key);
                out.push_str(": ");
                write_json(out, item, depth + 1);
                out.push_str(if i + 1 < map.len() { ",\n" } else { "\n" });
            }
            out.push_str(&close);
            out.push('}');
        }
    }
}

/// Renders a value in the canonical form of spec/render.md.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_json(&mut out, value, 0);
    out.push('\n');
    out
}

pub fn s(text: &str) -> Value {
    Value::Str(text.to_string())
}

pub fn str_list(items: &[String]) -> Value {
    Value::Arr(items.iter().map(|i| Value::Str(i.clone())).collect())
}

pub fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// Sorts by code point and removes duplicates.
pub fn sorted_unique(items: &[String]) -> Vec<String> {
    let mut out = items.to_vec();
    out.sort();
    out.dedup();
    out
}
