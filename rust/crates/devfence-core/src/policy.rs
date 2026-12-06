//! Policy model, the checks of spec/policy.md, and the effective policy.

use crate::value::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Diag {
    pub severity: &'static str,
    pub code: &'static str,
    pub policy: String,
    pub pointer: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub path: String,
    pub kind: String,
    pub access: String,
    pub scope: String,
}

#[derive(Clone, Debug)]
pub struct Share {
    pub name: String,
    pub host_path: Option<String>,
    pub mode: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Direct {
    pub host: String,
    pub reason: String,
    pub approved_by: String,
    pub expires: String,
    pub ports: Vec<i64>,
}

/// One policy file after it has passed the schema.
#[derive(Default, Debug)]
pub struct Doc {
    pub name: String,
    pub env: String,
    pub serial: i64,
    pub extends: Vec<String>,
    pub has_constraints: bool,
    pub allow_direct_overlays: bool,
    pub forbid_sub: bool,
    pub has_proxy: bool,
    pub proxy_url: String,
    pub auth_type: String,
    pub ca_bundle: String,
    pub has_audit: bool,
    pub otlp: String,
    pub has_vm: bool,
    pub image: String,
    pub via: Option<Vec<String>>,
    pub direct: Option<Vec<Direct>>,
    pub shares: Option<Vec<Share>>,
    pub rules: Option<Vec<Rule>>,
    pub has_claude: bool,
    pub provider: String,
    pub model: Option<String>,
    pub min_ver: Option<String>,
    pub deny_tools: Option<Vec<String>>,
    pub herdr: Option<bool>,
    pub sim: Option<bool>,
}

fn text(v: &Value, key: &str) -> String {
    v.str(key).unwrap_or("").to_string()
}

impl Doc {
    pub fn new(root: &Value) -> Doc {
        let mut d = Doc::default();
        if let Some(meta) = root.obj("metadata") {
            d.name = text(meta, "name");
            d.env = text(meta, "environment");
            d.serial = meta.int("serial").unwrap_or(0);
            if let Some(ext) = meta.list("extends") {
                d.extends = ext
                    .iter()
                    .filter_map(|e| {
                        if let Value::Str(s) = e {
                            Some(s.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
            }
        }
        if let Some(c) = root.obj("constraints") {
            d.has_constraints = true;
            d.allow_direct_overlays = c.bool("allowDirectEgressOverlays").unwrap_or(false);
            d.forbid_sub = c.bool("forbidSubscription").unwrap_or(false);
        }
        if let Some(p) = root.obj("identityProxy") {
            d.has_proxy = true;
            d.proxy_url = text(p, "url");
            d.auth_type = p.obj("auth").map(|a| text(a, "type")).unwrap_or_default();
            d.ca_bundle = text(p, "caBundle");
        }
        if let Some(m) = root.obj("vm") {
            d.has_vm = true;
            d.image = text(m, "image");
        }
        if let Some(a) = root.obj("audit") {
            d.has_audit = true;
            d.otlp = text(a, "otlpEndpoint");
        }
        if let Some(e) = root.obj("egress") {
            d.via = e
                .list("viaProxy")
                .map(|items| items.iter().map(|i| text(i, "host")).collect());
            d.direct = e.list("direct").map(|items| {
                items
                    .iter()
                    .map(|m| {
                        let mut ports: Vec<i64> = m
                            .list("ports")
                            .map(|p| {
                                p.iter()
                                    .filter_map(|x| {
                                        if let Value::Int(i) = x {
                                            Some(*i)
                                        } else {
                                            None
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        ports.sort();
                        Direct {
                            host: text(m, "host"),
                            reason: text(m, "reason"),
                            approved_by: text(m, "approvedBy"),
                            expires: text(m, "expires"),
                            ports,
                        }
                    })
                    .collect()
            });
        }
        if let Some(f) = root.obj("filesystem") {
            d.shares = f.list("shares").map(|items| {
                items
                    .iter()
                    .map(|m| Share {
                        name: text(m, "name"),
                        host_path: m.str("hostPath").map(String::from),
                        mode: text(m, "mode"),
                    })
                    .collect()
            });
            d.rules = f.list("rules").map(|items| {
                items
                    .iter()
                    .map(|m| Rule {
                        path: text(m, "path"),
                        kind: text(m, "kind"),
                        access: text(m, "access"),
                        scope: m.str("scope").unwrap_or("all").to_string(),
                    })
                    .collect()
            });
        }
        if let Some(a) = root.obj("agents") {
            if let Some(c) = a.obj("claude") {
                d.has_claude = true;
                d.provider = text(c, "provider");
                d.model = c.str("model").map(String::from);
                d.min_ver = c.str("minimumVersion").map(String::from);
                d.deny_tools = c.list("denyTools").map(|t| {
                    t.iter()
                        .filter_map(|x| {
                            if let Value::Str(s) = x {
                                Some(s.clone())
                            } else {
                                None
                            }
                        })
                        .collect()
                });
            }
            d.herdr = a.obj("herdr").and_then(|h| h.bool("enabled"));
        }
        d.sim = root.obj("testRunner").and_then(|t| t.bool("simulator"));
        d
    }

    fn via_list(&self) -> &[String] {
        self.via.as_deref().unwrap_or(&[])
    }
    fn direct_list(&self) -> &[Direct] {
        self.direct.as_deref().unwrap_or(&[])
    }
    fn share_list(&self) -> &[Share] {
        self.shares.as_deref().unwrap_or(&[])
    }
    fn rule_list(&self) -> &[Rule] {
        self.rules.as_deref().unwrap_or(&[])
    }
}

pub const SHARE_ROOT: &str = "/Volumes/My Shared Files";

const RESERVED_PATHS: [&str; 8] = [
    "~/.claude",
    "~/.claude.json",
    "~/.config/devfence",
    "~/.ssh",
    "~/.aws",
    "~/Library/Keychains",
    "~/Library/Developer/CoreSimulator",
    "/private/var/tmp",
];

const SCOPES: [&str; 2] = ["agent", "test"];
const ACCESS_NAMES: [&str; 3] = ["none", "ro", "rw"];

fn rank(access: &str) -> usize {
    match access {
        "rw" => 2,
        "ro" => 1,
        _ => 0,
    }
}

fn in_scope(r: &Rule, scope: &str) -> bool {
    r.scope == "all" || r.scope == scope
}

fn scopes_overlap(a: &Rule, b: &Rule) -> bool {
    a.scope == "all" || b.scope == "all" || a.scope == b.scope
}

fn at_or_below(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn strictly_below(path: &str, parent: &str) -> bool {
    path.strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Applies "most specific path wins" for one scope.
fn access_at(rules: &[Rule], scope: &str, path: &str) -> String {
    let mut best: Option<&Rule> = None;
    for r in rules.iter().filter(|r| in_scope(r, scope)) {
        if (r.path == path || (r.kind == "dir" && strictly_below(path, &r.path)))
            && best.is_none_or(|b| r.path.len() > b.path.len())
        {
            best = Some(r);
        }
    }
    best.map_or("none".to_string(), |r| r.access.clone())
}

/// The access of the nearest parent dir rule, when there is one.
pub fn parent_access(rules: &[Rule], scope: &str, path: &str) -> Option<String> {
    let mut best: Option<&Rule> = None;
    for r in rules.iter().filter(|r| in_scope(r, scope)) {
        if r.kind == "dir"
            && strictly_below(path, &r.path)
            && best.is_none_or(|b| r.path.len() > b.path.len())
        {
            best = Some(r);
        }
    }
    best.map(|r| r.access.clone())
}

fn is_anthropic_host(h: &str) -> bool {
    ["anthropic.com", "claude.ai", "claude.com"]
        .iter()
        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

pub fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let number = |part: &str| {
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse::<u32>().ok()
        } else {
            None
        }
    };
    let (Some(y), Some(m), Some(d)) = (number(&s[0..4]), number(&s[5..7]), number(&s[8..10]))
    else {
        return false;
    };
    if !(1..=12).contains(&m) || d < 1 {
        return false;
    }
    let mut days = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
    if m == 2 && (y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)) {
        days = 29;
    }
    d <= days
}

/// The region of a `bedrock-runtime.<region>.amazonaws.com` host.
pub fn bedrock_region(host: &str) -> Option<&str> {
    let region = host
        .strip_prefix("bedrock-runtime.")?
        .strip_suffix(".amazonaws.com")?;
    let ok = !region.is_empty()
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then_some(region)
}

pub fn bedrock_hosts(hosts: &[String]) -> Vec<&String> {
    hosts
        .iter()
        .filter(|h| bedrock_region(h).is_some())
        .collect()
}

#[derive(Default)]
pub struct Checker {
    pub diags: Vec<Diag>,
    /// The serial record, when --min-serials was given and the file is valid.
    pub serials: Option<std::collections::BTreeMap<String, i64>>,
    /// Name and serial of the policies that were read, for policy accept.
    pub read: Vec<(String, i64)>,
}

fn idx(prefix: &str, i: usize, suffix: &str) -> String {
    format!("{prefix}/{i}{suffix}")
}

impl Checker {
    pub fn add(
        &mut self,
        severity: &'static str,
        code: &'static str,
        policy: &str,
        pointer: &str,
        message: &str,
    ) {
        self.diags.push(Diag {
            severity,
            code,
            policy: policy.to_string(),
            pointer: pointer.to_string(),
            message: message.to_string(),
        });
    }

    pub fn error_count(&self) -> usize {
        self.diags.iter().filter(|d| d.severity == "error").count()
    }

    /// The checks of policy.md steps 4 and 5 that look at one file.
    pub fn own_checks(&mut self, d: &Doc, base: Option<&Doc>) {
        let name = d.name.clone();
        let mut e = |code: &'static str, pointer: String, message: &str| {
            self.add("error", code, &name, &pointer, message)
        };
        let mut provider = d.provider.as_str();
        let mut forbid = d.forbid_sub;
        let mut shares = d.share_list();
        if let Some(b) = base {
            forbid = b.forbid_sub;
            if !d.has_claude && b.has_claude {
                provider = b.provider.as_str();
            }
            if d.shares.is_none() {
                shares = b.share_list();
            }
        }
        let mut seen_via = BTreeSet::new();
        for (i, h) in d.via_list().iter().enumerate() {
            if !seen_via.insert(h.as_str()) {
                e(
                    "DF-P022",
                    idx("/egress/viaProxy", i, "/host"),
                    "host is listed twice",
                );
            }
            if provider == "bedrock" && is_anthropic_host(h) {
                e(
                    "DF-P050",
                    idx("/egress/viaProxy", i, "/host"),
                    "Anthropic or Claude host listed while the provider is Bedrock",
                );
            }
        }
        let mut seen_direct = BTreeSet::new();
        for (i, x) in d.direct_list().iter().enumerate() {
            if !seen_direct.insert(x.host.as_str()) || seen_via.contains(x.host.as_str()) {
                e(
                    "DF-P022",
                    idx("/egress/direct", i, "/host"),
                    "host is listed twice",
                );
            }
            if !valid_date(&x.expires) {
                e(
                    "DF-P023",
                    idx("/egress/direct", i, "/expires"),
                    "expires is not a real date",
                );
            }
            if provider == "bedrock" && is_anthropic_host(&x.host) {
                e(
                    "DF-P050",
                    idx("/egress/direct", i, "/host"),
                    "Anthropic or Claude host listed while the provider is Bedrock",
                );
            }
        }
        let mut seen_share = BTreeSet::new();
        for (i, s) in d.share_list().iter().enumerate() {
            if !seen_share.insert(s.name.as_str()) {
                e(
                    "DF-P034",
                    idx("/filesystem/shares", i, "/name"),
                    "share name is listed twice",
                );
            }
        }
        let rules = d.rule_list();
        for (i, r) in rules.iter().enumerate() {
            if r.access == "rw"
                && shares.iter().any(|s| {
                    s.mode == "ro" && at_or_below(&r.path, &format!("{SHARE_ROOT}/{}", s.name))
                })
            {
                e(
                    "DF-P031",
                    idx("/filesystem/rules", i, "/access"),
                    "read-write rule inside a read-only share",
                );
            }
            if rules[..i]
                .iter()
                .any(|other| other.path == r.path && scopes_overlap(other, r))
            {
                e(
                    "DF-P032",
                    idx("/filesystem/rules", i, "/path"),
                    "path is listed twice in one scope",
                );
            }
            if RESERVED_PATHS
                .iter()
                .any(|reserved| at_or_below(&r.path, reserved))
            {
                e(
                    "DF-P038",
                    idx("/filesystem/rules", i, "/path"),
                    "path is managed by devfence",
                );
            }
            if r.access != "none"
                && SCOPES.iter().any(|scope| {
                    in_scope(r, scope)
                        && parent_access(rules, scope, &r.path).as_deref() == Some("none")
                })
            {
                e(
                    "DF-P037",
                    idx("/filesystem/rules", i, "/access"),
                    "grant below a denied folder",
                );
            }
        }
        if d.has_claude && d.provider == "subscription" {
            if forbid {
                e(
                    "DF-P040",
                    "/agents/claude/provider".into(),
                    "subscription provider is forbidden by the baseline",
                );
            }
            if d.env != "development" {
                e(
                    "DF-P041",
                    "/agents/claude/provider".into(),
                    "subscription provider needs a development environment",
                );
            }
        }
        if base.is_none() && d.has_claude && d.provider == "bedrock" {
            if d.model.is_none() {
                e(
                    "DF-P044",
                    "/agents/claude".into(),
                    "bedrock provider needs a model",
                );
            }
            if bedrock_hosts(d.via_list()).len() != 1 {
                e(
                    "DF-P046",
                    "/agents/claude".into(),
                    "bedrock provider needs exactly one bedrock-runtime host in egress.viaProxy",
                );
            }
        }
    }

    /// The checks that compare an overlay with its baseline.
    pub fn overlay_checks(&mut self, o: &Doc, b: &Doc) {
        let name = o.name.clone();
        let mut e = |code: &'static str, pointer: String, message: &str| {
            self.add("error", code, &name, &pointer, message)
        };
        if o.env != b.env {
            e(
                "DF-P014",
                "/metadata/environment".into(),
                "environment differs from the baseline",
            );
        }
        for (set, pointer) in [
            (o.has_constraints, "/constraints"),
            (o.has_proxy, "/identityProxy"),
            (o.has_audit, "/audit"),
            (o.has_vm, "/vm"),
        ] {
            if set {
                e(
                    "DF-P011",
                    pointer.into(),
                    "only a baseline may set this section",
                );
            }
        }
        for (i, h) in o.via_list().iter().enumerate() {
            if !b.via_list().contains(h) {
                e(
                    "DF-P020",
                    idx("/egress/viaProxy", i, "/host"),
                    "host is not in the baseline",
                );
            }
        }
        if !b.allow_direct_overlays {
            for (i, x) in o.direct_list().iter().enumerate() {
                if !b.direct_list().contains(x) {
                    e(
                        "DF-P021",
                        idx("/egress/direct", i, ""),
                        "the baseline does not allow overlays to add direct egress",
                    );
                }
            }
        }
        match &o.shares {
            Some(shares) => {
                for (i, s) in shares.iter().enumerate() {
                    let known = b.share_list().iter().find(|bs| bs.name == s.name);
                    if known.is_none_or(|bs| s.mode == "rw" && bs.mode == "ro") {
                        e(
                            "DF-P033",
                            idx("/filesystem/shares", i, ""),
                            "share is not in the baseline, or has a wider mode",
                        );
                    }
                    if s.host_path.is_none() && !known.is_some_and(|bs| bs.host_path.is_some()) {
                        e(
                            "DF-P035",
                            idx("/filesystem/shares", i, ""),
                            "share has no hostPath",
                        );
                    }
                }
            }
            None => {
                if b.share_list().iter().any(|s| s.host_path.is_none()) {
                    e(
                        "DF-P035",
                        "/metadata/extends/0".into(),
                        "a baseline share has no hostPath and the overlay sets none",
                    );
                }
            }
        }
        for (i, r) in o.rule_list().iter().enumerate() {
            if SCOPES.iter().any(|scope| {
                in_scope(r, scope)
                    && rank(&access_at(b.rule_list(), scope, &r.path)) < rank(&r.access)
            }) {
                e(
                    "DF-P030",
                    idx("/filesystem/rules", i, "/access"),
                    "rule grants more than the baseline",
                );
            }
            if b.rule_list()
                .iter()
                .any(|br| br.path == r.path && scopes_overlap(br, r) && br.kind != r.kind)
            {
                e(
                    "DF-P036",
                    idx("/filesystem/rules", i, "/kind"),
                    "kind differs from the baseline rule for this path",
                );
            }
        }
        if o.has_claude {
            if !b.has_claude || o.provider != b.provider {
                e(
                    "DF-P043",
                    "/agents/claude/provider".into(),
                    "an overlay cannot change the provider",
                );
            }
            if o.model.is_some() && o.model != b.model {
                e(
                    "DF-P043",
                    "/agents/claude/model".into(),
                    "an overlay cannot change the model",
                );
            }
            if o.min_ver.is_some() && o.min_ver != b.min_ver {
                e(
                    "DF-P043",
                    "/agents/claude/minimumVersion".into(),
                    "an overlay cannot change the minimum version",
                );
            }
            if let Some(tools) = &o.deny_tools {
                if b.deny_tools
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .any(|t| !tools.contains(t))
                {
                    e(
                        "DF-P042",
                        "/agents/claude/denyTools".into(),
                        "overlay drops a tool the baseline denies",
                    );
                }
            }
        }
        if o.herdr == Some(true) && b.herdr != Some(true) {
            e(
                "DF-P045",
                "/agents/herdr/enabled".into(),
                "an overlay cannot turn herdr on",
            );
        }
        if o.sim == Some(true) && b.sim != Some(true) {
            e(
                "DF-P045",
                "/testRunner/simulator".into(),
                "an overlay cannot turn the Simulator grants on",
            );
        }
        if o.via.is_some()
            && b.has_claude
            && b.provider == "bedrock"
            && bedrock_hosts(o.via_list()).len() != 1
        {
            e(
                "DF-P046",
                "/egress/viaProxy".into(),
                "bedrock provider needs exactly one bedrock-runtime host",
            );
        }
    }

    /// Builds the effective policy and adds the expiry warnings.
    pub fn resolve(&mut self, o: Option<&Doc>, b: &Doc, now: &str) -> Effective {
        let top = o.unwrap_or(b);
        let mut eff = Effective {
            name: top.name.clone(),
            via: b.via_list().to_vec(),
            direct: Vec::new(),
            shares: b.share_list().to_vec(),
            agent_rules: effective_rules(o, b, "agent"),
            test_rules: effective_rules(o, b, "test"),
            has_proxy: b.has_proxy,
            proxy_url: b.proxy_url.clone(),
            auth_type: b.auth_type.clone(),
            ca_bundle: b.ca_bundle.clone(),
            otlp: b.otlp.clone(),
            image: b.image.clone(),
            has_claude: b.has_claude,
            provider: b.provider.clone(),
            model: b.model.clone().unwrap_or_default(),
            min_ver: b.min_ver.clone().unwrap_or_default(),
            deny_tools: b.deny_tools.clone().unwrap_or_default(),
            sim: b.sim == Some(true),
        };
        let mut direct_owner = b;
        if let Some(o) = o {
            if let Some(via) = &o.via {
                eff.via = via.clone();
            }
            if o.direct.is_some() {
                direct_owner = o;
            }
            if let Some(shares) = &o.shares {
                eff.shares = shares
                    .iter()
                    .map(|s| {
                        let mut s = s.clone();
                        if s.host_path.is_none() {
                            s.host_path = b
                                .share_list()
                                .iter()
                                .find(|bs| bs.name == s.name)
                                .and_then(|bs| bs.host_path.clone());
                        }
                        s
                    })
                    .collect();
            }
            if o.has_claude {
                if let Some(tools) = &o.deny_tools {
                    eff.deny_tools = tools.clone();
                }
            }
            if let Some(sim) = o.sim {
                eff.sim = sim;
            }
        }
        for (i, x) in direct_owner.direct_list().iter().enumerate() {
            if x.expires.as_str() < now {
                let message = format!("entry expired on {} and was dropped", x.expires);
                self.add(
                    "warning",
                    "DF-W001",
                    &direct_owner.name,
                    &idx("/egress/direct", i, ""),
                    &message,
                );
            } else {
                eff.direct.push(x.clone());
            }
        }
        eff
    }
}

/// The policy that gets rendered.
pub struct Effective {
    pub name: String,
    pub via: Vec<String>,
    pub direct: Vec<Direct>,
    pub shares: Vec<Share>,
    pub agent_rules: Vec<Rule>,
    pub test_rules: Vec<Rule>,
    pub has_proxy: bool,
    pub proxy_url: String,
    pub auth_type: String,
    pub ca_bundle: String,
    pub otlp: String,
    pub image: String,
    pub has_claude: bool,
    pub provider: String,
    pub model: String,
    pub min_ver: String,
    pub deny_tools: Vec<String>,
    pub sim: bool,
}

fn effective_rules(o: Option<&Doc>, b: &Doc, scope: &str) -> Vec<Rule> {
    let mut kinds: BTreeMap<String, String> = BTreeMap::new();
    for r in b.rule_list().iter().filter(|r| in_scope(r, scope)) {
        kinds.insert(r.path.clone(), r.kind.clone());
    }
    let mut overlay_rules = b.rule_list();
    if let Some(rules) = o.and_then(|o| o.rules.as_deref()) {
        overlay_rules = rules;
        for r in rules.iter().filter(|r| in_scope(r, scope)) {
            kinds.insert(r.path.clone(), r.kind.clone());
        }
    }
    let mut kept: Vec<Rule> = Vec::new();
    for (path, kind) in kinds {
        let level = rank(&access_at(b.rule_list(), scope, &path)).min(rank(&access_at(
            overlay_rules,
            scope,
            &path,
        )));
        let access = ACCESS_NAMES[level];
        let inherited = parent_access(&kept, scope, &path).unwrap_or_else(|| "none".to_string());
        if access != inherited {
            kept.push(Rule {
                path,
                kind,
                access: access.to_string(),
                scope: "all".to_string(),
            });
        }
    }
    kept
}
