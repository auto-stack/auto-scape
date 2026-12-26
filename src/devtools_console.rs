//! Dual-Kernel Interactive DevTools Script Console (PLAN-073 / Design 38).
//!
//! - TypeScript/JavaScript console for WebView2 `http(s)://` pages via a lexer-aware
//!   TS -> JS type stripper and CDP `Runtime.evaluate`.
//! - Auto script & live-page REPL console for native `app://` / `add://` / shell pages
//!   via `ace_av::language_source_worker::serve` and direct session directives.
//! - Persistent snippet library under `<config_root>/devtools-snippets.json`.
//!
//! Zero new crate dependencies.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ============================================================================
// 1. Core Types & Persistent Snippet Store
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleLang {
    #[default]
    Auto,
    TypeScript,
    JavaScript,
}

impl ConsoleLang {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::TypeScript => "ts",
            Self::JavaScript => "js",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ts" | "typescript" => Self::TypeScript,
            "js" | "javascript" => Self::JavaScript,
            _ => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::TypeScript => "TS",
            Self::JavaScript => "JS",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleEntry {
    pub id: u64,
    pub lang: ConsoleLang,
    pub kernel: String,
    pub input: String,
    pub ok: bool,
    pub output: String,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transpiled_js: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_cdp_req: Option<u64>,
    #[serde(default)]
    pub elapsed_ms: u64,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleSnippet {
    pub id: String,
    pub name: String,
    pub lang: ConsoleLang,
    pub code: String,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub match_pattern: String,
    #[serde(default)]
    pub auto_run: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedSnippets {
    next_id: u64,
    snippets: Vec<ConsoleSnippet>,
}

pub struct ConsoleSnippetStore {
    path: PathBuf,
    next_id: u64,
    snippets: Vec<ConsoleSnippet>,
}

impl ConsoleSnippetStore {
    pub fn open(config_root: &Path) -> Self {
        let path = config_root.join("devtools-snippets.json");
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(data) = serde_json::from_str::<PersistedSnippets>(&raw) {
                return Self {
                    path,
                    next_id: data.next_id.max(1),
                    snippets: data.snippets,
                };
            }
        }
        let now = now_ms();
        let seeded = vec![
            ConsoleSnippet {
                id: "snip-1".into(),
                name: "统计页面链接与图片".into(),
                lang: ConsoleLang::TypeScript,
                code: "interface PageStats { title: string; links: number; images: number; }\nconst stats: PageStats = { title: document.title, links: document.querySelectorAll('a').length, images: document.querySelectorAll('img').length };\nstats".into(),
                updated_at_ms: now,
                match_pattern: String::new(),
                auto_run: false,
            },
            ConsoleSnippet {
                id: "snip-2".into(),
                name: "Auto 计算示例".into(),
                lang: ConsoleLang::Auto,
                code: "fn main() int {\n  let base = 20\n  return base + 22\n}".into(),
                updated_at_ms: now,
                match_pattern: String::new(),
                auto_run: false,
            },
        ];
        Self {
            path,
            next_id: 3,
            snippets: seeded,
        }
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create snippets dir: {e}"))?;
        }
        let payload = PersistedSnippets {
            next_id: self.next_id,
            snippets: self.snippets.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, bytes).map_err(|e| format!("write snippets tmp: {e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| format!("commit snippets: {e}"))?;
        Ok(())
    }

    pub fn list(&self) -> &[ConsoleSnippet] {
        &self.snippets
    }

    pub fn get(&self, id: &str) -> Option<&ConsoleSnippet> {
        self.snippets.iter().find(|s| s.id == id)
    }

    pub fn save_snippet(
        &mut self,
        name: &str,
        lang: ConsoleLang,
        code: &str,
    ) -> Result<ConsoleSnippet, String> {
        self.save_snippet_with_rule(name, lang, code, "", false)
    }

    pub fn save_snippet_with_rule(
        &mut self,
        name: &str,
        lang: ConsoleLang,
        code: &str,
        match_pattern: &str,
        auto_run: bool,
    ) -> Result<ConsoleSnippet, String> {
        let clean_code = code.trim();
        if clean_code.is_empty() {
            return Err("snippet code must not be empty".into());
        }
        let clean_name = if name.trim().is_empty() {
            format!("{} #{}", lang.label(), self.next_id)
        } else {
            name.trim().to_string()
        };
        let clean_pat = match_pattern.trim().to_string();
        let snip = ConsoleSnippet {
            id: format!("snip-{}", self.next_id),
            name: clean_name,
            lang,
            code: clean_code.to_string(),
            updated_at_ms: now_ms(),
            match_pattern: clean_pat.clone(),
            auto_run: auto_run && !clean_pat.is_empty(),
        };
        self.next_id += 1;
        self.snippets.push(snip.clone());
        self.save()?;
        Ok(snip)
    }

    pub fn set_userscript_rule(
        &mut self,
        id: &str,
        match_pattern: &str,
        auto_run: bool,
    ) -> Result<ConsoleSnippet, String> {
        let snip = self
            .snippets
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("snippet `{id}` not found"))?;
        let pat = match_pattern.trim().to_string();
        snip.match_pattern = pat.clone();
        snip.auto_run = auto_run && !pat.is_empty();
        snip.updated_at_ms = now_ms();
        let updated = snip.clone();
        self.save()?;
        Ok(updated)
    }

    pub fn toggle_auto_run(&mut self, id: &str) -> Result<ConsoleSnippet, String> {
        let snip = self
            .snippets
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("snippet `{id}` not found"))?;
        let next = !snip.auto_run;
        if next && snip.match_pattern.trim().is_empty() {
            snip.match_pattern = "*".to_string();
        }
        snip.auto_run = next;
        snip.updated_at_ms = now_ms();
        let updated = snip.clone();
        self.save()?;
        Ok(updated)
    }

    pub fn matching_userscripts(&self, url: &str) -> Vec<&ConsoleSnippet> {
        self.snippets
            .iter()
            .filter(|s| {
                s.auto_run
                    && matches!(s.lang, ConsoleLang::TypeScript | ConsoleLang::JavaScript)
                    && !s.match_pattern.trim().is_empty()
                    && snippet_matches_url(&s.match_pattern, url)
            })
            .collect()
    }

    pub fn delete(&mut self, id: &str) -> Result<bool, String> {
        let before = self.snippets.len();
        self.snippets.retain(|s| s.id != id);
        let removed = self.snippets.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Returns true when a userscript `@match` pattern matches an `http(s)://` URL.
/// Supports `"*"`, `"*.example.com"`, exact hostnames, and full wildcard URL patterns.
pub fn snippet_matches_url(match_pattern: &str, url: &str) -> bool {
    let pat = match_pattern.trim();
    let raw_url = url.trim();
    if pat.is_empty() || raw_url.is_empty() {
        return false;
    }
    let url_lc = raw_url.to_ascii_lowercase();
    if !url_lc.starts_with("http://") && !url_lc.starts_with("https://") {
        return false;
    }
    if pat == "*" {
        return true;
    }
    let pat_lc = pat.to_ascii_lowercase();
    if pat_lc.contains("://") {
        return wildcard_match(&pat_lc, &url_lc);
    }
    let host = crate::ai_guardrails::extract_host(&url_lc);
    if host.is_empty() {
        return false;
    }
    if let Some(suffix) = pat_lc.strip_prefix("*.") {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    if pat_lc.contains('*') {
        return wildcard_match(&pat_lc, &host);
    }
    host == pat_lc
}

/// Wraps transpiled userscript JS in an idempotent per-document guard + try/catch.
pub fn build_userscript_wrapper_js(script_id: &str, js_body: &str) -> String {
    let id_json = serde_json::to_string(script_id).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(() => {{\n  const __id = {id_json};\n  window.__autoscapeUserscriptsRan = window.__autoscapeUserscriptsRan || {{}};\n  if (window.__autoscapeUserscriptsRan[__id]) return;\n  window.__autoscapeUserscriptsRan[__id] = true;\n  try {{\n{js_body}\n  }} catch (e) {{\n    console.error('[AutoScape Userscript]', __id, e);\n  }}\n}})();"
    )
}

// ============================================================================
// 2. Lexer-Aware TypeScript -> JavaScript Type Stripper
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    Number,
    StringLit,
    TemplateLit,
    LineComment,
    BlockComment,
    Punct,
    Whitespace,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: TokKind,
    text: String,
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '$'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn lex_ts(src: &str) -> Vec<Tok> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let n = chars.len();
    let mut toks = Vec::new();

    while i < n {
        let c = chars[i];
        // Whitespace
        if c.is_whitespace() {
            let start = i;
            while i < n && chars[i].is_whitespace() {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::Whitespace,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Comments
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            let start = i;
            i += 2;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::LineComment,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            if i + 1 < n {
                i += 2;
            } else {
                i = n;
            }
            toks.push(Tok {
                kind: TokKind::BlockComment,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Strings
        if c == '"' || c == '\'' {
            let quote = c;
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::StringLit,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Template literals (track nested `${...}`)
        if c == '`' {
            let start = i;
            i += 1;
            let mut brace_depth = 0usize;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if brace_depth == 0 && chars[i] == '`' {
                    i += 1;
                    break;
                }
                if brace_depth == 0 && chars[i] == '$' && i + 1 < n && chars[i + 1] == '{' {
                    brace_depth = 1;
                    i += 2;
                    continue;
                }
                if brace_depth > 0 {
                    if chars[i] == '{' {
                        brace_depth += 1;
                    } else if chars[i] == '}' {
                        brace_depth -= 1;
                    }
                }
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::TemplateLit,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Identifiers
        if is_ident_start(c) {
            let start = i;
            i += 1;
            while i < n && is_ident_continue(chars[i]) {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::Ident,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Numbers
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            toks.push(Tok {
                kind: TokKind::Number,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        // Multi-char operators
        let two: String = chars[i..(i + 2).min(n)].iter().collect();
        let three: String = chars[i..(i + 3).min(n)].iter().collect();
        if three == "===" || three == "!==" || three == "..." || three == ">>>" {
            toks.push(Tok {
                kind: TokKind::Punct,
                text: three,
            });
            i += 3;
            continue;
        }
        if matches!(
            two.as_str(),
            "=>" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "??" | "?." | "+=" | "-=" | "*=" | "/="
        ) {
            toks.push(Tok {
                kind: TokKind::Punct,
                text: two,
            });
            i += 2;
            continue;
        }
        toks.push(Tok {
            kind: TokKind::Punct,
            text: c.to_string(),
        });
        i += 1;
    }
    toks
}

fn next_sig(toks: &[Tok], mut idx: usize) -> Option<usize> {
    while idx < toks.len() {
        if !matches!(
            toks[idx].kind,
            TokKind::Whitespace | TokKind::LineComment | TokKind::BlockComment
        ) {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn prev_sig(toks: &[Tok], idx: usize) -> Option<usize> {
    let mut k = idx;
    while k > 0 {
        k -= 1;
        if !matches!(
            toks[k].kind,
            TokKind::Whitespace | TokKind::LineComment | TokKind::BlockComment
        ) {
            return Some(k);
        }
    }
    None
}

fn skip_balanced(toks: &[Tok], start: usize, open: &str, close: &str) -> usize {
    let mut depth = 0i32;
    let mut i = start;
    while i < toks.len() {
        let t = toks[i].text.as_str();
        if toks[i].kind == TokKind::Punct {
            if t == open {
                depth += 1;
            } else if t == close {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
        }
        i += 1;
    }
    toks.len()
}

fn skip_type_expr(toks: &[Tok], mut i: usize, stop_at: &[&str]) -> usize {
    let mut paren = 0i32;
    let mut brace = 0i32;
    let mut bracket = 0i32;
    let mut angle = 0i32;
    while i < toks.len() {
        let tok = &toks[i];
        if tok.kind == TokKind::Whitespace {
            if tok.text.contains('\n')
                && paren == 0
                && brace == 0
                && bracket == 0
                && angle == 0
            {
                // Stop before a newline when followed by another statement, unless
                // continuation operator (`|`, `&`, `=>`, `<`).
                if let Some(ns) = next_sig(toks, i + 1) {
                    let nt = toks[ns].text.as_str();
                    if nt != "|" && nt != "&" && nt != "=>" && !stop_at.is_empty() && stop_at.contains(&";") {
                        // Keep going only if previous sig token was `|`, `&`, `=`, `<`, `,`.
                        let cont = prev_sig(toks, i).is_some_and(|ps| {
                            matches!(toks[ps].text.as_str(), "|" | "&" | "=" | "<" | "," | ":")
                        });
                        if !cont {
                            return i;
                        }
                    }
                }
            }
            i += 1;
            continue;
        }
        if matches!(tok.kind, TokKind::LineComment | TokKind::BlockComment) {
            i += 1;
            continue;
        }
        if tok.kind == TokKind::Punct {
            let t = tok.text.as_str();
            if paren == 0 && brace == 0 && bracket == 0 && angle == 0 && stop_at.contains(&t) {
                return i;
            }
            match t {
                "(" => paren += 1,
                ")" => {
                    if paren == 0 {
                        return i;
                    }
                    paren -= 1;
                }
                "{" => brace += 1,
                "}" => {
                    if brace == 0 {
                        return i;
                    }
                    brace -= 1;
                }
                "[" => bracket += 1,
                "]" => {
                    if bracket == 0 {
                        return i;
                    }
                    bracket -= 1;
                }
                "<" => angle += 1,
                ">" => {
                    if angle > 0 {
                        angle -= 1;
                    }
                }
                ">>" => angle = (angle - 2).max(0),
                _ => {}
            }
        } else if paren == 0 && brace == 0 && bracket == 0 && angle == 0 {
            if tok.kind == TokKind::Ident && stop_at.contains(&tok.text.as_str()) {
                return i;
            }
        }
        i += 1;
    }
    i
}

fn lower_enum_decl(toks: &[Tok], enum_idx: usize) -> Option<(String, usize)> {
    let name_idx = next_sig(toks, enum_idx + 1)?;
    if toks[name_idx].kind != TokKind::Ident {
        return None;
    }
    let name = toks[name_idx].text.clone();
    let lbrace = next_sig(toks, name_idx + 1)?;
    if toks[lbrace].text != "{" {
        return None;
    }
    let end = skip_balanced(toks, lbrace, "{", "}");
    let inner = &toks[lbrace + 1..end.saturating_sub(1)];
    let mut entries = Vec::new();
    let mut next_num: i64 = 0;
    let mut cur: Vec<Tok> = Vec::new();
    let flush = |cur: &mut Vec<Tok>, entries: &mut Vec<String>, next_num: &mut i64| {
        let sig: Vec<&Tok> = cur
            .iter()
            .filter(|t| !matches!(t.kind, TokKind::Whitespace | TokKind::LineComment | TokKind::BlockComment))
            .collect();
        if let Some(first) = sig.first() {
            let member = first.text.trim();
            if !member.is_empty() {
                if sig.len() >= 3 && sig[1].text == "=" {
                    let val_str: String = sig[2..].iter().map(|t| t.text.as_str()).collect();
                    if let Ok(parsed) = val_str.trim().parse::<i64>() {
                        *next_num = parsed + 1;
                    }
                    entries.push(format!("{member}: {val_str}"));
                } else {
                    entries.push(format!("{member}: {}", *next_num));
                    *next_num += 1;
                }
            }
        }
        cur.clear();
    };
    for t in inner {
        if t.kind == TokKind::Punct && t.text == "," {
            flush(&mut cur, &mut entries, &mut next_num);
        } else {
            cur.push(t.clone());
        }
    }
    flush(&mut cur, &mut entries, &mut next_num);
    let lowered = format!("const {name} = {{ {} }};", entries.join(", "));
    Some((lowered, end))
}

fn is_at_statement_start(toks: &[Tok], idx: usize) -> bool {
    match prev_sig(toks, idx) {
        None => true,
        Some(p) => matches!(toks[p].text.as_str(), ";" | "{" | "}" | "export" | "default"),
    }
}

fn looks_like_param_list(toks: &[Tok], lpar: usize, rpar_excl: usize) -> bool {
    // Check if the token right before `(` is `function`, a function name, or if `(` is followed by `=>` or `: type {` / `: type =>`.
    if let Some(after) = next_sig(toks, rpar_excl) {
        let at = toks[after].text.as_str();
        if at == "=>" || at == "{" {
            return true;
        }
        if at == ":" {
            // Only a return type if followed later by `=>` or `{`.
            let ret_end = skip_type_expr(toks, after + 1, &["=>", "{", ";", ","]);
            if ret_end < toks.len() && matches!(toks[ret_end].text.as_str(), "=>" | "{") {
                return true;
            }
        }
    }
    if let Some(p) = prev_sig(toks, lpar) {
        if toks[p].kind == TokKind::Ident {
            if toks[p].text == "function" || toks[p].text == "constructor" {
                return true;
            }
            if let Some(pp) = prev_sig(toks, p) {
                if toks[pp].text == "function" || toks[pp].text == "async" {
                    return true;
                }
            }
        }
    }
    false
}

/// Strips TypeScript syntax and type annotations into executable JavaScript
/// while preserving string literals, template literals, comments, object literals,
/// and ternary expressions verbatim.
pub fn strip_typescript_to_js(src: &str) -> Result<String, String> {
    if src.trim().is_empty() {
        return Err("script must not be empty".into());
    }
    let toks = lex_ts(src);
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let n = toks.len();
    let mut ternary_depth = 0i32;
    // Track brace contexts: true = object literal / switch-like, false = block/statement.
    let mut brace_is_obj: Vec<bool> = Vec::new();
    // Track when inside a parameter list where `:` means parameter type annotation.
    let mut paren_is_params: Vec<bool> = Vec::new();
    // Track when `let`/`const`/`var` declaration binding expects `: Type` before `=`/`;`/`,`/`\n`.
    let mut in_var_decl = false;
    let mut expect_var_ident = false;
    let mut expect_return_type = false;

    while i < n {
        let tok = &toks[i];
        // Preserve comments and whitespace directly.
        if matches!(
            tok.kind,
            TokKind::Whitespace | TokKind::LineComment | TokKind::BlockComment
        ) {
            out.push_str(&tok.text);
            i += 1;
            continue;
        }
        // Preserve literals verbatim.
        if matches!(
            tok.kind,
            TokKind::StringLit | TokKind::TemplateLit | TokKind::Number
        ) {
            out.push_str(&tok.text);
            expect_var_ident = false;
            i += 1;
            continue;
        }

        let t = tok.text.as_str();
        let stmt_start = is_at_statement_start(&toks, i);

        // Statement-level TS-only declarations.
        if tok.kind == TokKind::Ident && stmt_start {
            // `export interface` / `export type` / `export enum` / `export declare`
            if t == "export" {
                if let Some(ns) = next_sig(&toks, i + 1) {
                    let nt = toks[ns].text.as_str();
                    if matches!(nt, "interface" | "type" | "declare") {
                        // Skip the `export` keyword and let next iteration strip the declaration.
                        i = ns;
                        continue;
                    }
                    if nt == "enum" {
                        if let Some((lowered, end)) = lower_enum_decl(&toks, ns) {
                            out.push_str(&lowered);
                            i = end;
                            continue;
                        }
                    }
                }
            }
            if t == "import" {
                if let Some(ns) = next_sig(&toks, i + 1) {
                    if toks[ns].text == "type" {
                        let end = skip_type_expr(&toks, ns + 1, &[";"]);
                        i = if end < n && toks[end].text == ";" {
                            end + 1
                        } else {
                            end
                        };
                        continue;
                    }
                }
            }
            if t == "interface" {
                if let Some(lbrace) = (i + 1..n).find(|&k| toks[k].text == "{") {
                    i = skip_balanced(&toks, lbrace, "{", "}");
                    continue;
                }
            }
            if t == "type" {
                if let Some(ns) = next_sig(&toks, i + 1) {
                    if toks[ns].kind == TokKind::Ident {
                        if let Some(eq_or_lt) = next_sig(&toks, ns + 1) {
                            if toks[eq_or_lt].text == "=" || toks[eq_or_lt].text == "<" {
                                let end = skip_type_expr(&toks, ns + 1, &[";"]);
                                i = if end < n && toks[end].text == ";" {
                                    end + 1
                                } else {
                                    end
                                };
                                continue;
                            }
                        }
                    }
                }
            }
            if t == "declare" {
                let mut k = i + 1;
                while k < n && toks[k].text != ";" && toks[k].text != "{" {
                    k += 1;
                }
                if k < n && toks[k].text == "{" {
                    i = skip_balanced(&toks, k, "{", "}");
                } else {
                    i = (k + 1).min(n);
                }
                continue;
            }
            if t == "enum" {
                if let Some((lowered, end)) = lower_enum_decl(&toks, i) {
                    out.push_str(&lowered);
                    i = end;
                    continue;
                }
            }
        }

        // Track `let`/`const`/`var`.
        if tok.kind == TokKind::Ident && matches!(t, "let" | "const" | "var") {
            in_var_decl = true;
            expect_var_ident = true;
            out.push_str(t);
            i += 1;
            continue;
        }

        // Strip class/member TS modifiers.
        if tok.kind == TokKind::Ident
            && matches!(t, "public" | "private" | "protected" | "readonly" | "override")
        {
            if let Some(ns) = next_sig(&toks, i + 1) {
                if toks[ns].kind == TokKind::Ident || toks[ns].text == "[" {
                    i = ns;
                    continue;
                }
            }
        }

        // Strip `implements Foo, Bar` before `{`.
        if tok.kind == TokKind::Ident && t == "implements" {
            let end = skip_type_expr(&toks, i + 1, &["{"]);
            i = end;
            continue;
        }

        // Strip `as Type` and `satisfies Type` expressions.
        if tok.kind == TokKind::Ident && matches!(t, "as" | "satisfies") {
            let prev_is_expr = prev_sig(&toks, i).is_some_and(|p| {
                matches!(toks[p].kind, TokKind::Ident | TokKind::Number | TokKind::StringLit | TokKind::TemplateLit)
                    || matches!(toks[p].text.as_str(), ")" | "]" | "}" | "!")
            });
            if prev_is_expr {
                // Trim trailing single space added before `as`/`satisfies`.
                if out.ends_with(' ') {
                    out.pop();
                }
                let end = skip_type_expr(
                    &toks,
                    i + 1,
                    &[";", ",", ")", "]", "}", "=>", "&&", "||", "??", "?", ":", "+", "-", "*", "/", "=", "==", "===", "!=", "!=="],
                );
                i = end;
                continue;
            }
        }

        // Strip generics on `function foo<T>(...)` / `class Foo<T>`.
        if tok.kind == TokKind::Punct && t == "<" {
            if let Some(p) = prev_sig(&toks, i) {
                if toks[p].kind == TokKind::Ident {
                    let is_decl_generic = prev_sig(&toks, p).is_some_and(|pp| {
                        matches!(toks[pp].text.as_str(), "function" | "class")
                    }) || toks[p].text == "function";
                    if is_decl_generic {
                        let end = skip_balanced(&toks, i, "<", ">");
                        if end < n {
                            i = end;
                            continue;
                        }
                    }
                }
            }
        }

        // Track parens and parameter-list typing.
        if tok.kind == TokKind::Punct && t == "(" {
            let rpar_excl = skip_balanced(&toks, i, "(", ")");
            let is_params = looks_like_param_list(&toks, i, rpar_excl);
            paren_is_params.push(is_params);
            expect_return_type = is_params;
            out.push_str(t);
            i += 1;
            continue;
        }
        if tok.kind == TokKind::Punct && t == ")" {
            let was_params = paren_is_params.pop().unwrap_or(false);
            out.push_str(t);
            i += 1;
            if was_params || expect_return_type {
                if let Some(ns) = next_sig(&toks, i) {
                    if toks[ns].text == ":" {
                        let after_ret = skip_type_expr(&toks, ns + 1, &["=>", "{", ";"]);
                        if after_ret < n && matches!(toks[after_ret].text.as_str(), "=>" | "{") {
                            i = after_ret;
                            if !out.ends_with(' ') {
                                out.push(' ');
                            }
                        }
                    }
                }
                expect_return_type = false;
            }
            continue;
        }

        // Strip optional param marker `name?: Type`.
        if tok.kind == TokKind::Punct && t == "?" {
            if paren_is_params.last().copied().unwrap_or(false) {
                if let Some(ns) = next_sig(&toks, i + 1) {
                    if toks[ns].text == ":" {
                        i = ns;
                        continue;
                    }
                }
            }
            ternary_depth += 1;
            out.push_str(t);
            i += 1;
            continue;
        }

        // Track braces: object literal vs block statement.
        if tok.kind == TokKind::Punct && t == "{" {
            let is_obj = match prev_sig(&toks, i) {
                None => false,
                Some(p) => matches!(
                    toks[p].text.as_str(),
                    "=" | "(" | "[" | "," | ":" | "return" | "?"
                ),
            };
            brace_is_obj.push(is_obj);
            expect_var_ident = false;
            out.push_str(t);
            i += 1;
            continue;
        }
        if tok.kind == TokKind::Punct && t == "}" {
            brace_is_obj.pop();
            out.push_str(t);
            i += 1;
            continue;
        }

        // Non-null assertion `!` after identifier / `)` / `]`.
        if tok.kind == TokKind::Punct && t == "!" {
            let is_postfix = prev_sig(&toks, i).is_some_and(|p| {
                matches!(toks[p].kind, TokKind::Ident)
                    || matches!(toks[p].text.as_str(), ")" | "]")
            });
            let next_is_eq = i + 1 < n && toks[i + 1].text == "=";
            if is_postfix && !next_is_eq {
                i += 1;
                continue;
            }
        }

        // Type annotations after `:` (only in var decl or param list, never in object literals or ternaries).
        if tok.kind == TokKind::Punct && t == ":" {
            if ternary_depth > 0 {
                ternary_depth -= 1;
                out.push_str(t);
                i += 1;
                continue;
            }
            let in_params = paren_is_params.last().copied().unwrap_or(false);
            let in_obj = brace_is_obj.last().copied().unwrap_or(false);
            if in_params {
                let end = skip_type_expr(&toks, i + 1, &[",", ")", "="]);
                i = end;
                continue;
            }
            if in_var_decl && !in_obj {
                let end = skip_type_expr(&toks, i + 1, &["=", ";", ","]);
                if end < n && toks[end].text == "=" && !out.ends_with(|c: char| c.is_whitespace()) {
                    out.push(' ');
                }
                in_var_decl = false;
                i = end;
                continue;
            }
            out.push_str(t);
            i += 1;
            continue;
        }

        if tok.kind == TokKind::Punct && (t == ";" || t == "=") {
            if t == ";" {
                in_var_decl = false;
                ternary_depth = 0;
            } else if t == "=" && !expect_var_ident {
                in_var_decl = false;
            }
            expect_var_ident = false;
            out.push_str(t);
            i += 1;
            continue;
        }

        if tok.kind == TokKind::Ident && expect_var_ident {
            expect_var_ident = false;
        }
        out.push_str(&tok.text);
        i += 1;
    }

    Ok(out.trim().to_string())
}

// ============================================================================
// 3. Auto Script & Live-Page REPL Evaluator
// ============================================================================

#[derive(Clone, Debug, Default)]
pub struct AutoPageEvalContext {
    pub tab_id: usize,
    pub canonical: String,
    pub title: String,
    pub kernel: String,
    pub states: Vec<(String, String)>,
    pub texts: Vec<String>,
    pub buttons: Vec<(usize, String, String)>,
    pub autodown_body: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoEvalAction {
    None,
    ClickButton(usize),
    DispatchMessage(String),
}

#[derive(Clone, Debug)]
pub struct AutoEvalOutcome {
    pub ok: bool,
    pub output: String,
    pub stdout: String,
    pub stderr: String,
    pub elapsed_ms: u64,
    pub action: AutoEvalAction,
}

fn wrap_auto_snippet(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.contains("fn main") {
        return trimmed.to_string();
    }
    // Single-line bare expression without statement keyword -> return it from `fn main() int`.
    let looks_stmt = trimmed.starts_with("let ")
        || trimmed.starts_with("mut ")
        || trimmed.starts_with("var ")
        || trimmed.starts_with("for ")
        || trimmed.starts_with("if ")
        || trimmed.starts_with("while ")
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("return ")
        || trimmed.starts_with("print(")
        || trimmed.starts_with("say(")
        || trimmed.contains('\n')
        || trimmed.contains(';');
    if !looks_stmt {
        format!("fn main() int {{\n  return {trimmed}\n}}")
    } else if trimmed.starts_with("return ") {
        format!("fn main() int {{\n  {trimmed}\n}}")
    } else {
        format!("fn main() {{\n  {}\n}}", trimmed.replace('\n', "\n  "))
    }
}

fn run_auto_via_worker(source: &str) -> Result<AutoEvalOutcome, AutoEvalOutcome> {
    let started = Instant::now();
    let req = json!({
        "recipe": ace_av::language_source_worker::RECIPE,
        "nonce": "0".repeat(64),
        "source_b64": base64::engine::general_purpose::STANDARD.encode(source),
        "source_path": "devtools-console.at",
        "entry": "d_main",
        "steps": [{"op": "run"}],
        "caps": [
            ace_core::source::AUTO_SOURCE_ADMISSION_CAP,
            ace_core::source::cst::CT_CAPABILITY,
            "console.stdout",
            "console.stderr",
        ],
    });
    let resp = ace_av::language_source_worker::serve(&req).map_err(|err| AutoEvalOutcome {
        ok: false,
        output: err,
        stdout: String::new(),
        stderr: String::new(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        action: AutoEvalAction::None,
    })?;
    let step = &resp["steps"][0];
    let decode_b64 = |field: &str| -> String {
        step["console"][field]
            .as_str()
            .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default()
    };
    let stdout = decode_b64("stdout_b64");
    let stderr = decode_b64("stderr_b64");
    let outcome_kind = step["outcome"].as_str().unwrap_or("infra");
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if outcome_kind == "success" || outcome_kind == "exit" {
        let output = if let Some(vt) = step.get("value_text").and_then(|v| v.as_str()) {
            vt.to_string()
        } else if let Some(v) = step.get("value").filter(|v| !v.is_null()) {
            v.to_string()
        } else if !stdout.is_empty() {
            stdout.trim_end().to_string()
        } else {
            "()".to_string()
        };
        Ok(AutoEvalOutcome {
            ok: true,
            output,
            stdout,
            stderr,
            elapsed_ms,
            action: AutoEvalAction::None,
        })
    } else {
        let msg = if let Some(d) = step.get("diag").filter(|v| !v.is_null()) {
            let code = d.get("code").and_then(|v| v.as_str()).unwrap_or("diag");
            let m = d.get("message").and_then(|v| v.as_str()).unwrap_or("");
            format!("{code}: {m}")
        } else if let Some(tr) = step.get("trap").and_then(|v| v.as_str()) {
            format!("trap: {tr}")
        } else {
            format!("outcome: {outcome_kind}")
        };
        Err(AutoEvalOutcome {
            ok: false,
            output: msg,
            stdout,
            stderr,
            elapsed_ms,
            action: AutoEvalAction::None,
        })
    }
}

/// Evaluates an Auto console directive (`:state`, `:texts`, `:buttons`, `:doc`,
/// `:click <idx>`, `:dispatch <msg>`, `.<field>`) or a real Auto script via
/// `ace_av::language_source_worker::serve`.
pub fn eval_auto_script(source: &str, ctx: &AutoPageEvalContext) -> AutoEvalOutcome {
    let started = Instant::now();
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return AutoEvalOutcome {
            ok: false,
            output: "脚本为空".into(),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: 0,
            action: AutoEvalAction::None,
        };
    }

    // Direct live-page REPL directives.
    if trimmed == ":help" {
        return AutoEvalOutcome {
            ok: true,
            output: [
                "Auto DevTools 控制台命令:",
                "  :state / .state    查看当前 Auto 页面状态",
                "  :texts             查看当前页面文本节点",
                "  :buttons           查看可点击按钮与索引",
                "  :doc               查看 AutoDown 文档预览",
                "  :click <idx>       触发指定索引的按钮",
                "  :dispatch <msg>    派发命名消息到当前页",
                "  .<field>           读取当前页面状态字段",
                "  <Auto 表达式/脚本> 直接通过 ace-av 运行（如 1 + 2 * 3 或 fn main() int { return 42 }）",
            ]
            .join("\n"),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::None,
        };
    }
    if trimmed == ":state" || trimmed == ".state" {
        let map: serde_json::Map<String, serde_json::Value> = ctx
            .states
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        return AutoEvalOutcome {
            ok: true,
            output: serde_json::to_string_pretty(&map).unwrap_or_else(|_| "{}".into()),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::None,
        };
    }
    if trimmed == ":texts" {
        return AutoEvalOutcome {
            ok: true,
            output: serde_json::to_string_pretty(&ctx.texts).unwrap_or_else(|_| "[]".into()),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::None,
        };
    }
    if trimmed == ":buttons" {
        let items: Vec<serde_json::Value> = ctx
            .buttons
            .iter()
            .map(|(idx, label, msg)| json!({"index": idx, "label": label, "msg": msg}))
            .collect();
        return AutoEvalOutcome {
            ok: true,
            output: serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into()),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::None,
        };
    }
    if trimmed == ":doc" {
        let out = match ctx.autodown_body.as_deref() {
            Some(body) if !body.is_empty() => {
                let preview: String = body.chars().take(1200).collect();
                format!(
                    "title: {}\ncanonical: {}\nbytes: {}\n---\n{}",
                    ctx.title,
                    ctx.canonical,
                    body.len(),
                    preview
                )
            }
            _ => format!("当前页签 ({}) 不是 AutoDown 文档页", ctx.kernel),
        };
        return AutoEvalOutcome {
            ok: ctx.autodown_body.is_some(),
            output: out,
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::None,
        };
    }
    if let Some(arg) = trimmed.strip_prefix(":click") {
        let s = arg.trim();
        return match s.parse::<usize>() {
            Ok(idx) => AutoEvalOutcome {
                ok: true,
                output: format!("已请求点击按钮 #{idx}"),
                stdout: String::new(),
                stderr: String::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                action: AutoEvalAction::ClickButton(idx),
            },
            Err(_) => AutoEvalOutcome {
                ok: false,
                output: format!("无效的按钮索引: `{s}`（用法: :click 0）"),
                stdout: String::new(),
                stderr: String::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                action: AutoEvalAction::None,
            },
        };
    }
    if let Some(arg) = trimmed.strip_prefix(":dispatch") {
        let msg = arg.trim().trim_start_matches('.').to_string();
        if msg.is_empty() {
            return AutoEvalOutcome {
                ok: false,
                output: "用法: :dispatch <MsgName>".into(),
                stdout: String::new(),
                stderr: String::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                action: AutoEvalAction::None,
            };
        }
        return AutoEvalOutcome {
            ok: true,
            output: format!("已请求派发消息 .{msg}"),
            stdout: String::new(),
            stderr: String::new(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            action: AutoEvalAction::DispatchMessage(msg),
        };
    }
    if let Some(field) = trimmed.strip_prefix('.') {
        if !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            if let Some((_, val)) = ctx.states.iter().find(|(k, _)| k == field) {
                return AutoEvalOutcome {
                    ok: true,
                    output: val.clone(),
                    stdout: String::new(),
                    stderr: String::new(),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    action: AutoEvalAction::None,
                };
            }
            let keys: Vec<&str> = ctx.states.iter().map(|(k, _)| k.as_str()).collect();
            return AutoEvalOutcome {
                ok: false,
                output: if keys.is_empty() {
                    format!("未找到状态字段 `.{field}`（当前页面无活跃 Auto 状态）")
                } else {
                    format!("未找到状态字段 `.{field}`；可用字段: {}", keys.join(", "))
                },
                stdout: String::new(),
                stderr: String::new(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                action: AutoEvalAction::None,
            };
        }
    }

    // Real Auto language evaluation via `ace_av::language_source_worker::serve`.
    let candidate = wrap_auto_snippet(trimmed);
    match run_auto_via_worker(&candidate) {
        Ok(res) => res,
        Err(err) => err,
    }
}

// ============================================================================
// 4. Live Network Log & AutoUI State Time-Travel Diff (PLAN-075)
// ============================================================================

pub const MAX_NETWORK_LOG_ENTRIES: usize = 200;
pub const MAX_STATE_TIMELINE_SNAPSHOTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevToolsNetworkEntry {
    pub request_id: String,
    pub tab_id: usize,
    pub method: String,
    pub url: String,
    pub host: String,
    pub resource_type: String,
    pub status: u16,
    pub failed: bool,
    pub error_text: String,
    pub mime_type: String,
    pub bytes: u64,
    pub duration_ms: u64,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DevToolsNetworkLog {
    entries: Vec<DevToolsNetworkEntry>,
}

impl DevToolsNetworkLog {
    pub fn record_or_update(&mut self, incoming: DevToolsNetworkEntry) {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.tab_id == incoming.tab_id && e.request_id == incoming.request_id)
        {
            if !incoming.method.is_empty() {
                existing.method = incoming.method;
            }
            if !incoming.url.is_empty() {
                existing.url = incoming.url;
            }
            if !incoming.host.is_empty() {
                existing.host = incoming.host;
            }
            if !incoming.resource_type.is_empty() {
                existing.resource_type = incoming.resource_type;
            }
            if incoming.status != 0 {
                existing.status = incoming.status;
            }
            existing.failed = existing.failed || incoming.failed || existing.status >= 400;
            if !incoming.error_text.is_empty() {
                existing.error_text = incoming.error_text;
            }
            if !incoming.mime_type.is_empty() {
                existing.mime_type = incoming.mime_type;
            }
            if incoming.bytes > 0 {
                existing.bytes = incoming.bytes;
            }
            if incoming.duration_ms > 0 {
                existing.duration_ms = incoming.duration_ms;
            }
            if incoming.timestamp_ms > 0 {
                existing.timestamp_ms = incoming.timestamp_ms;
            }
            return;
        }
        self.entries.push(incoming);
        if self.entries.len() > MAX_NETWORK_LOG_ENTRIES {
            let overflow = self.entries.len() - MAX_NETWORK_LOG_ENTRIES;
            self.entries.drain(0..overflow);
        }
    }

    pub fn entries_for_tab(
        &self,
        tab_id: usize,
        filter_query: &str,
        failed_only: bool,
    ) -> Vec<DevToolsNetworkEntry> {
        let q = filter_query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|e| e.tab_id == tab_id)
            .filter(|e| !failed_only || e.failed)
            .filter(|e| {
                if q.is_empty() {
                    true
                } else {
                    e.url.to_ascii_lowercase().contains(&q)
                        || e.host.to_ascii_lowercase().contains(&q)
                        || e.resource_type.to_ascii_lowercase().contains(&q)
                        || e.error_text.to_ascii_lowercase().contains(&q)
                        || e.status.to_string().contains(&q)
                }
            })
            .cloned()
            .collect()
    }

    pub fn clear_tab(&mut self, tab_id: usize) {
        self.entries.retain(|e| e.tab_id != tab_id);
    }

    pub fn clear_all(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateDiffKind {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateFieldDiff {
    pub key: String,
    pub kind: StateDiffKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateSnapshot {
    pub seq: u64,
    pub tab_id: usize,
    pub trigger: String,
    pub timestamp_ms: u64,
    pub fields: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateTimelineEntry {
    pub seq: u64,
    pub tab_id: usize,
    pub trigger: String,
    pub timestamp_ms: u64,
    pub field_count: usize,
    pub diffs: Vec<StateFieldDiff>,
}

impl StateTimelineEntry {
    pub fn diff_summary(&self) -> String {
        if self.diffs.is_empty() {
            return "无变更".to_string();
        }
        let added = self
            .diffs
            .iter()
            .filter(|d| d.kind == StateDiffKind::Added)
            .count();
        let changed = self
            .diffs
            .iter()
            .filter(|d| d.kind == StateDiffKind::Changed)
            .count();
        let removed = self
            .diffs
            .iter()
            .filter(|d| d.kind == StateDiffKind::Removed)
            .count();
        format!("+{added} / ~{changed} / -{removed}")
    }
}

pub fn compute_state_diff(
    prev: &std::collections::BTreeMap<String, String>,
    next: &std::collections::BTreeMap<String, String>,
) -> Vec<StateFieldDiff> {
    let mut keys: std::collections::BTreeSet<&String> = std::collections::BTreeSet::new();
    keys.extend(prev.keys());
    keys.extend(next.keys());
    let mut out = Vec::new();
    for k in keys {
        match (prev.get(k), next.get(k)) {
            (None, Some(after)) => out.push(StateFieldDiff {
                key: k.clone(),
                kind: StateDiffKind::Added,
                before: None,
                after: Some(after.clone()),
            }),
            (Some(before), None) => out.push(StateFieldDiff {
                key: k.clone(),
                kind: StateDiffKind::Removed,
                before: Some(before.clone()),
                after: None,
            }),
            (Some(before), Some(after)) if before != after => out.push(StateFieldDiff {
                key: k.clone(),
                kind: StateDiffKind::Changed,
                before: Some(before.clone()),
                after: Some(after.clone()),
            }),
            _ => {}
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct DevToolsStateTimeline {
    next_seq: u64,
    snapshots: Vec<StateSnapshot>,
}

impl DevToolsStateTimeline {
    pub fn record(
        &mut self,
        tab_id: usize,
        trigger: &str,
        fields: std::collections::BTreeMap<String, String>,
    ) -> StateTimelineEntry {
        self.next_seq += 1;
        let seq = self.next_seq;
        let prev = self
            .snapshots
            .iter()
            .rev()
            .find(|s| s.tab_id == tab_id)
            .map(|s| &s.fields);
        let diffs = match prev {
            Some(p) => compute_state_diff(p, &fields),
            None => fields
                .iter()
                .map(|(k, v)| StateFieldDiff {
                    key: k.clone(),
                    kind: StateDiffKind::Added,
                    before: None,
                    after: Some(v.clone()),
                })
                .collect(),
        };
        let ts = now_ms();
        let field_count = fields.len();
        self.snapshots.push(StateSnapshot {
            seq,
            tab_id,
            trigger: trigger.to_string(),
            timestamp_ms: ts,
            fields,
        });
        if self.snapshots.len() > MAX_STATE_TIMELINE_SNAPSHOTS {
            let overflow = self.snapshots.len() - MAX_STATE_TIMELINE_SNAPSHOTS;
            self.snapshots.drain(0..overflow);
        }
        StateTimelineEntry {
            seq,
            tab_id,
            trigger: trigger.to_string(),
            timestamp_ms: ts,
            field_count,
            diffs,
        }
    }

    pub fn entries_for_tab(&self, tab_id: usize) -> Vec<StateTimelineEntry> {
        let mut prev: Option<&std::collections::BTreeMap<String, String>> = None;
        let mut out = Vec::new();
        for snap in self.snapshots.iter().filter(|s| s.tab_id == tab_id) {
            let diffs = match prev {
                Some(p) => compute_state_diff(p, &snap.fields),
                None => snap
                    .fields
                    .iter()
                    .map(|(k, v)| StateFieldDiff {
                        key: k.clone(),
                        kind: StateDiffKind::Added,
                        before: None,
                        after: Some(v.clone()),
                    })
                    .collect(),
            };
            prev = Some(&snap.fields);
            out.push(StateTimelineEntry {
                seq: snap.seq,
                tab_id: snap.tab_id,
                trigger: snap.trigger.clone(),
                timestamp_ms: snap.timestamp_ms,
                field_count: snap.fields.len(),
                diffs,
            });
        }
        out
    }

    pub fn latest_diff(&self, tab_id: usize) -> Option<StateTimelineEntry> {
        self.entries_for_tab(tab_id).pop()
    }

    pub fn clear_tab(&mut self, tab_id: usize) {
        self.snapshots.retain(|s| s.tab_id != tab_id);
    }

    pub fn clear_all(&mut self) {
        self.snapshots.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_log_merges_filters_and_caps() {
        let mut log = DevToolsNetworkLog::default();
        log.record_or_update(DevToolsNetworkEntry {
            request_id: "r1".into(),
            tab_id: 1,
            method: "GET".into(),
            url: "https://api.example.com/v1/items".into(),
            host: "api.example.com".into(),
            resource_type: "XHR".into(),
            status: 200,
            failed: false,
            error_text: String::new(),
            mime_type: "application/json".into(),
            bytes: 0,
            duration_ms: 0,
            timestamp_ms: 1,
        });
        log.record_or_update(DevToolsNetworkEntry {
            request_id: "r1".into(),
            tab_id: 1,
            method: String::new(),
            url: String::new(),
            host: String::new(),
            resource_type: String::new(),
            status: 0,
            failed: false,
            error_text: String::new(),
            mime_type: String::new(),
            bytes: 512,
            duration_ms: 34,
            timestamp_ms: 2,
        });
        assert_eq!(log.len(), 1);
        let e = log.entries_for_tab(1, "api.example", false);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].bytes, 512);
        assert_eq!(e[0].duration_ms, 34);
        assert!(log.entries_for_tab(1, "", true).is_empty());

        for i in 0..220 {
            log.record_or_update(DevToolsNetworkEntry {
                request_id: format!("req-{i}"),
                tab_id: 1,
                method: "GET".into(),
                url: format!("https://cdn.example.com/{i}"),
                host: "cdn.example.com".into(),
                resource_type: "Script".into(),
                status: if i % 10 == 0 { 500 } else { 200 },
                failed: i % 10 == 0,
                error_text: String::new(),
                mime_type: String::new(),
                bytes: 10,
                duration_ms: 1,
                timestamp_ms: i as u64,
            });
        }
        assert_eq!(log.len(), MAX_NETWORK_LOG_ENTRIES);
    }

    #[test]
    fn state_timeline_tracks_added_changed_removed() {
        let mut tl = DevToolsStateTimeline::default();
        let mut s1 = std::collections::BTreeMap::new();
        s1.insert("count".into(), "0".into());
        s1.insert("old".into(), "x".into());
        let e1 = tl.record(1, "init", s1);
        assert_eq!(e1.diffs.len(), 2);

        let mut s2 = std::collections::BTreeMap::new();
        s2.insert("count".into(), "1".into());
        s2.insert("fresh".into(), "y".into());
        let e2 = tl.record(1, "click#0", s2);
        assert_eq!(e2.diff_summary(), "+1 / ~1 / -1");
    }

    #[test]
    fn userscript_match_patterns_and_wrapper() {
        assert!(snippet_matches_url("*", "https://example.com/a"));
        assert!(!snippet_matches_url("*", "app://auto.gallery/"));
        assert!(snippet_matches_url("*.example.com", "https://example.com/"));
        assert!(snippet_matches_url("*.example.com", "https://docs.example.com/x"));
        assert!(!snippet_matches_url("*.example.com", "https://notexample.com/"));
        assert!(snippet_matches_url("github.com", "https://GITHUB.com/org/repo"));
        assert!(snippet_matches_url("*://*.github.com/org/*", "https://api.github.com/org/r"));
        let wrapped = build_userscript_wrapper_js("snip-9", "console.log(1);");
        assert!(wrapped.contains("__autoscapeUserscriptsRan"));
        assert!(wrapped.contains("snip-9"));
        assert!(wrapped.contains("console.log(1);"));
    }

    #[test]
    fn strip_ts_handles_core_syntax_and_preserves_strings_and_objects() {
        let ts = r#"
        // keep this comment: foo: number
        import type { Foo } from './types';
        export interface User { id: number; meta: { name: string; }; }
        export type ID = string | number;
        declare const DEBUG: boolean;
        enum Role { Admin = 1, Member, Guest = "guest" }
        const url: string = "https://example.com:8080/a:b";
        const obj = { a: 1, b: "x:y", c: true ? "yes" : "no" };
        function greet<T>(name: string, title?: string): string {
          const out: string = (name! as string) + ":" + obj.b;
          return out;
        }
        const add = (x: number, y: number): number => x + y;
        const ok = (obj satisfies { a: number }) != null;
        "#;
        let js = strip_typescript_to_js(ts).unwrap();
        assert!(!js.contains("import type"));
        assert!(!js.contains("interface User"));
        assert!(!js.contains("export type ID"));
        assert!(!js.contains("declare const DEBUG"));
        assert!(js.contains("const Role = { Admin: 1, Member: 2, Guest: \"guest\" };"));
        assert!(js.contains("\"https://example.com:8080/a:b\""));
        assert!(js.contains("{ a: 1, b: \"x:y\", c: true ? \"yes\" : \"no\" }"));
        assert!(js.contains("function greet(name, title) {"));
        assert!(js.contains("const add = (x, y) => x + y;"));
        assert!(!js.contains(" as string"));
        assert!(!js.contains(" satisfies "));
        assert!(js.contains("!= null"));
        assert!(js.contains("// keep this comment: foo: number"));
    }

    #[test]
    fn auto_eval_supports_expressions_and_directives() {
        let ctx = AutoPageEvalContext {
            tab_id: 1,
            canonical: "app://demo".into(),
            title: "Demo".into(),
            kernel: "native_app".into(),
            states: vec![("count".into(), "42".into())],
            texts: vec!["Hello".into()],
            buttons: vec![(0, "Inc".into(), "Increment".into())],
            autodown_body: Some("# Title\n\nBody".into()),
        };
        assert_eq!(eval_auto_script(".count", &ctx).output, "42");
        assert_eq!(eval_auto_script(":click 0", &ctx).action, AutoEvalAction::ClickButton(0));
        assert_eq!(
            eval_auto_script(":dispatch Increment", &ctx).action,
            AutoEvalAction::DispatchMessage("Increment".into())
        );

        let expr = eval_auto_script("1 + 2 * 3", &ctx);
        assert!(expr.ok, "expr failed: {}", expr.output);
        assert_eq!(expr.output, "7");

        let full = eval_auto_script("fn main() int {\n  let x = 20\n  return x + 22\n}", &ctx);
        assert!(full.ok, "full failed: {}", full.output);
        assert_eq!(full.output, "42");
    }
}
