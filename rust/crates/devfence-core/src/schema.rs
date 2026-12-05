//! Interprets the subset of JSON Schema 2020-12 that spec/policy.schema.json uses and
//! collects the failing instance locations.

use crate::value::{canonical_json, Value};
use regex::Regex;
use std::collections::{BTreeSet, HashMap};

struct Check<'a> {
    root: &'a Value,
    failures: BTreeSet<String>,
    patterns: HashMap<String, Regex>,
}

fn escape_pointer(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Int(_) => "integer",
        Value::Str(_) => "string",
        Value::Arr(_) => "array",
        Value::Obj(_) => "object",
    }
}

impl Check<'_> {
    fn matches(&mut self, pattern: &str, text: &str) -> bool {
        if !self.patterns.contains_key(pattern) {
            self.patterns.insert(
                pattern.to_string(),
                Regex::new(pattern).expect("schema pattern"),
            );
        }
        self.patterns[pattern].is_match(text)
    }

    fn valid(&mut self, schema: &Value, inst: &Value, ptr: &str, record: bool) -> bool {
        let mut ok = true;
        let mut failed = false;
        if let Some(reference) = schema.str("$ref") {
            let name = reference.trim_start_matches("#/$defs/");
            let root = self.root;
            let target = root
                .obj("$defs")
                .and_then(|d| d.obj(name))
                .expect("schema $ref");
            if !self.valid(target, inst, ptr, record) {
                ok = false;
            }
        }
        if let Some(t) = schema.str("type") {
            if type_of(inst) != t {
                if record {
                    self.failures.insert(ptr.to_string());
                }
                return false;
            }
        }
        if let Some(want) = schema.get("const") {
            if canonical_json(want) != canonical_json(inst) {
                failed = true;
            }
        }
        if let Some(options) = schema.list("enum") {
            if !options
                .iter()
                .any(|o| canonical_json(o) == canonical_json(inst))
            {
                failed = true;
            }
        }
        if let Some(sub) = schema.obj("not") {
            if self.valid(sub, inst, ptr, false) {
                failed = true;
            }
        }
        match inst {
            Value::Str(text) => {
                if let Some(p) = schema.str("pattern") {
                    if !self.matches(p, text) {
                        failed = true;
                    }
                }
                let length = text.chars().count() as i64;
                if schema.int("maxLength").is_some_and(|n| length > n)
                    || schema.int("minLength").is_some_and(|n| length < n)
                {
                    failed = true;
                }
            }
            Value::Int(i) => {
                if schema.int("minimum").is_some_and(|n| *i < n)
                    || schema.int("maximum").is_some_and(|n| *i > n)
                {
                    failed = true;
                }
            }
            Value::Arr(items) => {
                let length = items.len() as i64;
                if schema.int("maxItems").is_some_and(|n| length > n)
                    || schema.int("minItems").is_some_and(|n| length < n)
                {
                    failed = true;
                }
                if schema.bool("uniqueItems") == Some(true) {
                    let mut seen = BTreeSet::new();
                    if !items.iter().all(|e| seen.insert(canonical_json(e))) {
                        failed = true;
                    }
                }
                if let Some(sub) = schema.obj("items") {
                    for (i, item) in items.iter().enumerate() {
                        if !self.valid(sub, item, &format!("{ptr}/{i}"), record) {
                            ok = false;
                        }
                    }
                }
            }
            Value::Obj(map) => {
                if let Some(required) = schema.list("required") {
                    for r in required {
                        if let Value::Str(name) = r {
                            if !map.contains_key(name) {
                                failed = true;
                            }
                        }
                    }
                }
                let props = schema.obj("properties");
                for (key, item) in map {
                    match props.and_then(|p| p.obj(key)) {
                        Some(sub) => {
                            if !self.valid(
                                sub,
                                item,
                                &format!("{ptr}/{}", escape_pointer(key)),
                                record,
                            ) {
                                ok = false;
                            }
                        }
                        None => {
                            if schema.bool("additionalProperties") == Some(false) {
                                failed = true;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if failed {
            ok = false;
            if record {
                self.failures.insert(ptr.to_string());
            }
        }
        ok
    }
}

/// Returns the failing instance locations.
pub fn schema_failures(schema: &Value, inst: &Value) -> Vec<String> {
    let mut check = Check {
        root: schema,
        failures: BTreeSet::new(),
        patterns: HashMap::new(),
    };
    check.valid(schema, inst, "", true);
    check.failures.into_iter().collect()
}
