//! Daily browsing capabilities for AutoScape (PLAN-025, Tier 1A):
//! - Undo closed tab stack (`ClosedTabStack`)
//! - Default search engine & atomic persistence (`SearchEngine`, `SearchEngineStore`)
//! - Omnibox autocomplete suggestions (`build_omnibox_suggestions`)
//! - Per-origin page zoom manager & persistence (`ZoomManager`)
//! - Find-in-page state, matching helpers, and safe WebView2 JS builder (`FindInPageState`)

use auto_host_runtime::state_file::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::PathBuf;

pub const MAX_CLOSED_TABS: usize = 32;
pub const DEFAULT_OMNIBOX_SUGGESTIONS: usize = 6;
pub const ZOOM_STEPS: &[f64] = &[
    0.25, 0.33, 0.50, 0.67, 0.75, 0.80, 0.90, 1.00, 1.10, 1.25, 1.50, 1.75, 2.00, 2.50, 3.00, 4.00,
    5.00,
];

// ---------------------------------------------------------------------------
// Undo Close Tab
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedTabRecord {
    pub canonical: String,
    pub title: String,
    pub is_webview: bool,
    pub closed_at_tick: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ClosedTabStack {
    entries: VecDeque<ClosedTabRecord>,
}

impl ClosedTabStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, record: ClosedTabRecord) {
        let addr = record.canonical.trim();
        if addr.is_empty()
            || addr.eq_ignore_ascii_case("about:blank")
            || addr.eq_ignore_ascii_case("about:start")
        {
            return;
        }
        if self.entries.len() >= MAX_CLOSED_TABS {
            self.entries.pop_front();
        }
        self.entries.push_back(record);
    }

    pub fn pop(&mut self) -> Option<ClosedTabRecord> {
        self.entries.pop_back()
    }

    pub fn peek(&self) -> Option<&ClosedTabRecord> {
        self.entries.back()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns up to `limit` most recently closed tabs (newest first).
    pub fn recent(&self, limit: usize) -> Vec<ClosedTabRecord> {
        self.entries.iter().rev().take(limit).cloned().collect()
    }

    /// Removes and returns the record at `recent_index` (0 = most recently closed).
    pub fn take_recent(&mut self, recent_index: usize) -> Option<ClosedTabRecord> {
        if recent_index >= self.entries.len() {
            return None;
        }
        let pos = self.entries.len() - 1 - recent_index;
        self.entries.remove(pos)
    }
}

// ---------------------------------------------------------------------------
// Default Search Engine
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Bing,
    Google,
    Custom {
        name: String,
        url_template: String,
    },
}

impl SearchEngine {
    pub fn label(&self) -> String {
        match self {
            Self::DuckDuckGo => "DuckDuckGo".to_string(),
            Self::Bing => "Bing".to_string(),
            Self::Google => "Google".to_string(),
            Self::Custom { name, .. } => {
                if name.trim().is_empty() {
                    "Custom".to_string()
                } else {
                    name.clone()
                }
            }
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Self::DuckDuckGo => "duckduckgo",
            Self::Bing => "bing",
            Self::Google => "google",
            Self::Custom { .. } => "custom",
        }
    }

    pub fn from_preset(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "duckduckgo" | "ddg" => Some(Self::DuckDuckGo),
            "bing" => Some(Self::Bing),
            "google" => Some(Self::Google),
            _ => None,
        }
    }

    pub fn build_search_url(&self, query: &str) -> String {
        let encoded = percent_encode_query(query.trim());
        match self {
            Self::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded}"),
            Self::Bing => format!("https://www.bing.com/search?q={encoded}"),
            Self::Google => format!("https://www.google.com/search?q={encoded}"),
            Self::Custom { url_template, .. } => {
                if url_template.contains("{query}") {
                    url_template.replace("{query}", &encoded)
                } else {
                    format!("{url_template}{encoded}")
                }
            }
        }
    }
}

/// RFC 3986 percent-encoding for UTF-8 search query bytes.
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0f));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

/// Returns `true` if `input` specifies an explicit URL scheme or forbidden scheme
/// that must never be silently rewritten into a web search query.
pub fn is_explicit_or_forbidden_scheme(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.contains("://") {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "http:",
        "https:",
        "javascript:",
        "data:",
        "blob:",
        "file:",
        "ftp:",
        "app:",
        "add:",
        "about:",
        "auto:",
        "resource:",
        "autoweb:",
        "ape:",
    ];
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

#[derive(Clone, Debug)]
pub struct SearchEngineStore {
    root: PathBuf,
}

impl SearchEngineStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join("search-engine.json")
    }

    pub fn load(&self) -> SearchEngine {
        let Ok(text) = std::fs::read_to_string(self.path()) else {
            return SearchEngine::default();
        };
        serde_json::from_str::<SearchEngine>(&text).unwrap_or_default()
    }

    pub fn save(&self, engine: &SearchEngine) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(engine)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write(&self.path(), &bytes)
    }
}

// ---------------------------------------------------------------------------
// Omnibox Autocomplete
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OmniboxSuggestionKind {
    Tab,
    App,
    Bookmark,
    History,
    Search,
}

impl OmniboxSuggestionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tab => "页签",
            Self::App => "应用",
            Self::Bookmark => "收藏",
            Self::History => "历史",
            Self::Search => "搜索",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmniboxSuggestion {
    pub kind: OmniboxSuggestionKind,
    pub title: String,
    pub target: String,
    pub subtitle: String,
}

#[derive(Clone, Debug)]
pub struct SuggestionSourceItem<'a> {
    pub title: &'a str,
    pub target: &'a str,
    pub subtitle: &'a str,
}

fn looks_like_bare_host_for_search(input: &str) -> bool {
    if input.is_empty()
        || input.contains("://")
        || input.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let authority = input.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port))
            if !h.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            h
        }
        Some(_) => return false,
        None => authority,
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
}

#[allow(clippy::too_many_arguments)]
pub fn build_omnibox_suggestions(
    query: &str,
    tabs: &[SuggestionSourceItem<'_>],
    catalog: &[SuggestionSourceItem<'_>],
    bookmarks: &[SuggestionSourceItem<'_>],
    history: &[SuggestionSourceItem<'_>],
    webview_enabled: bool,
    search_engine: &SearchEngine,
    max_items: usize,
) -> Vec<OmniboxSuggestion> {
    let trimmed = query.trim();
    if trimmed.is_empty() || max_items == 0 {
        return Vec::new();
    }
    let needle = trimmed.to_lowercase();
    let mut out = Vec::with_capacity(max_items);
    let mut seen: HashSet<String> = HashSet::new();

    let push_from = |out: &mut Vec<OmniboxSuggestion>,
                     seen: &mut HashSet<String>,
                     kind: OmniboxSuggestionKind,
                     items: &[SuggestionSourceItem<'_>]| {
        for item in items {
            if out.len() >= max_items {
                break;
            }
            if item.target.trim().is_empty() {
                continue;
            }
            let title_match = item.title.to_lowercase().contains(&needle);
            let target_match = item.target.to_lowercase().contains(&needle);
            let sub_match = item.subtitle.to_lowercase().contains(&needle);
            if !(title_match || target_match || sub_match) {
                continue;
            }
            let key = item.target.trim().to_ascii_lowercase();
            if seen.insert(key) {
                out.push(OmniboxSuggestion {
                    kind,
                    title: if item.title.trim().is_empty() {
                        item.target.to_string()
                    } else {
                        item.title.to_string()
                    },
                    target: item.target.to_string(),
                    subtitle: item.subtitle.to_string(),
                });
            }
        }
    };

    let reserve_search = webview_enabled
        && !is_explicit_or_forbidden_scheme(trimmed)
        && !looks_like_bare_host_for_search(trimmed);

    push_from(&mut out, &mut seen, OmniboxSuggestionKind::Tab, tabs);
    push_from(&mut out, &mut seen, OmniboxSuggestionKind::App, catalog);
    push_from(
        &mut out,
        &mut seen,
        OmniboxSuggestionKind::Bookmark,
        bookmarks,
    );
    push_from(
        &mut out,
        &mut seen,
        OmniboxSuggestionKind::History,
        history,
    );

    if reserve_search {
        let search_url = search_engine.build_search_url(trimmed);
        let key = search_url.to_ascii_lowercase();
        if seen.insert(key) {
            if out.len() >= max_items {
                out.pop();
            }
            out.push(OmniboxSuggestion {
                kind: OmniboxSuggestionKind::Search,
                title: format!("使用 {} 搜索 \"{}\"", search_engine.label(), trimmed),
                target: search_url,
                subtitle: search_engine.label(),
            });
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Per-Origin Page Zoom
// ---------------------------------------------------------------------------

pub fn origin_key_for_address(address: &str) -> String {
    let trimmed = address.trim();
    if let Ok(url) = reqwest::Url::parse(trimmed) {
        if matches!(url.scheme(), "http" | "https") && url.has_host() {
            return match url.port() {
                Some(port) => format!("{}://{}:{port}", url.scheme(), url.host_str().unwrap_or("")),
                None => format!("{}://{}", url.scheme(), url.host_str().unwrap_or("")),
            };
        }
    }
    trimmed.to_string()
}

#[derive(Clone, Debug)]
pub struct ZoomManager {
    path: PathBuf,
    by_origin: BTreeMap<String, f64>,
}

impl ZoomManager {
    pub fn load(config_root: PathBuf) -> Self {
        let path = config_root.join("zoom.json");
        let by_origin = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, f64>>(&s).ok())
            .unwrap_or_default();
        Self { path, by_origin }
    }

    fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.by_origin) {
            let _ = atomic_write(&self.path, &bytes);
        }
    }

    pub fn factor_for(&self, origin: &str) -> f64 {
        self.by_origin
            .get(origin)
            .copied()
            .filter(|f| f.is_finite() && *f >= ZOOM_STEPS[0] && *f <= ZOOM_STEPS[ZOOM_STEPS.len() - 1])
            .unwrap_or(1.0)
    }

    pub fn percent_for(&self, origin: &str) -> i32 {
        (self.factor_for(origin) * 100.0).round() as i32
    }

    pub fn step_in(&mut self, origin: &str) -> f64 {
        let current = self.factor_for(origin);
        let next = ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > current + 0.001)
            .unwrap_or(*ZOOM_STEPS.last().unwrap());
        self.set(origin, next)
    }

    pub fn step_out(&mut self, origin: &str) -> f64 {
        let current = self.factor_for(origin);
        let next = ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < current - 0.001)
            .unwrap_or(ZOOM_STEPS[0]);
        self.set(origin, next)
    }

    pub fn reset(&mut self, origin: &str) -> f64 {
        self.set(origin, 1.0)
    }

    fn set(&mut self, origin: &str, factor: f64) -> f64 {
        let clamped = factor.clamp(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]);
        if (clamped - 1.0).abs() < 0.001 {
            self.by_origin.remove(origin);
        } else {
            self.by_origin.insert(origin.to_string(), clamped);
        }
        self.save();
        clamped
    }
}

// ---------------------------------------------------------------------------
// Find-in-Page
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindInPageState {
    pub open: bool,
    pub query: String,
    pub active_match: usize,
    pub total_matches: usize,
    pub case_sensitive: bool,
}

impl FindInPageState {
    pub fn summary(&self) -> String {
        if self.query.trim().is_empty() {
            String::new()
        } else if self.total_matches == 0 {
            "0 / 0".to_string()
        } else {
            format!("{} / {}", self.active_match.max(1), self.total_matches)
        }
    }
}

/// Counts non-overlapping UTF-8-safe occurrences of `needle` inside `haystack`.
pub fn count_text_matches(haystack: &str, needle: &str, case_sensitive: bool) -> usize {
    if needle.is_empty() || haystack.is_empty() {
        return 0;
    }
    if case_sensitive {
        haystack.matches(needle).count()
    } else {
        let h = haystack.to_lowercase();
        let n = needle.to_lowercase();
        if n.is_empty() {
            0
        } else {
            h.matches(&n).count()
        }
    }
}

/// Advances a 1-based match cursor cyclically within `1..=total` (or `0` when `total == 0`).
pub fn advance_match(active: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    if active == 0 || active > total {
        return if forward { 1 } else { total };
    }
    if forward {
        if active >= total {
            1
        } else {
            active + 1
        }
    } else if active <= 1 {
        total
    } else {
        active - 1
    }
}

/// Builds a safe, injection-free JavaScript snippet for WebView2 `ExecuteScript`.
pub fn build_webview_find_script(query: &str, forward: bool, clear: bool) -> String {
    let q_json = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".to_string());
    if clear || query.is_empty() {
        return format!(
            "(() => {{ try {{ const s = window.getSelection(); if (s) s.removeAllRanges(); }} catch (_) {{}} return {{ query: {q_json}, total: 0, found: false }}; }})()"
        );
    }
    let backwards = if forward { "false" } else { "true" };
    format!(
        "(() => {{ \
            const q = {q_json}; \
            const text = (document.body && document.body.innerText) ? document.body.innerText : ''; \
            const h = text.toLowerCase(); \
            const n = q.toLowerCase(); \
            let total = 0; \
            if (n.length > 0) {{ \
                let idx = 0; \
                while ((idx = h.indexOf(n, idx)) !== -1) {{ total++; idx += n.length; }} \
            }} \
            let found = false; \
            if (total > 0 && typeof window.find === 'function') {{ \
                found = Boolean(window.find(q, false, {backwards}, true, false, false, false)); \
            }} \
            return {{ query: q, total, found }}; \
        }})()"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_tab_stack_lifo_cap_and_blank_skip() {
        let mut stack = ClosedTabStack::new();
        stack.push(ClosedTabRecord {
            canonical: "about:blank".into(),
            title: "新标签页".into(),
            is_webview: false,
            closed_at_tick: 1,
        });
        assert!(stack.is_empty());

        for i in 0..(MAX_CLOSED_TABS + 5) {
            stack.push(ClosedTabRecord {
                canonical: format!("https://example.com/{i}"),
                title: format!("Page {i}"),
                is_webview: true,
                closed_at_tick: i,
            });
        }
        assert_eq!(stack.len(), MAX_CLOSED_TABS);
        assert_eq!(
            stack.pop().unwrap().canonical,
            format!("https://example.com/{}", MAX_CLOSED_TABS + 4)
        );
    }

    #[test]
    fn search_engine_encoding_persistence_and_scheme_guard() {
        assert!(is_explicit_or_forbidden_scheme("http://"));
        assert!(is_explicit_or_forbidden_scheme("javascript:alert(1)"));
        assert!(is_explicit_or_forbidden_scheme("data:text/html,hi"));
        assert!(is_explicit_or_forbidden_scheme("app:foo"));
        assert!(is_explicit_or_forbidden_scheme("about:blank"));
        assert!(!is_explicit_or_forbidden_scheme("rust webview2 tutorial"));
        assert!(!is_explicit_or_forbidden_scheme("你好 世界"));

        let url = SearchEngine::DuckDuckGo.build_search_url("rust 中文 & api");
        assert!(url.starts_with("https://duckduckgo.com/?q=rust%20"));
        assert!(url.contains("%26"));
        assert!(url.contains("%E4%B8%AD%E6%96%87"));

        let custom = SearchEngine::Custom {
            name: "Local".into(),
            url_template: "https://search.example/?k={query}".into(),
        };
        assert_eq!(
            custom.build_search_url("a b"),
            "https://search.example/?k=a%20b"
        );

        let dir = tempfile::tempdir().unwrap();
        let store = SearchEngineStore::new(dir.path().to_path_buf());
        assert_eq!(store.load(), SearchEngine::DuckDuckGo);
        store.save(&SearchEngine::Bing).unwrap();
        assert_eq!(store.load(), SearchEngine::Bing);
    }

    #[test]
    fn zoom_manager_steps_isolates_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let mut zm = ZoomManager::load(dir.path().to_path_buf());
        let o1 = origin_key_for_address("https://example.com:8443/path?a=1");
        let o2 = origin_key_for_address("https://other.example/index");
        assert_eq!(o1, "https://example.com:8443");
        assert_eq!(zm.percent_for(&o1), 100);
        assert_eq!(zm.step_in(&o1), 1.10);
        assert_eq!(zm.step_in(&o1), 1.25);
        assert_eq!(zm.percent_for(&o1), 125);
        assert_eq!(zm.percent_for(&o2), 100);

        let reloaded = ZoomManager::load(dir.path().to_path_buf());
        assert_eq!(reloaded.percent_for(&o1), 125);
        assert_eq!(zm.step_out(&o1), 1.10);
        assert_eq!(zm.reset(&o1), 1.0);
        assert_eq!(zm.percent_for(&o1), 100);
    }

    #[test]
    fn omnibox_suggestions_rank_dedup_and_search_fallback() {
        let tabs = [SuggestionSourceItem {
            title: "Counter".into(),
            target: "app://auto.demo.counter/",
            subtitle: "已打开",
        }];
        let catalog = [
            SuggestionSourceItem {
                title: "Counter".into(),
                target: "app://auto.demo.counter/",
                subtitle: "示例",
            },
            SuggestionSourceItem {
                title: "Clock".into(),
                target: "app://auto.demo.clock/",
                subtitle: "示例",
            },
        ];
        let bookmarks = [SuggestionSourceItem {
            title: "Counter Notes".into(),
            target: "https://notes.example/counter",
            subtitle: "收藏",
        }];
        let history = [SuggestionSourceItem {
            title: "Counter History".into(),
            target: "https://hist.example/counter",
            subtitle: "历史",
        }];

        let items = build_omnibox_suggestions(
            "counter",
            &tabs,
            &catalog,
            &bookmarks,
            &history,
            true,
            &SearchEngine::Google,
            4,
        );
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].kind, OmniboxSuggestionKind::Tab);
        assert_eq!(items[1].kind, OmniboxSuggestionKind::Bookmark);
        assert_eq!(items[2].kind, OmniboxSuggestionKind::History);
        assert_eq!(items[3].kind, OmniboxSuggestionKind::Search);
        assert!(items[3].target.starts_with("https://www.google.com/search?q=counter"));

        // Explicit scheme disables search fallback.
        let scheme_items = build_omnibox_suggestions(
            "javascript:alert(1)",
            &tabs,
            &catalog,
            &bookmarks,
            &history,
            true,
            &SearchEngine::Google,
            4,
        );
        assert!(scheme_items.is_empty());
    }

    #[test]
    fn find_helpers_and_js_escaping() {
        assert_eq!(count_text_matches("Hello hello HELLO", "hello", false), 3);
        assert_eq!(count_text_matches("Hello hello HELLO", "hello", true), 1);
        assert_eq!(count_text_matches("你好你好", "你好", false), 2);
        assert_eq!(count_text_matches("abc", "", false), 0);

        assert_eq!(advance_match(0, 0, true), 0);
        assert_eq!(advance_match(0, 3, true), 1);
        assert_eq!(advance_match(3, 3, true), 1);
        assert_eq!(advance_match(1, 3, false), 3);
        assert_eq!(advance_match(2, 3, false), 1);

        let js = build_webview_find_script("a\"b\\c\nline", true, false);
        assert!(js.contains("\"a\\\"b\\\\c\\nline\""));
    }
}
