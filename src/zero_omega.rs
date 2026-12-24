//! ZeroOmega-compatible proxy profile & rule-switching engine (PLAN-051, Design 36).
//!
//! Replicates the core capabilities of <https://github.com/zero-peak/ZeroOmega>
//! with zero new external crates:
//! - 7 profile types: `DirectProfile`, `SystemProfile`, `FixedProfile` (with
//!   per-protocol HTTP/HTTPS/FTP/fallback endpoints + bypass list), `PacProfile`,
//!   `SwitchProfile`, `RuleListProfile` (AutoProxy/GFWList plaintext or Base64,
//!   including `@@` whitelist rules), and `VirtualProfile`.
//! - 6 condition types: `HostWildcardCondition`, `HostRegexCondition`,
//!   `UrlWildcardCondition`, `UrlRegexCondition`, `BypassCondition`, `FalseCondition`.
//! - Safe, cycle-guarded URL match tester (`resolve_url`).
//! - Complete JS-escaped `FindProxyForURL(url, host)` PAC compiler backed by
//!   `ProxyManager::PacScript` and host-owned `LocalPacServer`.
//! - Standard ZeroOmega `.bak` (`schemaVersion: 2`) JSON import & export.

use crate::proxy_manager::{ProxyConfig, ProxyEndpoint, ProxyScheme};
use auto_host_runtime::state_file::atomic_write;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub const ZERO_OMEGA_PLUGIN_ID: &str = "autoscape.zero-omega";
pub const MAX_RESOLVE_DEPTH: usize = 16;
const MAX_REGEX_STEPS: usize = 4_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmegaProxyServer {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
}

impl OmegaProxyServer {
    pub fn to_endpoint(&self) -> ProxyEndpoint {
        ProxyEndpoint {
            scheme: self.scheme,
            host: self.host.clone(),
            port: self.port,
        }
    }

    pub fn pac_directive(&self) -> String {
        format!("{} {}:{}", self.scheme.pac_keyword(), self.host, self.port)
    }

    fn to_bak_json(&self) -> Value {
        json!({
            "scheme": self.scheme.cli_scheme(),
            "host": self.host,
            "port": self.port,
        })
    }

    fn from_bak_json(v: &Value) -> Option<Self> {
        let scheme_s = v.get("scheme")?.as_str()?.to_ascii_lowercase();
        let scheme = match scheme_s.as_str() {
            "http" => ProxyScheme::Http,
            "https" => ProxyScheme::Https,
            "socks4" => ProxyScheme::Socks4,
            "socks5" | "socks" => ProxyScheme::Socks5,
            _ => return None,
        };
        let host = v.get("host")?.as_str()?.trim().to_string();
        let port = v.get("port")?.as_u64().and_then(|p| u16::try_from(p).ok())?;
        if host.is_empty() || port == 0 {
            return None;
        }
        Some(Self { scheme, host, port })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "conditionType")]
pub enum OmegaCondition {
    HostWildcardCondition { pattern: String },
    HostRegexCondition { pattern: String },
    UrlWildcardCondition { pattern: String },
    UrlRegexCondition { pattern: String },
    BypassCondition { pattern: String },
    FalseCondition,
}

impl OmegaCondition {
    pub fn describe(&self) -> String {
        match self {
            Self::HostWildcardCondition { pattern } => format!("HostWildcard({pattern})"),
            Self::HostRegexCondition { pattern } => format!("HostRegex({pattern})"),
            Self::UrlWildcardCondition { pattern } => format!("UrlWildcard({pattern})"),
            Self::UrlRegexCondition { pattern } => format!("UrlRegex({pattern})"),
            Self::BypassCondition { pattern } => format!("Bypass({pattern})"),
            Self::FalseCondition => "False".into(),
        }
    }

    pub fn condition_kind_label(&self) -> &'static str {
        match self {
            Self::HostWildcardCondition { .. } => "通配",
            Self::HostRegexCondition { .. } => "正则",
            Self::UrlWildcardCondition { .. } => "URL通配",
            Self::UrlRegexCondition { .. } => "URL正则",
            Self::BypassCondition { .. } => "绕过",
            Self::FalseCondition => "禁用",
        }
    }

    pub fn condition_pattern(&self) -> &str {
        match self {
            Self::HostWildcardCondition { pattern }
            | Self::HostRegexCondition { pattern }
            | Self::UrlWildcardCondition { pattern }
            | Self::UrlRegexCondition { pattern }
            | Self::BypassCondition { pattern } => pattern.as_str(),
            Self::FalseCondition => "",
        }
    }

    pub fn matches(&self, url: &str, host: &str) -> bool {
        let h = host.to_ascii_lowercase();
        match self {
            Self::HostWildcardCondition { pattern } => host_wildcard_match(pattern, &h),
            Self::HostRegexCondition { pattern } => simple_regex_match(pattern, &h),
            Self::UrlWildcardCondition { pattern } => wildcard_match(pattern, url),
            Self::UrlRegexCondition { pattern } => simple_regex_match(pattern, url),
            Self::BypassCondition { pattern } => bypass_match(pattern, &h),
            Self::FalseCondition => false,
        }
    }

    fn to_js_expr(&self) -> String {
        match self {
            Self::HostWildcardCondition { pattern } => {
                let p = pattern.trim().to_ascii_lowercase();
                if p == "*" {
                    return "true".into();
                }
                if let Some(suffix) = p.strip_prefix("*.") {
                    let esc = js_string_literal(suffix);
                    let dot_esc = js_string_literal(&format!(".{suffix}"));
                    format!("(h === {esc} || h.endsWith({dot_esc}))")
                } else if let Some(suffix) = p.strip_prefix("**.") {
                    let esc = js_string_literal(suffix);
                    let dot_esc = js_string_literal(&format!(".{suffix}"));
                    format!("(h === {esc} || h.endsWith({dot_esc}))")
                } else if p.contains('*') || p.contains('?') {
                    format!("shExpMatch(h, {})", js_string_literal(&p))
                } else {
                    format!("h === {}", js_string_literal(&p))
                }
            }
            Self::HostRegexCondition { pattern } => {
                format!("(new RegExp({}, 'i')).test(h)", js_string_literal(pattern))
            }
            Self::UrlWildcardCondition { pattern } => {
                format!("shExpMatch(url, {})", js_string_literal(pattern))
            }
            Self::UrlRegexCondition { pattern } => {
                format!("(new RegExp({}, 'i')).test(url)", js_string_literal(pattern))
            }
            Self::BypassCondition { pattern } => {
                let p = pattern.trim().to_ascii_lowercase();
                if p == "<local>" {
                    "isPlainHostName(h)".into()
                } else if p.contains('*') || p.contains('?') {
                    format!("shExpMatch(h, {})", js_string_literal(&p))
                } else {
                    format!("h === {}", js_string_literal(&p))
                }
            }
            Self::FalseCondition => "false".into(),
        }
    }

    fn to_bak_json(&self) -> Value {
        match self {
            Self::HostWildcardCondition { pattern } => {
                json!({ "conditionType": "HostWildcardCondition", "pattern": pattern })
            }
            Self::HostRegexCondition { pattern } => {
                json!({ "conditionType": "HostRegexCondition", "pattern": pattern })
            }
            Self::UrlWildcardCondition { pattern } => {
                json!({ "conditionType": "UrlWildcardCondition", "pattern": pattern })
            }
            Self::UrlRegexCondition { pattern } => {
                json!({ "conditionType": "UrlRegexCondition", "pattern": pattern })
            }
            Self::BypassCondition { pattern } => {
                json!({ "conditionType": "BypassCondition", "pattern": pattern })
            }
            Self::FalseCondition => json!({ "conditionType": "FalseCondition" }),
        }
    }

    fn from_bak_json(v: &Value) -> Option<Self> {
        let ct = v.get("conditionType")?.as_str()?;
        let pat = v
            .get("pattern")
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string();
        match ct {
            "HostWildcardCondition" => Some(Self::HostWildcardCondition { pattern: pat }),
            "HostRegexCondition" => Some(Self::HostRegexCondition { pattern: pat }),
            "UrlWildcardCondition" => Some(Self::UrlWildcardCondition { pattern: pat }),
            "UrlRegexCondition" => Some(Self::UrlRegexCondition { pattern: pat }),
            "BypassCondition" => Some(Self::BypassCondition { pattern: pat }),
            "FalseCondition" => Some(Self::FalseCondition),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmegaSwitchRule {
    pub condition: OmegaCondition,
    pub profile_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "profileType")]
pub enum OmegaProfile {
    DirectProfile {
        name: String,
        #[serde(default = "default_color_gray")]
        color: String,
    },
    SystemProfile {
        name: String,
        #[serde(default = "default_color_slate")]
        color: String,
    },
    FixedProfile {
        name: String,
        #[serde(default = "default_color_blue")]
        color: String,
        #[serde(default)]
        fallback_proxy: Option<OmegaProxyServer>,
        #[serde(default)]
        proxy_for_http: Option<OmegaProxyServer>,
        #[serde(default)]
        proxy_for_https: Option<OmegaProxyServer>,
        #[serde(default)]
        proxy_for_ftp: Option<OmegaProxyServer>,
        #[serde(default)]
        bypass_list: Vec<String>,
    },
    PacProfile {
        name: String,
        #[serde(default = "default_color_teal")]
        color: String,
        #[serde(default)]
        pac_url: String,
        #[serde(default)]
        pac_script: String,
    },
    SwitchProfile {
        name: String,
        #[serde(default = "default_color_purple")]
        color: String,
        default_profile_name: String,
        #[serde(default)]
        rules: Vec<OmegaSwitchRule>,
    },
    RuleListProfile {
        name: String,
        #[serde(default = "default_color_amber")]
        color: String,
        #[serde(default = "default_rule_format")]
        format: String,
        #[serde(default)]
        source_url: String,
        #[serde(default)]
        rule_list: String,
        match_profile_name: String,
        default_profile_name: String,
    },
    VirtualProfile {
        name: String,
        #[serde(default = "default_color_slate")]
        color: String,
        default_profile_name: String,
    },
}

fn default_color_gray() -> String {
    "#9ca3af".into()
}
fn default_color_slate() -> String {
    "#64748b".into()
}
fn default_color_blue() -> String {
    "#3b82f6".into()
}
fn default_color_teal() -> String {
    "#14b8a6".into()
}
fn default_color_purple() -> String {
    "#8b5cf6".into()
}
fn default_color_amber() -> String {
    "#f59e0b".into()
}
fn default_rule_format() -> String {
    "AutoProxy".into()
}

impl OmegaProfile {
    pub fn name(&self) -> &str {
        match self {
            Self::DirectProfile { name, .. }
            | Self::SystemProfile { name, .. }
            | Self::FixedProfile { name, .. }
            | Self::PacProfile { name, .. }
            | Self::SwitchProfile { name, .. }
            | Self::RuleListProfile { name, .. }
            | Self::VirtualProfile { name, .. } => name,
        }
    }

    pub fn profile_type(&self) -> &'static str {
        match self {
            Self::DirectProfile { .. } => "DirectProfile",
            Self::SystemProfile { .. } => "SystemProfile",
            Self::FixedProfile { .. } => "FixedProfile",
            Self::PacProfile { .. } => "PacProfile",
            Self::SwitchProfile { .. } => "SwitchProfile",
            Self::RuleListProfile { .. } => "RuleListProfile",
            Self::VirtualProfile { .. } => "VirtualProfile",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmegaMatchResult {
    pub url: String,
    pub host: String,
    pub active_profile: String,
    pub resolved_profile: String,
    pub proxy_directive: String,
    pub matched_rule_index: Option<usize>,
    pub matched_condition: Option<String>,
}

// ---------------------------------------------------------------------------
// Pattern Matchers, Base64 & AutoProxy RuleList Parser (zero new crates)
// ---------------------------------------------------------------------------

fn js_string_literal(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

pub fn extract_url_host(url: &str) -> String {
    let without_scheme = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .map(|s| format!("{s}]"))
            .unwrap_or_default()
    } else {
        host_port
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// Normalizes a URL, hostname, or wildcard into a friendly ZeroOmega host pattern.
/// - `"https://www.reddit.com/r/rust"` / `"www.reddit.com"` -> `"*.reddit.com"`
/// - `"*.redd.it"` -> `"*.redd.it"`
/// - `"127.0.0.1"` / `"[::1]"` -> exact IP literal
/// - `"www.com"` -> `"*.www.com"`
pub fn suggest_domain_pattern(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    let extracted = if trimmed.contains("://") {
        extract_url_host(trimmed)
    } else {
        trimmed
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let clean = if extracted.starts_with('[') {
        extracted
    } else {
        extracted.split(':').next().unwrap_or("").to_string()
    };
    let clean = clean.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return String::new();
    }
    if clean.starts_with("*.") || clean.starts_with("**") || clean.contains('*') {
        return clean;
    }
    if clean.starts_with('[') || clean.parse::<std::net::IpAddr>().is_ok() {
        return clean;
    }
    let stripped = match clean.strip_prefix("www.") {
        Some(rest) if rest.contains('.') => rest,
        _ => clean.as_str(),
    };
    format!("*.{stripped}")
}

/// PLAN-066: Collapses a failed subresource hostname to its registrable wildcard
/// pattern matching Chrome ZeroOmega (e.g. `i.redd.it` -> `*.redd.it`,
/// `styles.redditmedia.com` -> `*.redditmedia.com`, `a.b.co.uk` -> `*.b.co.uk`).
pub fn suggest_registrable_pattern(raw: &str) -> String {
    let base = suggest_domain_pattern(raw);
    let Some(host) = base.strip_prefix("*.") else {
        return base;
    };
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return base;
    }
    let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    let take_n = if matches!(
        last_two.as_str(),
        "co.uk"
            | "org.uk"
            | "ac.uk"
            | "gov.uk"
            | "com.cn"
            | "net.cn"
            | "org.cn"
            | "gov.cn"
            | "edu.cn"
            | "co.jp"
            | "ne.jp"
            | "or.jp"
            | "com.au"
            | "net.au"
            | "org.au"
            | "com.hk"
            | "com.tw"
            | "co.kr"
            | "com.sg"
            | "com.br"
    ) {
        3
    } else {
        2
    };
    if labels.len() <= take_n {
        base
    } else {
        format!("*.{}", labels[labels.len() - take_n..].join("."))
    }
}

pub fn build_condition(cond_type: &str, raw_pattern: &str) -> Result<OmegaCondition, String> {
    let trimmed = raw_pattern.trim();
    match cond_type.trim() {
        "HostRegexCondition" => {
            if trimmed.is_empty() {
                return Err("域名正则不能为空".into());
            }
            Ok(OmegaCondition::HostRegexCondition {
                pattern: trimmed.to_string(),
            })
        }
        "UrlWildcardCondition" => {
            if trimmed.is_empty() {
                return Err("URL 通配符不能为空".into());
            }
            Ok(OmegaCondition::UrlWildcardCondition {
                pattern: trimmed.to_string(),
            })
        }
        "UrlRegexCondition" => {
            if trimmed.is_empty() {
                return Err("URL 正则不能为空".into());
            }
            Ok(OmegaCondition::UrlRegexCondition {
                pattern: trimmed.to_string(),
            })
        }
        "BypassCondition" => {
            if trimmed.is_empty() {
                return Err("绕过规则不能为空".into());
            }
            Ok(OmegaCondition::BypassCondition {
                pattern: trimmed.to_string(),
            })
        }
        "FalseCondition" => Ok(OmegaCondition::FalseCondition),
        _ => {
            let pattern = suggest_domain_pattern(trimmed);
            if pattern.is_empty() {
                return Err("域名不能为空".into());
            }
            Ok(OmegaCondition::HostWildcardCondition { pattern })
        }
    }
}

pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_ti) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn host_wildcard_match(pattern: &str, host: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let h = host.trim().to_ascii_lowercase();
    if p == "*" {
        return true;
    }
    if let Some(suffix) = p.strip_prefix("*.") {
        return h == suffix || h.ends_with(&format!(".{suffix}"));
    }
    if let Some(suffix) = p.strip_prefix("**.") {
        return h == suffix || h.ends_with(&format!(".{suffix}"));
    }
    wildcard_match(&p, &h)
}

pub fn bypass_match(pattern: &str, host: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let h = host.trim().to_ascii_lowercase();
    if p == "<local>" {
        return !h.contains('.') || h == "localhost";
    }
    host_wildcard_match(&p, &h)
}

/// Safe bounded regex matcher supporting `|`, `^`, `$`, `.`, `*`, `+`, `?`,
/// `\d`, `\w`, `\s`, escaped literals, and `[...]` character classes.
pub fn simple_regex_match(pattern: &str, text: &str) -> bool {
    let mut steps = 0usize;
    for branch in split_top_level_alternation(pattern) {
        let p_chars: Vec<char> = branch.to_ascii_lowercase().chars().collect();
        let t_chars: Vec<char> = text.to_ascii_lowercase().chars().collect();
        if let Some(rest) = p_chars.strip_prefix(&['^']) {
            if regex_here(rest, &t_chars, 0, 0, &mut steps) {
                return true;
            }
        } else {
            for start in 0..=t_chars.len() {
                if regex_here(&p_chars, &t_chars, 0, start, &mut steps) {
                    return true;
                }
                if steps > MAX_REGEX_STEPS {
                    return false;
                }
            }
        }
    }
    false
}

fn split_top_level_alternation(pat: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut in_class = false;
    let mut escaped = false;
    for (idx, ch) in pat.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '[' {
            in_class = true;
        } else if ch == ']' {
            in_class = false;
        } else if ch == '|' && !in_class {
            out.push(&pat[start..idx]);
            start = idx + 1;
        }
    }
    out.push(&pat[start..]);
    out
}

fn atom_len(p: &[char], pi: usize) -> usize {
    match p[pi] {
        '\\' if pi + 1 < p.len() => 2,
        '[' => {
            let mut j = pi + 1;
            while j < p.len() && p[j] != ']' {
                if p[j] == '\\' && j + 1 < p.len() {
                    j += 2;
                } else {
                    j += 1;
                }
            }
            if j < p.len() {
                j - pi + 1
            } else {
                1
            }
        }
        _ => 1,
    }
}

fn match_atom(atom: &[char], ch: char) -> bool {
    if atom.len() == 1 {
        return atom[0] == '.' || atom[0] == ch;
    }
    if atom[0] == '\\' {
        return match atom[1] {
            'd' => ch.is_ascii_digit(),
            'w' => ch.is_ascii_alphanumeric() || ch == '_',
            's' => ch.is_whitespace(),
            lit => lit == ch,
        };
    }
    if atom[0] == '[' && atom.last() == Some(&']') {
        let inner = &atom[1..atom.len() - 1];
        let (neg, body) = if inner.first() == Some(&'^') {
            (true, &inner[1..])
        } else {
            (false, inner)
        };
        let mut i = 0usize;
        let mut hit = false;
        while i < body.len() {
            if i + 2 < body.len() && body[i + 1] == '-' {
                if ch >= body[i] && ch <= body[i + 2] {
                    hit = true;
                }
                i += 3;
            } else {
                if body[i] == ch {
                    hit = true;
                }
                i += 1;
            }
        }
        return if neg { !hit } else { hit };
    }
    false
}

fn regex_here(p: &[char], t: &[char], pi: usize, ti: usize, steps: &mut usize) -> bool {
    *steps += 1;
    if *steps > MAX_REGEX_STEPS {
        return false;
    }
    if pi >= p.len() {
        return true;
    }
    if p[pi] == '$' && pi + 1 == p.len() {
        return ti == t.len();
    }
    let alen = atom_len(p, pi);
    let atom = &p[pi..pi + alen];
    let next_pi = pi + alen;
    if next_pi < p.len() {
        match p[next_pi] {
            '*' => {
                if regex_here(p, t, next_pi + 1, ti, steps) {
                    return true;
                }
                let mut k = ti;
                while k < t.len() && match_atom(atom, t[k]) {
                    k += 1;
                    if regex_here(p, t, next_pi + 1, k, steps) {
                        return true;
                    }
                }
                return false;
            }
            '+' => {
                let mut k = ti;
                while k < t.len() && match_atom(atom, t[k]) {
                    k += 1;
                    if regex_here(p, t, next_pi + 1, k, steps) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti < t.len()
                    && match_atom(atom, t[ti])
                    && regex_here(p, t, next_pi + 1, ti + 1, steps)
                {
                    return true;
                }
                return regex_here(p, t, next_pi + 1, ti, steps);
            }
            _ => {}
        }
    }
    if ti < t.len() && match_atom(atom, t[ti]) {
        return regex_here(p, t, next_pi, ti + 1, steps);
    }
    false
}

fn decode_base64_if_encoded(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("||")
        || trimmed.contains("[AutoProxy")
        || trimmed.contains('\n') && trimmed.lines().any(|l| l.trim_start().starts_with('!'))
    {
        return raw.to_string();
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 8
        || !compact
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return raw.to_string();
    }
    if let Some(decoded) = b64_decode(&compact) {
        if let Ok(s) = String::from_utf8(decoded) {
            if s.contains("[AutoProxy") || s.contains("||") || s.contains('!') {
                return s;
            }
        }
    }
    raw.to_string()
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut chunk = [0u8; 4];
    let mut len = 0usize;
    let mut pad = 0usize;
    for &b in bytes {
        if b == b'=' {
            chunk[len] = 0;
            pad += 1;
            len += 1;
        } else {
            chunk[len] = b64_val(b)?;
            len += 1;
        }
        if len == 4 {
            out.push((chunk[0] << 2) | (chunk[1] >> 4));
            if pad < 2 {
                out.push((chunk[1] << 4) | (chunk[2] >> 2));
            }
            if pad < 1 {
                out.push((chunk[2] << 6) | chunk[3]);
            }
            len = 0;
            pad = 0;
        }
    }
    if len != 0 {
        return None;
    }
    Some(out)
}

/// Parses an AutoProxy / GFWList / Switchy rule list (plaintext or Base64).
/// Returns ordered `(negated, OmegaCondition)` entries where `negated = true`
/// represents `@@` whitelist rules evaluated before match rules.
pub fn parse_rule_list(raw: &str) -> Vec<(bool, OmegaCondition)> {
    let text = decode_base64_if_encoded(raw);
    let mut out = Vec::new();
    for line in text.lines() {
        let mut s = line.trim();
        if s.is_empty() || s.starts_with('!') || s.starts_with('[') || s.starts_with('#') {
            continue;
        }
        let negated = if let Some(rest) = s.strip_prefix("@@") {
            s = rest.trim();
            true
        } else {
            false
        };
        if s.is_empty() {
            continue;
        }
        let cond = if s.starts_with('/') && s.ends_with('/') && s.len() > 2 {
            OmegaCondition::UrlRegexCondition {
                pattern: s[1..s.len() - 1].to_string(),
            }
        } else if let Some(dom) = s.strip_prefix("||") {
            let clean = dom.trim_end_matches('/').trim_end_matches('*');
            if clean.is_empty() {
                continue;
            }
            OmegaCondition::HostWildcardCondition {
                pattern: format!("*.{clean}"),
            }
        } else if let Some(url_prefix) = s.strip_prefix('|') {
            let pat = if url_prefix.ends_with('*') {
                url_prefix.to_string()
            } else {
                format!("{url_prefix}*")
            };
            OmegaCondition::UrlWildcardCondition { pattern: pat }
        } else if let Some(dot_dom) = s.strip_prefix('.') {
            let host = dot_dom.split('/').next().unwrap_or(dot_dom);
            if host.is_empty() {
                continue;
            }
            OmegaCondition::HostWildcardCondition {
                pattern: format!("*.{host}"),
            }
        } else if s.contains("://") {
            OmegaCondition::UrlWildcardCondition {
                pattern: format!("*{s}*"),
            }
        } else {
            OmegaCondition::HostWildcardCondition {
                pattern: format!("*.{}", s.trim_start_matches("*.")),
            }
        };
        out.push((negated, cond));
    }
    out
}

// ---------------------------------------------------------------------------
// OmegaStore: Persistence, Evaluation, PAC Compiler & `.bak` Import/Export
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedOmegaStore {
    version: u32,
    active_profile: String,
    profiles: BTreeMap<String, OmegaProfile>,
}

pub struct OmegaStore {
    config_path: PathBuf,
    active_profile: String,
    profiles: BTreeMap<String, OmegaProfile>,
}

impl OmegaStore {
    fn default_profiles() -> BTreeMap<String, OmegaProfile> {
        let mut map = BTreeMap::new();
        map.insert(
            "direct".into(),
            OmegaProfile::DirectProfile {
                name: "direct".into(),
                color: default_color_gray(),
            },
        );
        map.insert(
            "system".into(),
            OmegaProfile::SystemProfile {
                name: "system".into(),
                color: default_color_slate(),
            },
        );
        map.insert(
            "proxy".into(),
            OmegaProfile::FixedProfile {
                name: "proxy".into(),
                color: default_color_blue(),
                fallback_proxy: Some(OmegaProxyServer {
                    scheme: ProxyScheme::Socks5,
                    host: crate::proxy_manager::DEFAULT_PROXY_HOST.into(),
                    port: crate::proxy_manager::DEFAULT_PROXY_PORT,
                }),
                proxy_for_http: None,
                proxy_for_https: None,
                proxy_for_ftp: None,
                bypass_list: vec!["localhost".into(), "127.0.0.1".into(), "<local>".into()],
            },
        );
        map.insert(
            "auto_switch".into(),
            OmegaProfile::SwitchProfile {
                name: "auto_switch".into(),
                color: default_color_purple(),
                default_profile_name: "direct".into(),
                rules: vec![
                    OmegaSwitchRule {
                        condition: OmegaCondition::HostWildcardCondition {
                            pattern: "*.google.com".into(),
                        },
                        profile_name: "proxy".into(),
                    },
                    OmegaSwitchRule {
                        condition: OmegaCondition::HostWildcardCondition {
                            pattern: "*.github.com".into(),
                        },
                        profile_name: "proxy".into(),
                    },
                ],
            },
        );
        map
    }

    pub fn open(config_root: PathBuf) -> Self {
        let config_path = config_root.join("zero-omega.json");
        if let Ok(raw) = std::fs::read_to_string(&config_path) {
            if let Ok(st) = serde_json::from_str::<PersistedOmegaStore>(&raw) {
                if !st.profiles.is_empty() {
                    let mut profiles = st.profiles;
                    profiles
                        .entry("direct".into())
                        .or_insert_with(|| OmegaProfile::DirectProfile {
                            name: "direct".into(),
                            color: default_color_gray(),
                        });
                    profiles
                        .entry("system".into())
                        .or_insert_with(|| OmegaProfile::SystemProfile {
                            name: "system".into(),
                            color: default_color_slate(),
                        });
                    let active = if profiles.contains_key(&st.active_profile) {
                        st.active_profile
                    } else {
                        "system".into()
                    };
                    return Self {
                        config_path,
                        active_profile: active,
                        profiles,
                    };
                }
            }
        }
        Self {
            config_path,
            active_profile: "system".into(),
            profiles: Self::default_profiles(),
        }
    }

    pub fn persist(&self) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create zero-omega dir: {e}"))?;
        }
        let payload = PersistedOmegaStore {
            version: 1,
            active_profile: self.active_profile.clone(),
            profiles: self.profiles.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        atomic_write(&self.config_path, &bytes).map_err(|e| format!("write zero-omega.json: {e}"))
    }

    pub fn active_profile(&self) -> &str {
        &self.active_profile
    }

    pub fn profile_count(&self) -> usize {
        self.profiles.len()
    }

    pub fn get_profile(&self, name: &str) -> Option<&OmegaProfile> {
        self.profiles.get(name)
    }

    pub fn list_profiles(&self) -> Vec<&OmegaProfile> {
        self.profiles.values().collect()
    }

    pub fn upsert_profile(&mut self, profile: OmegaProfile) -> Result<(), String> {
        let name = profile.name().trim().to_string();
        if name.is_empty() {
            return Err("profile name must not be empty".into());
        }
        self.profiles.insert(name, profile);
        self.persist()
    }

    pub fn delete_profile(&mut self, name: &str) -> Result<bool, String> {
        if matches!(name, "direct" | "system") {
            return Err(format!("cannot delete built-in profile `{name}`"));
        }
        let removed = self.profiles.remove(name).is_some();
        if self.active_profile == name {
            self.active_profile = "system".into();
        }
        if removed {
            self.persist()?;
        }
        Ok(removed)
    }

    pub fn set_active_profile(&mut self, name: &str) -> Result<(), String> {
        if !self.profiles.contains_key(name) {
            return Err(format!("unknown ZeroOmega profile `{name}`"));
        }
        self.active_profile = name.to_string();
        self.persist()
    }

    pub fn has_profile(&self, name: &str) -> bool {
        self.profiles.contains_key(name)
    }

    pub fn switch_rules(&self, switch_name: &str) -> Vec<OmegaSwitchRule> {
        match self.profiles.get(switch_name) {
            Some(OmegaProfile::SwitchProfile { rules, .. }) => rules.clone(),
            _ => Vec::new(),
        }
    }

    pub fn switch_default_profile(&self, switch_name: &str) -> String {
        match self.profiles.get(switch_name) {
            Some(OmegaProfile::SwitchProfile {
                default_profile_name,
                ..
            }) => default_profile_name.clone(),
            _ => "direct".into(),
        }
    }

    pub fn add_switch_rule(
        &mut self,
        switch_name: &str,
        condition: OmegaCondition,
        target_profile: &str,
    ) -> Result<usize, String> {
        if target_profile == switch_name {
            return Err(format!("目标情景模式不能指向自身 `{switch_name}`"));
        }
        if !self.profiles.contains_key(target_profile) {
            return Err(format!("target profile `{target_profile}` not found"));
        }
        let Some(OmegaProfile::SwitchProfile { rules, .. }) = self.profiles.get_mut(switch_name)
        else {
            return Err(format!("switch profile `{switch_name}` not found"));
        };
        rules.retain(|r| r.condition != condition);
        rules.insert(
            0,
            OmegaSwitchRule {
                condition,
                profile_name: target_profile.to_string(),
            },
        );
        let len = rules.len();
        self.persist()?;
        Ok(len)
    }

    pub fn remove_switch_rule(&mut self, switch_name: &str, index: usize) -> Result<bool, String> {
        let Some(OmegaProfile::SwitchProfile { rules, .. }) = self.profiles.get_mut(switch_name)
        else {
            return Err(format!("switch profile `{switch_name}` not found"));
        };
        if index >= rules.len() {
            return Ok(false);
        }
        rules.remove(index);
        self.persist()?;
        Ok(true)
    }

    pub fn update_switch_rule_target(
        &mut self,
        switch_name: &str,
        index: usize,
        target_profile: &str,
    ) -> Result<(), String> {
        if target_profile == switch_name {
            return Err(format!("目标情景模式不能指向自身 `{switch_name}`"));
        }
        if !self.profiles.contains_key(target_profile) {
            return Err(format!("target profile `{target_profile}` not found"));
        }
        let Some(OmegaProfile::SwitchProfile { rules, .. }) = self.profiles.get_mut(switch_name)
        else {
            return Err(format!("switch profile `{switch_name}` not found"));
        };
        let Some(rule) = rules.get_mut(index) else {
            return Err(format!("rule index {index} out of bounds"));
        };
        rule.profile_name = target_profile.to_string();
        self.persist()
    }

    pub fn set_switch_default_profile(
        &mut self,
        switch_name: &str,
        default_profile: &str,
    ) -> Result<(), String> {
        if default_profile == switch_name {
            return Err(format!("默认情景模式不能指向自身 `{switch_name}`"));
        }
        if !self.profiles.contains_key(default_profile) {
            return Err(format!("target profile `{default_profile}` not found"));
        }
        let Some(OmegaProfile::SwitchProfile {
            default_profile_name,
            ..
        }) = self.profiles.get_mut(switch_name)
        else {
            return Err(format!("switch profile `{switch_name}` not found"));
        };
        *default_profile_name = default_profile.to_string();
        self.persist()
    }

    pub fn rule_list_summary(&self, name: &str) -> Option<(usize, usize, String, String)> {
        let Some(OmegaProfile::RuleListProfile {
            rule_list,
            source_url,
            match_profile_name,
            ..
        }) = self.profiles.get(name)
        else {
            return None;
        };
        let parsed = parse_rule_list(rule_list);
        let whitelist = parsed.iter().filter(|(neg, _)| *neg).count();
        Some((
            parsed.len(),
            whitelist,
            source_url.clone(),
            match_profile_name.clone(),
        ))
    }

    pub fn upsert_rule_list_profile(
        &mut self,
        name: &str,
        source_url: String,
        rule_list: String,
        match_profile: &str,
        default_profile: &str,
    ) -> Result<(usize, usize), String> {
        if !self.profiles.contains_key(match_profile) {
            return Err(format!("match profile `{match_profile}` not found"));
        }
        if !self.profiles.contains_key(default_profile) {
            return Err(format!("default profile `{default_profile}` not found"));
        }
        let parsed = parse_rule_list(&rule_list);
        if parsed.is_empty() {
            return Err("规则集内容为空或未解析出有效规则".into());
        }
        let total = parsed.len();
        let whitelist = parsed.iter().filter(|(neg, _)| *neg).count();
        self.profiles.insert(
            name.to_string(),
            OmegaProfile::RuleListProfile {
                name: name.to_string(),
                color: default_color_amber(),
                format: "AutoProxy".into(),
                source_url,
                rule_list,
                match_profile_name: match_profile.to_string(),
                default_profile_name: default_profile.to_string(),
            },
        );
        self.persist()?;
        Ok((total, whitelist))
    }

    pub fn quick_add_host_rule(
        &mut self,
        switch_name: &str,
        host: &str,
        target_profile: &str,
    ) -> Result<String, String> {
        let pattern = suggest_domain_pattern(host);
        if pattern.is_empty() {
            return Err("host must not be empty".into());
        }
        let cond = OmegaCondition::HostWildcardCondition {
            pattern: pattern.clone(),
        };
        self.add_switch_rule(switch_name, cond, target_profile)?;
        Ok(pattern)
    }

    fn fixed_pac_directive(profile: &OmegaProfile, url: &str) -> String {
        let OmegaProfile::FixedProfile {
            fallback_proxy,
            proxy_for_http,
            proxy_for_https,
            proxy_for_ftp,
            ..
        } = profile
        else {
            return "DIRECT".into();
        };
        let lower = url.to_ascii_lowercase();
        let chosen = if lower.starts_with("https://") || lower.starts_with("wss://") {
            proxy_for_https.as_ref().or(fallback_proxy.as_ref())
        } else if lower.starts_with("http://") || lower.starts_with("ws://") {
            proxy_for_http.as_ref().or(fallback_proxy.as_ref())
        } else if lower.starts_with("ftp://") {
            proxy_for_ftp.as_ref().or(fallback_proxy.as_ref())
        } else {
            fallback_proxy
                .as_ref()
                .or(proxy_for_https.as_ref())
                .or(proxy_for_http.as_ref())
        };
        chosen
            .map(OmegaProxyServer::pac_directive)
            .unwrap_or_else(|| "DIRECT".into())
    }

    fn profile_pac_return_js(&self, profile_name: &str, depth: usize) -> Result<String, String> {
        if depth > MAX_RESOLVE_DEPTH {
            return Err("ZeroOmega profile cycle detected".into());
        }
        let profile = self
            .profiles
            .get(profile_name)
            .ok_or_else(|| format!("unknown ZeroOmega profile `{profile_name}`"))?;
        match profile {
            OmegaProfile::DirectProfile { .. } => Ok("return 'DIRECT';".into()),
            OmegaProfile::SystemProfile { .. } => Ok("return 'DIRECT';".into()),
            OmegaProfile::FixedProfile {
                fallback_proxy,
                proxy_for_http,
                proxy_for_https,
                bypass_list,
                ..
            } => {
                let mut lines = Vec::new();
                for b in bypass_list {
                    let expr = OmegaCondition::BypassCondition { pattern: b.clone() }.to_js_expr();
                    lines.push(format!("if ({expr}) return 'DIRECT';"));
                }
                let fb = fallback_proxy
                    .as_ref()
                    .map(OmegaProxyServer::pac_directive)
                    .unwrap_or_else(|| "DIRECT".into());
                if let Some(ep) = proxy_for_https {
                    lines.push(format!(
                        "if (url.indexOf('https:') === 0 || url.indexOf('wss:') === 0) return {};",
                        js_string_literal(&ep.pac_directive())
                    ));
                }
                if let Some(ep) = proxy_for_http {
                    lines.push(format!(
                        "if (url.indexOf('http:') === 0 || url.indexOf('ws:') === 0) return {};",
                        js_string_literal(&ep.pac_directive())
                    ));
                }
                lines.push(format!("return {};", js_string_literal(&fb)));
                Ok(lines.join(" "))
            }
            OmegaProfile::VirtualProfile {
                default_profile_name,
                ..
            } => self.profile_pac_return_js(default_profile_name, depth + 1),
            OmegaProfile::SwitchProfile {
                default_profile_name,
                rules,
                ..
            } => {
                let mut lines = Vec::new();
                for r in rules {
                    let cond_js = r.condition.to_js_expr();
                    let target_js = self.profile_pac_return_js(&r.profile_name, depth + 1)?;
                    lines.push(format!("if ({cond_js}) {{ {target_js} }}"));
                }
                lines.push(self.profile_pac_return_js(default_profile_name, depth + 1)?);
                Ok(lines.join(" "))
            }
            OmegaProfile::RuleListProfile {
                rule_list,
                match_profile_name,
                default_profile_name,
                ..
            } => {
                let parsed = parse_rule_list(rule_list);
                let match_js = self.profile_pac_return_js(match_profile_name, depth + 1)?;
                let def_js = self.profile_pac_return_js(default_profile_name, depth + 1)?;
                let mut white_domains = BTreeSet::new();
                let mut match_domains = BTreeSet::new();
                let mut white_other = Vec::new();
                let mut match_other = Vec::new();

                for (neg, cond) in &parsed {
                    let exact_suffix = match cond {
                        OmegaCondition::HostWildcardCondition { pattern } => {
                            let p = pattern.trim().to_ascii_lowercase();
                            p.strip_prefix("*.")
                                .or_else(|| p.strip_prefix("**."))
                                .filter(|s| !s.is_empty() && !s.contains('*') && !s.contains('?'))
                                .map(str::to_string)
                        }
                        _ => None,
                    };
                    match (neg, exact_suffix) {
                        (true, Some(suf)) => {
                            white_domains.insert(suf);
                        }
                        (true, None) => white_other.push(cond),
                        (false, Some(suf)) => {
                            match_domains.insert(suf);
                        }
                        (false, None) => match_other.push(cond),
                    }
                }

                let mut body = Vec::new();
                body.push(format!("var _d=function(){{ {def_js} }};"));
                body.push(format!("var _m=function(){{ {match_js} }};"));
                if !white_domains.is_empty() || !match_domains.is_empty() {
                    body.push(
                        "var _hd=function(m,s){if(Object.prototype.hasOwnProperty.call(m,s))return true;var i=s.indexOf('.');while(i!==-1){s=s.slice(i+1);if(Object.prototype.hasOwnProperty.call(m,s))return true;i=s.indexOf('.');}return false;};"
                            .into(),
                    );
                }
                if !white_domains.is_empty() {
                    let entries = white_domains
                        .iter()
                        .map(|d| format!("{}:1", js_string_literal(d)))
                        .collect::<Vec<_>>()
                        .join(",");
                    body.push(format!("var _wd={{{entries}}};"));
                    body.push("if(_hd(_wd,h)) return _d();".into());
                }
                for cond in white_other {
                    body.push(format!("if ({}) return _d();", cond.to_js_expr()));
                }
                if !match_domains.is_empty() {
                    let entries = match_domains
                        .iter()
                        .map(|d| format!("{}:1", js_string_literal(d)))
                        .collect::<Vec<_>>()
                        .join(",");
                    body.push(format!("var _md={{{entries}}};"));
                    body.push("if(_hd(_md,h)) return _m();".into());
                }
                for cond in match_other {
                    body.push(format!("if ({}) return _m();", cond.to_js_expr()));
                }
                body.push("return _d();".into());
                Ok(format!("return (function(){{ {} }})();", body.join(" ")))
            }
            OmegaProfile::PacProfile { .. } => Ok("return 'DIRECT';".into()),
        }
    }

    pub fn compile_profile_to_proxy_config(
        &self,
        profile_name: &str,
    ) -> Result<ProxyConfig, String> {
        let profile = self
            .profiles
            .get(profile_name)
            .ok_or_else(|| format!("unknown ZeroOmega profile `{profile_name}`"))?;
        match profile {
            OmegaProfile::DirectProfile { .. } => Ok(ProxyConfig::Direct),
            OmegaProfile::SystemProfile { .. } => Ok(ProxyConfig::System),
            OmegaProfile::FixedProfile {
                fallback_proxy,
                proxy_for_http,
                proxy_for_https,
                bypass_list,
                ..
            } => {
                let clean_bypass: Vec<String> = bypass_list
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .collect();
                if proxy_for_http.is_none() && proxy_for_https.is_none() {
                    if let Some(fb) = fallback_proxy {
                        return Ok(ProxyConfig::Fixed {
                            endpoint: fb.to_endpoint(),
                            bypass_list: clean_bypass,
                        });
                    }
                    return Ok(ProxyConfig::Direct);
                }
                Ok(ProxyConfig::ProtocolMap {
                    http: proxy_for_http.as_ref().map(OmegaProxyServer::to_endpoint),
                    https: proxy_for_https.as_ref().map(OmegaProxyServer::to_endpoint),
                    fallback: fallback_proxy.as_ref().map(OmegaProxyServer::to_endpoint),
                    bypass_list: clean_bypass,
                })
            }
            OmegaProfile::PacProfile {
                name, pac_script, ..
            } => Ok(ProxyConfig::PacScript {
                script: pac_script.clone(),
                label: format!("ZeroOmega({name})"),
            }),
            OmegaProfile::VirtualProfile {
                default_profile_name,
                ..
            } => self.compile_profile_to_proxy_config(default_profile_name),
            OmegaProfile::SwitchProfile { name, .. }
            | OmegaProfile::RuleListProfile { name, .. } => {
                let body = self.profile_pac_return_js(profile_name, 0)?;
                let script = format!(
                    "function FindProxyForURL(url, host) {{\n  var h = (host || '').toLowerCase();\n  {body}\n}}\n"
                );
                Ok(ProxyConfig::PacScript {
                    script,
                    label: format!("ZeroOmega({name})"),
                })
            }
        }
    }

    pub fn resolve_url(&self, profile_name: &str, url: &str) -> Result<OmegaMatchResult, String> {
        let host = extract_url_host(url);
        let mut current = profile_name.to_string();
        let mut matched_idx = None;
        let mut matched_cond = None;

        for _ in 0..=MAX_RESOLVE_DEPTH {
            let profile = self
                .profiles
                .get(&current)
                .ok_or_else(|| format!("unknown ZeroOmega profile `{current}`"))?;
            match profile {
                OmegaProfile::DirectProfile { .. } => {
                    return Ok(OmegaMatchResult {
                        url: url.to_string(),
                        host,
                        active_profile: profile_name.to_string(),
                        resolved_profile: current,
                        proxy_directive: "DIRECT".into(),
                        matched_rule_index: matched_idx,
                        matched_condition: matched_cond,
                    });
                }
                OmegaProfile::SystemProfile { .. } => {
                    return Ok(OmegaMatchResult {
                        url: url.to_string(),
                        host,
                        active_profile: profile_name.to_string(),
                        resolved_profile: current,
                        proxy_directive: "SYSTEM".into(),
                        matched_rule_index: matched_idx,
                        matched_condition: matched_cond,
                    });
                }
                OmegaProfile::FixedProfile { bypass_list, .. } => {
                    let bypassed = bypass_list.iter().any(|b| bypass_match(b, &host));
                    let directive = if bypassed {
                        "DIRECT".into()
                    } else {
                        Self::fixed_pac_directive(profile, url)
                    };
                    return Ok(OmegaMatchResult {
                        url: url.to_string(),
                        host,
                        active_profile: profile_name.to_string(),
                        resolved_profile: current,
                        proxy_directive: directive,
                        matched_rule_index: matched_idx,
                        matched_condition: matched_cond,
                    });
                }
                OmegaProfile::PacProfile { .. } => {
                    return Ok(OmegaMatchResult {
                        url: url.to_string(),
                        host,
                        active_profile: profile_name.to_string(),
                        resolved_profile: current,
                        proxy_directive: "PAC".into(),
                        matched_rule_index: matched_idx,
                        matched_condition: matched_cond,
                    });
                }
                OmegaProfile::VirtualProfile {
                    default_profile_name,
                    ..
                } => {
                    current = default_profile_name.clone();
                }
                OmegaProfile::SwitchProfile {
                    default_profile_name,
                    rules,
                    ..
                } => {
                    if let Some((idx, rule)) = rules
                        .iter()
                        .enumerate()
                        .find(|(_, r)| r.condition.matches(url, &host))
                    {
                        if matched_idx.is_none() {
                            matched_idx = Some(idx);
                            matched_cond = Some(rule.condition.describe());
                        }
                        current = rule.profile_name.clone();
                    } else {
                        current = default_profile_name.clone();
                    }
                }
                OmegaProfile::RuleListProfile {
                    rule_list,
                    match_profile_name,
                    default_profile_name,
                    ..
                } => {
                    let parsed = parse_rule_list(rule_list);
                    if let Some((idx, (_, cond))) = parsed
                        .iter()
                        .enumerate()
                        .find(|(_, (neg, c))| *neg && c.matches(url, &host))
                    {
                        if matched_idx.is_none() {
                            matched_idx = Some(idx);
                            matched_cond = Some(format!("@@{}", cond.describe()));
                        }
                        current = default_profile_name.clone();
                    } else if let Some((idx, (_, cond))) = parsed
                        .iter()
                        .enumerate()
                        .find(|(_, (neg, c))| !*neg && c.matches(url, &host))
                    {
                        if matched_idx.is_none() {
                            matched_idx = Some(idx);
                            matched_cond = Some(cond.describe());
                        }
                        current = match_profile_name.clone();
                    } else {
                        current = default_profile_name.clone();
                    }
                }
            }
        }
        Err("ZeroOmega profile cycle detected".into())
    }

    /// Exports standard ZeroOmega `schemaVersion: 2` `.bak` JSON.
    pub fn export_zero_omega_bak(&self) -> Result<String, String> {
        let mut root = Map::new();
        root.insert("schemaVersion".into(), json!(2));
        root.insert(
            "-startupProfileName".into(),
            json!(self.active_profile),
        );
        for (name, profile) in &self.profiles {
            let key = format!("+{name}");
            let obj = match profile {
                OmegaProfile::DirectProfile { name, color } => json!({
                    "name": name,
                    "profileType": "DirectProfile",
                    "color": color,
                }),
                OmegaProfile::SystemProfile { name, color } => json!({
                    "name": name,
                    "profileType": "SystemProfile",
                    "color": color,
                }),
                OmegaProfile::FixedProfile {
                    name,
                    color,
                    fallback_proxy,
                    proxy_for_http,
                    proxy_for_https,
                    proxy_for_ftp,
                    bypass_list,
                } => json!({
                    "name": name,
                    "profileType": "FixedProfile",
                    "color": color,
                    "fallbackProxy": fallback_proxy.as_ref().map(OmegaProxyServer::to_bak_json),
                    "proxyForHttp": proxy_for_http.as_ref().map(OmegaProxyServer::to_bak_json),
                    "proxyForHttps": proxy_for_https.as_ref().map(OmegaProxyServer::to_bak_json),
                    "proxyForFtp": proxy_for_ftp.as_ref().map(OmegaProxyServer::to_bak_json),
                    "bypassList": bypass_list.iter().map(|p| json!({ "conditionType": "BypassCondition", "pattern": p })).collect::<Vec<_>>(),
                }),
                OmegaProfile::PacProfile {
                    name,
                    color,
                    pac_url,
                    pac_script,
                } => json!({
                    "name": name,
                    "profileType": "PacProfile",
                    "color": color,
                    "pacUrl": pac_url,
                    "pacScript": pac_script,
                }),
                OmegaProfile::SwitchProfile {
                    name,
                    color,
                    default_profile_name,
                    rules,
                } => json!({
                    "name": name,
                    "profileType": "SwitchProfile",
                    "color": color,
                    "defaultProfileName": default_profile_name,
                    "rules": rules.iter().map(|r| json!({
                        "condition": r.condition.to_bak_json(),
                        "profileName": r.profile_name,
                    })).collect::<Vec<_>>(),
                }),
                OmegaProfile::RuleListProfile {
                    name,
                    color,
                    format,
                    source_url,
                    rule_list,
                    match_profile_name,
                    default_profile_name,
                } => json!({
                    "name": name,
                    "profileType": "RuleListProfile",
                    "color": color,
                    "format": format,
                    "sourceUrl": source_url,
                    "ruleList": rule_list,
                    "matchProfileName": match_profile_name,
                    "defaultProfileName": default_profile_name,
                }),
                OmegaProfile::VirtualProfile {
                    name,
                    color,
                    default_profile_name,
                } => json!({
                    "name": name,
                    "profileType": "VirtualProfile",
                    "color": color,
                    "defaultProfileName": default_profile_name,
                }),
            };
            root.insert(key, obj);
        }
        serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())
    }

    /// Imports profiles from a standard ZeroOmega `schemaVersion: 2` `.bak` JSON string.
    pub fn import_zero_omega_bak(&mut self, raw_json: &str) -> Result<usize, String> {
        let root: Value = serde_json::from_str(raw_json)
            .map_err(|e| format!("invalid ZeroOmega backup JSON: {e}"))?;
        let Some(obj) = root.as_object() else {
            return Err("ZeroOmega backup must be a JSON object".into());
        };
        let mut imported = 0usize;
        for (k, v) in obj {
            let Some(name) = k.strip_prefix('+') else {
                continue;
            };
            let Some(pt) = v.get("profileType").and_then(|x| x.as_str()) else {
                continue;
            };
            let color = v
                .get("color")
                .and_then(|x| x.as_str())
                .unwrap_or("#3b82f6")
                .to_string();
            let profile = match pt {
                "DirectProfile" => OmegaProfile::DirectProfile {
                    name: name.to_string(),
                    color,
                },
                "SystemProfile" => OmegaProfile::SystemProfile {
                    name: name.to_string(),
                    color,
                },
                "FixedProfile" => {
                    let bypass_list = v
                        .get("bypassList")
                        .and_then(|x| x.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| {
                                    item.get("pattern")
                                        .and_then(|p| p.as_str())
                                        .or_else(|| item.as_str())
                                        .map(str::to_string)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    OmegaProfile::FixedProfile {
                        name: name.to_string(),
                        color,
                        fallback_proxy: v.get("fallbackProxy").and_then(OmegaProxyServer::from_bak_json),
                        proxy_for_http: v.get("proxyForHttp").and_then(OmegaProxyServer::from_bak_json),
                        proxy_for_https: v.get("proxyForHttps").and_then(OmegaProxyServer::from_bak_json),
                        proxy_for_ftp: v.get("proxyForFtp").and_then(OmegaProxyServer::from_bak_json),
                        bypass_list,
                    }
                }
                "PacProfile" => OmegaProfile::PacProfile {
                    name: name.to_string(),
                    color,
                    pac_url: v.get("pacUrl").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    pac_script: v.get("pacScript").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                },
                "SwitchProfile" => {
                    let rules = v
                        .get("rules")
                        .and_then(|x| x.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| {
                                    let cond = OmegaCondition::from_bak_json(item.get("condition")?)?;
                                    let target = item.get("profileName")?.as_str()?.to_string();
                                    Some(OmegaSwitchRule {
                                        condition: cond,
                                        profile_name: target,
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    OmegaProfile::SwitchProfile {
                        name: name.to_string(),
                        color,
                        default_profile_name: v
                            .get("defaultProfileName")
                            .and_then(|x| x.as_str())
                            .unwrap_or("direct")
                            .to_string(),
                        rules,
                    }
                }
                "RuleListProfile" => OmegaProfile::RuleListProfile {
                    name: name.to_string(),
                    color,
                    format: v
                        .get("format")
                        .and_then(|x| x.as_str())
                        .unwrap_or("AutoProxy")
                        .to_string(),
                    source_url: v
                        .get("sourceUrl")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    rule_list: v
                        .get("ruleList")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    match_profile_name: v
                        .get("matchProfileName")
                        .and_then(|x| x.as_str())
                        .unwrap_or("proxy")
                        .to_string(),
                    default_profile_name: v
                        .get("defaultProfileName")
                        .and_then(|x| x.as_str())
                        .unwrap_or("direct")
                        .to_string(),
                },
                "VirtualProfile" => OmegaProfile::VirtualProfile {
                    name: name.to_string(),
                    color,
                    default_profile_name: v
                        .get("defaultProfileName")
                        .and_then(|x| x.as_str())
                        .unwrap_or("direct")
                        .to_string(),
                },
                _ => continue,
            };
            self.profiles.insert(name.to_string(), profile);
            imported += 1;
        }
        if let Some(startup) = obj.get("-startupProfileName").and_then(|x| x.as_str()) {
            if self.profiles.contains_key(startup) {
                self.active_profile = startup.to_string();
            }
        }
        self.persist()?;
        Ok(imported)
    }

    pub fn summary_json(&self) -> Value {
        json!({
            "active_profile": self.active_profile,
            "profile_count": self.profiles.len(),
            "profiles": self.profiles.values().map(|p| json!({
                "name": p.name(),
                "type": p.profile_type(),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_omega_autoproxy_rule_list_and_base64() {
        let raw = "[AutoProxy 0.2.9]\n! comment\n@@||safe.example.com\n||example.com\n|https://api.foo.test/\n/secret\\.bar/\n";
        let rules = parse_rule_list(raw);
        assert_eq!(rules.len(), 4);
        assert!(rules[0].0, "first rule should be whitelist");
        assert!(!rules[1].0);
        assert!(rules[3].1.matches("https://x.test/secret.bar/1", "x.test"));
    }

    #[test]
    fn zero_omega_simple_regex_and_host_wildcard() {
        assert!(host_wildcard_match("*.github.com", "github.com"));
        assert!(host_wildcard_match("*.github.com", "gist.github.com"));
        assert!(!host_wildcard_match("*.github.com", "notgithub.com"));
        assert!(simple_regex_match(r"^https://api\.\w+\.dev/v\d+", "https://api.core.dev/v2/users"));
        assert!(!simple_regex_match(r"^https://api\.\w+\.dev/v\d+", "http://api.core.dev/v2/users"));
    }
}
