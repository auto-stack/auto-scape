//! Evernote-Style Offline Web Clipper, Rich AutoDown Converter & AutoNotes OS Bridge
//! (PLAN-043 / Design 35, upgraded in PLAN-072 / Design 37).
//!
//! Strictly follows `auto-notes/docs/specs/notes/featurepack-service-and-editor.md`,
//! `entry-and-knowledge-adapters.md`, and `quick-card-assets.md`:
//! - Dual-layer ad/banner/popup stripping (DOM clone script + Rust HTML sanitizer)
//! - Rich AutoDown output with callouts, code fences, pipe tables, images, and videos
//! - Atomic local offline media caching under `clips/<clip_id>/assets/`
//! - Frozen 7-key closed `source` snapshot (`book_id`, `source_hash`, `title`, `author`, `quote`, optional `chapter`, `locator`)
//! - Real SHA-256 `source_hash` (strictly rejects sentinel `"v1"`)
//! - `POST /api/entry/v1/source/capture` with ALL 7 envelope fields present
//! - `POST /api/fp/v1/capture` native FeaturePack endpoint
//! - `POST /api/assets/v1/import` best-effort media & full `clip.ad` import
//! - `POST /api/fp/v1/tags` best-effort tag sync (<=10 tags, <=32 UTF-8 bytes each)
//! - Offline Launcher handoff (`<dir>/incoming/<op>.json`)
//! - Upgraded Jade snapshot bundle (`note.ad`, `note.json`, `note.md`, `note.txt`, `source.json`, `attachments/`, `manifest.json`)

use crate::ai_guardrails::extract_host;
use crate::page_tools::html_unescape;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const NOTES_FP_INTERFACE: &str = "notes.fpack/1";
pub const DEFAULT_NOTES_FP_URL: &str = "http://127.0.0.1:17819";
pub const MAX_CLIP_MEDIA_ASSETS: usize = 16;
pub const MAX_CLIP_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_CLIP_VIDEO_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_NOTES_BODY_BYTES: usize = 15_500;
pub const MAX_NOTES_TAGS: usize = 10;
pub const MAX_NOTES_TAG_BYTES: usize = 32;

const MAX_ASSET_IMPORT_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ASSET_IMPORT_VIDEO_BYTES: u64 = 200 * 1024 * 1024;
const MAX_ASSET_IMPORT_FILE_BYTES: u64 = 64 * 1024 * 1024;

const FORBIDDEN_ASSET_EXTS: &[&str] = &["exe", "bat", "cmd", "com", "scr", "msi", "ps1"];

const VIDEO_EMBED_HOSTS: &[&str] = &[
    "youtube.com",
    "youtube-nocookie.com",
    "youtu.be",
    "bilibili.com",
    "vimeo.com",
    "v.qq.com",
    "youku.com",
    "dailymotion.com",
];

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            _ if c.is_control() => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "asset".to_string()
    } else {
        truncate_chars(trimmed, 96)
    }
}

fn escape_autodown_attr(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn escape_md_alt(s: &str) -> String {
    s.replace(['[', ']'], " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

// ============================================================================
// 0. Clip Modes, Media Metadata & Extracted Clip Types (PLAN-072)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipMode {
    #[default]
    Article,
    FullPage,
    Selection,
    Bookmark,
}

impl ClipMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Article => "article",
            Self::FullPage => "full_page",
            Self::Selection => "selection",
            Self::Bookmark => "bookmark",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full" | "full_page" | "fullpage" => Self::FullPage,
            "selection" | "select" => Self::Selection,
            "bookmark" | "link" => Self::Bookmark,
            _ => Self::Article,
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Article => "正文精简",
            Self::FullPage => "整页",
            Self::Selection => "选区",
            Self::Bookmark => "书签",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipMediaKind {
    Image,
    Video,
}

impl ClipMediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipMediaAsset {
    pub kind: ClipMediaKind,
    pub original_url: String,
    pub local_path: String,
    pub mime: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedWebClip {
    pub url: String,
    pub title: String,
    pub author: String,
    pub site_name: String,
    pub published_at: String,
    pub excerpt: String,
    pub autodown_body: String,
    pub plain_text: String,
    pub stripped_noise_count: usize,
    /// `(kind, absolute_url, caption)`
    pub media_urls: Vec<(ClipMediaKind, String, String)>,
    pub clip_mode: ClipMode,
}

// ============================================================================
// 1. Frozen `notes.fpack/1` T-06 Source Snapshot & Discovery Config
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotesCapabilityConfig {
    pub base_url: String,
    pub cred: String,
    pub handoff_dir: PathBuf,
    pub export_dir: PathBuf,
}

impl NotesCapabilityConfig {
    /// Env discovery priority per `featurepack-v0.md §2.4`:
    /// `015_NOTES_DAEMON` > `NOTES_DAEMON` > `AUTOSCAPE_NOTES_FP_URL` > settings URL > default.
    pub fn discover(settings_url: &str, config_root: &Path) -> Self {
        let non_empty_env = |key: &str| {
            std::env::var(key)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let base_url = non_empty_env("015_NOTES_DAEMON")
            .or_else(|| non_empty_env("NOTES_DAEMON"))
            .or_else(|| non_empty_env("AUTOSCAPE_NOTES_FP_URL"))
            .or_else(|| {
                let s = settings_url.trim();
                (!s.is_empty()).then(|| s.to_string())
            })
            .unwrap_or_else(|| DEFAULT_NOTES_FP_URL.to_string())
            .trim_end_matches('/')
            .to_string();
        let cred = non_empty_env("NOTES_FP_CRED").unwrap_or_default();
        let handoff_dir = non_empty_env("NOTES_HANDOFF_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| config_root.join("notes-handoff"));
        let export_dir = non_empty_env("NOTES_EXPORT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| config_root.join("jade-exports"));
        Self {
            base_url,
            cred,
            handoff_dir,
            export_dir,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSourceLocator {
    pub kind: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v: Option<i64>,
}

/// Frozen 7-key closed schema required by `notes.fpack/1` (`fp_capture` & `entry/v1/source/capture`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesFpSourceSnapshot {
    pub book_id: String,
    pub source_hash: String,
    pub title: String,
    pub author: String,
    pub quote: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter: Option<i64>,
    pub locator: NotesSourceLocator,
}

pub fn validate_operation_id(op_id: &str) -> Result<(), String> {
    let s = op_id.trim();
    if s.is_empty() || s.len() > 100 {
        return Err("operation_id must be 1..=100 chars".into());
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return Err(format!("invalid character in operation_id `{s}`"));
    }
    Ok(())
}

pub fn validate_frozen_source(src: &NotesFpSourceSnapshot) -> Result<(), String> {
    let check_len = |name: &str, val: &str, max_len: usize| -> Result<(), String> {
        if val.trim().is_empty() {
            return Err(format!("source.{name} must not be empty"));
        }
        if val.chars().count() > max_len {
            return Err(format!("source.{name} exceeds {max_len} chars"));
        }
        Ok(())
    };
    check_len("book_id", &src.book_id, 128)?;
    check_len("source_hash", &src.source_hash, 128)?;
    if src.source_hash.trim() == "v1" {
        return Err("source.source_hash must not be sentinel \"v1\"".into());
    }
    check_len("title", &src.title, 256)?;
    check_len("author", &src.author, 256)?;
    check_len("quote", &src.quote, 256)?;
    check_len("locator.kind", &src.locator.kind, 64)?;
    check_len("locator.value", &src.locator.value, 1024)?;
    Ok(())
}

pub fn build_scape_source_snapshot(
    url: &str,
    title: &str,
    author: &str,
    quote: &str,
    content_for_hash: &str,
    locator_kind: &str,
    locator_value: &str,
) -> Result<NotesFpSourceSnapshot, String> {
    let host = extract_host(url);
    let domain = if host.is_empty() { "local" } else { host.as_str() };
    let book_id = truncate_chars(&format!("book:{domain}"), 128);
    let clean_title = truncate_chars(
        if title.trim().is_empty() { url } else { title.trim() },
        256,
    );
    let clean_author = truncate_chars(
        if author.trim().is_empty() { domain } else { author.trim() },
        256,
    );
    let clean_quote = truncate_chars(
        if quote.trim().is_empty() {
            &clean_title
        } else {
            quote.trim()
        },
        256,
    );
    let hash_input = if content_for_hash.is_empty() {
        clean_quote.as_str()
    } else {
        content_for_hash
    };
    let snap = NotesFpSourceSnapshot {
        book_id,
        source_hash: sha256_hex(hash_input.as_bytes()),
        title: clean_title,
        author: clean_author,
        quote: clean_quote,
        chapter: None,
        locator: NotesSourceLocator {
            kind: truncate_chars(locator_kind, 64),
            value: truncate_chars(locator_value, 1024),
            v: Some(1),
        },
    };
    validate_frozen_source(&snap)?;
    Ok(snap)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesHealthReport {
    pub status: String,
    pub interface: String,
    pub compatible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSyncReceipt {
    pub ok: bool,
    pub operation_id: String,
    pub note_id: Option<i64>,
    pub revision: Option<i64>,
    pub replayed: bool,
    pub endpoint: String,
    pub raw_json: String,
    pub synced_at_ms: u64,
    #[serde(default)]
    pub note_id_str: Option<String>,
    #[serde(default)]
    pub synced_assets: usize,
    #[serde(default)]
    pub synced_tags: Vec<String>,
    #[serde(default)]
    pub handoff_path: Option<String>,
}

// ============================================================================
// 2. Dual-Layer Ad/Banner Stripping & Rich AutoDown Extraction (PLAN-072)
// ============================================================================

/// Returns a JS expression that inspects an offscreen clone of the live DOM,
/// strips hidden elements, fixed/sticky banners, cookie walls, popups, and ads,
/// unwraps lazy-loaded images and whitelisted video embeds, and extracts
/// metadata + HTML for the requested `ClipMode`.
pub fn build_clip_extract_script(mode: ClipMode) -> String {
    let mode_s = mode.as_str();
    format!(
        r##"(() => {{
  const MODE = "{mode_s}";
  const getMeta = (sel) => {{
    const el = document.querySelector(sel);
    return el ? String(el.getAttribute("content") || el.getAttribute("datetime") || "").trim() : "";
  }};
  const absUrl = (u) => {{
    try {{
      const s = String(u || "").trim();
      if (!s || /^javascript:|^vbscript:|^blob:|^about:/i.test(s)) return "";
      return new URL(s, location.href).href;
    }} catch (_) {{ return ""; }}
  }};
  const videoHosts = ["youtube.com","youtube-nocookie.com","youtu.be","bilibili.com","vimeo.com","v.qq.com","youku.com","dailymotion.com"];
  const isVideoEmbed = (u) => {{
    try {{
      const h = new URL(u, location.href).hostname.toLowerCase();
      return videoHosts.some(vh => h === vh || h.endsWith("." + vh));
    }} catch (_) {{ return false; }}
  }};
  const pickSrcset = (srcset) => {{
    if (!srcset) return "";
    let best = "", bestW = -1;
    for (const part of String(srcset).split(",")) {{
      const toks = part.trim().split(/\s+/);
      if (!toks[0]) continue;
      const w = toks[1] && toks[1].endsWith("w") ? parseInt(toks[1], 10) : 0;
      if (w >= bestW) {{ bestW = w; best = toks[0]; }}
    }}
    return best;
  }};

  const title = getMeta('meta[property="og:title"]') || getMeta('meta[name="twitter:title"]') || String(document.title || "").trim();
  const author = getMeta('meta[name="author"]') || getMeta('meta[property="article:author"]') || "";
  const siteName = getMeta('meta[property="og:site_name"]') || String(location.hostname || "");
  const publishedAt = getMeta('meta[property="article:published_time"]') || getMeta('meta[name="publish_date"]') || getMeta('time[datetime]') || "";

  let selectionHtml = "";
  try {{
    const sel = window.getSelection();
    if (sel && sel.rangeCount > 0 && !sel.isCollapsed) {{
      const box = document.createElement("div");
      for (let i = 0; i < sel.rangeCount; i++) box.appendChild(sel.getRangeAt(i).cloneContents());
      selectionHtml = box.innerHTML || "";
    }}
  }} catch (_) {{}}

  let stripped = 0;
  const hiddenSet = new Set();
  const liveAll = document.body ? document.body.querySelectorAll("*") : [];
  for (let i = 0; i < liveAll.length; i++) {{
    const el = liveAll[i];
    el.setAttribute("data-as-idx", String(i));
    try {{
      const cs = window.getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden" || parseFloat(cs.opacity) === 0) {{
        hiddenSet.add(String(i));
      }} else if ((cs.position === "fixed" || cs.position === "sticky") && el.tagName !== "MAIN" && el.tagName !== "ARTICLE") {{
        const cls = (String(el.className || "") + " " + String(el.id || "")).toLowerCase();
        if (/(banner|cookie|consent|popup|modal|overlay|ad|bar|notice|subscribe|newsletter|paywall|floating)/.test(cls)) {{
          hiddenSet.add(String(i));
        }}
      }}
    }} catch (_) {{}}
  }}

  const bodyClone = document.body ? document.body.cloneNode(true) : document.createElement("div");
  for (let i = 0; i < liveAll.length; i++) liveAll[i].removeAttribute("data-as-idx");

  const posRe = /(^|[\s_-])(article|post-content|entry-content|markdown|prose|story|article-body|main-content)([\s_-]|$)/i;
  const noiseTokRe = /(^|[\s_-])(ad|ads|advert|advertisement|adsense|adslot|ad-unit|ad-box|ad-banner|ad-container|banner|cookie|cookies|consent|gdpr|popup|modal|overlay|paywall|newsletter|subscribe|promo|promotion|sponsor|sponsored|sidebar|related|recommend|recommended|share|social|comment|comments|breadcrumb|topbar|navbar|floating|toast|interstitial|outbrain|taboola)([\s_-]|$)/i;

  bodyClone.querySelectorAll("script,style,noscript,template,link,meta,svg[aria-hidden='true']").forEach(n => {{ n.remove(); stripped++; }});
  bodyClone.querySelectorAll("nav,footer,aside,form,dialog,[role='banner'],[role='navigation'],[role='complementary'],[role='dialog'],[aria-modal='true']").forEach(n => {{
    if (!posRe.test(String(n.className || "") + " " + String(n.id || ""))) {{
      n.remove(); stripped++;
    }}
  }});

  bodyClone.querySelectorAll("[data-as-idx]").forEach(el => {{
    const idx = el.getAttribute("data-as-idx");
    el.removeAttribute("data-as-idx");
    if (hiddenSet.has(idx)) {{ el.remove(); stripped++; return; }}
    const ident = String(el.className || "") + " " + String(el.id || "") + " " + String(el.getAttribute("data-testid") || "");
    if (!posRe.test(ident) && noiseTokRe.test(ident)) {{ el.remove(); stripped++; }}
  }});

  bodyClone.querySelectorAll("iframe").forEach(f => {{
    const src = absUrl(f.getAttribute("src") || f.getAttribute("data-src") || "");
    if (src && isVideoEmbed(src)) {{
      const d = document.createElement("div");
      d.setAttribute("data-autoscape-video", "1");
      d.setAttribute("data-video-url", src);
      d.setAttribute("data-video-title", String(f.getAttribute("title") || title || "视频"));
      f.replaceWith(d);
    }} else {{
      f.remove(); stripped++;
    }}
  }});

  bodyClone.querySelectorAll("img").forEach(img => {{
    const w = parseInt(img.getAttribute("width") || "0", 10);
    const h = parseInt(img.getAttribute("height") || "0", 10);
    if ((w > 0 && w < 32) || (h > 0 && h < 32)) {{ img.remove(); stripped++; return; }}
    const cand = img.getAttribute("data-src") || img.getAttribute("data-original") || img.getAttribute("data-lazy-src") || pickSrcset(img.getAttribute("srcset") || img.getAttribute("data-srcset")) || img.getAttribute("src") || "";
    const resolved = absUrl(cand);
    if (resolved) img.setAttribute("src", resolved);
    else {{ img.remove(); stripped++; }}
  }});

  bodyClone.querySelectorAll("video").forEach(v => {{
    const p = absUrl(v.getAttribute("poster") || "");
    if (p) v.setAttribute("poster", p);
    const s = absUrl(v.getAttribute("src") || "");
    if (s) v.setAttribute("src", s);
    v.querySelectorAll("source").forEach(srcEl => {{
      const su = absUrl(srcEl.getAttribute("src") || "");
      if (su) srcEl.setAttribute("src", su);
    }});
  }});

  let chosen = bodyClone;
  if (MODE === "article") {{
    let best = bodyClone, bestScore = -1;
    const cands = bodyClone.querySelectorAll("article, main, [role='main'], section, div");
    for (const c of cands) {{
      const txtLen = (c.textContent || "").trim().length;
      if (txtLen < 80) continue;
      const pCount = c.querySelectorAll("p").length;
      const hCount = c.querySelectorAll("h1,h2,h3").length;
      const aLen = Array.from(c.querySelectorAll("a")).reduce((acc, a) => acc + (a.textContent || "").length, 0);
      const linkDensity = txtLen > 0 ? aLen / txtLen : 0;
      const ident = String(c.className || "") + " " + String(c.id || "");
      let score = txtLen * (1 - Math.min(linkDensity, 0.85)) + pCount * 40 + hCount * 25;
      if (c.tagName === "ARTICLE" || c.tagName === "MAIN") score += 250;
      if (posRe.test(ident)) score += 180;
      if (score > bestScore) {{ bestScore = score; best = c; }}
    }}
    chosen = best;
  }}

  const outHtml = (MODE === "selection" && selectionHtml.trim()) ? selectionHtml : (chosen.outerHTML || chosen.innerHTML || "");
  return {{
    title,
    url: String(location.href || ""),
    author,
    site_name: siteName,
    published_at: publishedAt,
    html: outHtml,
    selection_html: selectionHtml,
    stripped_noise_count: stripped
  }};
}})()"##
    )
}

fn is_allowed_clip_url(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return false;
    }
    if s.starts_with("javascript:")
        || s.starts_with("vbscript:")
        || s.starts_with("blob:")
        || s.starts_with("about:")
        || s.starts_with("data:text/")
    {
        return false;
    }
    true
}

pub fn resolve_clip_url(base_url: &str, raw: &str) -> Option<String> {
    let s = raw.trim();
    if !is_allowed_clip_url(s) {
        return None;
    }
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("data:image/") {
        return Some(s.to_string());
    }
    if s.starts_with("//") {
        let scheme = base_url
            .split_once("://")
            .map(|(sc, _)| sc)
            .unwrap_or("https");
        return Some(format!("{scheme}:{s}"));
    }
    if s.starts_with('#') {
        return None;
    }
    let (scheme, rest) = base_url.split_once("://")?;
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let path_only = path_and_query
        .split(['?', '#'])
        .next()
        .unwrap_or("/");
    if s.starts_with('/') {
        return Some(format!("{scheme}://{authority}{s}"));
    }
    let base_dir = match path_only.rfind('/') {
        Some(idx) => &path_only[..=idx],
        None => "/",
    };
    let mut parts: Vec<&str> = base_dir
        .split('/')
        .filter(|seg| !seg.is_empty())
        .collect();
    let (rel_path, query) = match s.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (s, None),
    };
    let rel_clean = rel_path.split('#').next().unwrap_or(rel_path);
    for seg in rel_clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    match query {
        Some(q) => Some(format!("{scheme}://{authority}/{joined}?{q}")),
        None => Some(format!("{scheme}://{authority}/{joined}")),
    }
}

fn is_whitelisted_video_embed(url: &str) -> bool {
    let host = extract_host(url).to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    VIDEO_EMBED_HOSTS
        .iter()
        .any(|vh| host == *vh || host.ends_with(&format!(".{vh}")))
}

fn is_tracking_image_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("doubleclick.net")
        || lower.contains("googlesyndication.com")
        || lower.contains("pixel.")
        || lower.contains("1x1")
        || lower.contains("spacer.gif")
        || lower.contains("beacon.")
}

fn pick_best_srcset(srcset: &str) -> Option<String> {
    let mut best: Option<(i64, String)> = None;
    for item in srcset.split(',') {
        let mut parts = item.trim().split_whitespace();
        let Some(url) = parts.next() else { continue };
        let weight = parts
            .next()
            .and_then(|d| d.strip_suffix('w').or_else(|| d.strip_suffix('x')))
            .and_then(|n| n.parse::<f64>().ok())
            .map(|n| (n * 100.0) as i64)
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(bw, _)| weight >= *bw) {
            best = Some((weight, url.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

fn split_ident_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

fn has_positive_article_token(attrs: &BTreeMap<String, String>) -> bool {
    let combined = format!(
        "{} {} {}",
        attrs.get("class").map(String::as_str).unwrap_or(""),
        attrs.get("id").map(String::as_str).unwrap_or(""),
        attrs.get("data-testid").map(String::as_str).unwrap_or("")
    )
    .to_ascii_lowercase();
    let tokens = split_ident_tokens(&combined);
    if tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "article" | "markdown" | "prose" | "story" | "richtext" | "postbody"
        )
    }) {
        return true;
    }
    combined.contains("post-content")
        || combined.contains("entry-content")
        || combined.contains("article-body")
        || combined.contains("article-content")
        || combined.contains("main-content")
}

fn is_hidden_style(style: &str) -> bool {
    let compact: String = style
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();
    compact.contains("display:none")
        || compact.contains("visibility:hidden")
        || compact.contains("opacity:0;")
        || compact.ends_with("opacity:0")
}

fn is_noise_container_attrs(attrs: &BTreeMap<String, String>) -> bool {
    if attrs.get("data-autoscape-video").is_some_and(|v| v == "1") {
        return false;
    }
    if attrs.contains_key("hidden")
        || attrs
            .get("aria-hidden")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || attrs
            .get("aria-modal")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        return true;
    }
    if let Some(style) = attrs.get("style") {
        if is_hidden_style(style) {
            return true;
        }
    }
    if let Some(role) = attrs.get("role") {
        let r = role.trim().to_ascii_lowercase();
        if matches!(
            r.as_str(),
            "banner" | "navigation" | "complementary" | "dialog" | "contentinfo"
        ) {
            return true;
        }
    }
    if has_positive_article_token(attrs) {
        return false;
    }
    let combined = format!(
        "{} {} {}",
        attrs.get("class").map(String::as_str).unwrap_or(""),
        attrs.get("id").map(String::as_str).unwrap_or(""),
        attrs.get("data-testid").map(String::as_str).unwrap_or("")
    )
    .to_ascii_lowercase();
    for tok in split_ident_tokens(&combined) {
        if matches!(
            tok.as_str(),
            "ad" | "ads"
                | "advert"
                | "advertisement"
                | "adsense"
                | "adslot"
                | "adunit"
                | "banner"
                | "cookie"
                | "cookies"
                | "consent"
                | "gdpr"
                | "popup"
                | "modal"
                | "overlay"
                | "paywall"
                | "newsletter"
                | "subscribe"
                | "promo"
                | "promotion"
                | "sponsor"
                | "sponsored"
                | "sidebar"
                | "related"
                | "recommend"
                | "recommended"
                | "share"
                | "social"
                | "comment"
                | "comments"
                | "breadcrumb"
                | "topbar"
                | "navbar"
                | "floating"
                | "toast"
                | "interstitial"
                | "outbrain"
                | "taboola"
                | "doubleclick"
                | "googlesyndication"
        ) {
            return true;
        }
    }
    combined.contains("ad-unit")
        || combined.contains("ad-box")
        || combined.contains("ad-banner")
        || combined.contains("ad-container")
        || combined.contains("cookie-bar")
        || combined.contains("cookie-banner")
        || combined.contains("sticky-bar")
        || combined.contains("sign-up-modal")
}

// ── Lightweight DOM tree for clean nested stripping & AutoDown formatting ──

#[derive(Clone, Debug)]
enum HtmlNode {
    Element {
        tag: String,
        attrs: BTreeMap<String, String>,
        children: Vec<HtmlNode>,
    },
    Text(String),
}

fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn parse_html_attrs(raw: &str) -> BTreeMap<String, String> {
    let mut attrs = BTreeMap::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let v = &raw[vstart..i];
                if i < bytes.len() {
                    i += 1;
                }
                html_unescape(v)
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                html_unescape(&raw[vstart..i])
            }
        } else {
            String::new()
        };
        if !name.is_empty() {
            attrs.insert(name, value);
        }
    }
    attrs
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_html_tree(html: &str) -> Vec<HtmlNode> {
    let mut stack: Vec<(String, BTreeMap<String, String>, Vec<HtmlNode>)> = vec![(
        "__root".to_string(),
        BTreeMap::new(),
        Vec::new(),
    )];
    let mut pos = 0;
    let len = html.len();
    while pos < len {
        let Some(rel_lt) = html[pos..].find('<') else {
            let txt = html_unescape(&html[pos..]);
            if !txt.is_empty() {
                if let Some(top) = stack.last_mut() {
                    top.2.push(HtmlNode::Text(txt));
                }
            }
            break;
        };
        let lt = pos + rel_lt;
        if lt > pos {
            let txt = html_unescape(&html[pos..lt]);
            if !txt.is_empty() {
                if let Some(top) = stack.last_mut() {
                    top.2.push(HtmlNode::Text(txt));
                }
            }
        }
        if html[lt..].starts_with("<!--") {
            pos = html[lt + 4..]
                .find("-->")
                .map(|off| lt + 4 + off + 3)
                .unwrap_or(len);
            continue;
        }
        if html[lt..].starts_with("<!") || html[lt..].starts_with("<?") {
            pos = find_tag_end(html, lt + 2).map(|e| e + 1).unwrap_or(len);
            continue;
        }
        let Some(gt) = find_tag_end(html, lt + 1) else {
            break;
        };
        let inner = html[lt + 1..gt].trim();
        pos = gt + 1;
        if inner.is_empty() {
            continue;
        }
        if let Some(rest) = inner.strip_prefix('/') {
            let close_tag = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(idx) = stack
                .iter()
                .rposition(|(t, _, _)| t == &close_tag && t != "__root")
            {
                while stack.len() > idx {
                    let (t, a, c) = stack.pop().unwrap();
                    let node = HtmlNode::Element {
                        tag: t,
                        attrs: a,
                        children: c,
                    };
                    if let Some(parent) = stack.last_mut() {
                        parent.2.push(node);
                    }
                }
            }
            continue;
        }
        let self_closing = inner.ends_with('/');
        let inner_clean = inner.strip_suffix('/').unwrap_or(inner).trim();
        let (tag_raw, attr_raw) = match inner_clean.find(|c: char| c.is_ascii_whitespace()) {
            Some(idx) => (&inner_clean[..idx], &inner_clean[idx..]),
            None => (inner_clean, ""),
        };
        let tag = tag_raw.to_ascii_lowercase();
        if tag.is_empty() {
            continue;
        }
        let attrs = parse_html_attrs(attr_raw);

        // Raw-text elements: skip directly to closing tag so JS/CSS never break tree.
        if matches!(tag.as_str(), "script" | "style" | "noscript" | "template") {
            let needle = format!("</{tag}");
            let lower_tail = html[pos..].to_ascii_lowercase();
            if let Some(end_off) = lower_tail.find(&needle) {
                if let Some(close_gt) = find_tag_end(html, pos + end_off + needle.len()) {
                    pos = close_gt + 1;
                } else {
                    pos = len;
                }
            } else {
                pos = len;
            }
            if let Some(parent) = stack.last_mut() {
                parent.2.push(HtmlNode::Element {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
            }
            continue;
        }

        if self_closing || is_void_tag(&tag) {
            if let Some(parent) = stack.last_mut() {
                parent.2.push(HtmlNode::Element {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
            }
        } else {
            stack.push((tag, attrs, Vec::new()));
        }
    }
    while stack.len() > 1 {
        let (t, a, c) = stack.pop().unwrap();
        let node = HtmlNode::Element {
            tag: t,
            attrs: a,
            children: c,
        };
        if let Some(parent) = stack.last_mut() {
            parent.2.push(node);
        }
    }
    stack.pop().map(|(_, _, c)| c).unwrap_or_default()
}

fn find_meta(nodes: &[HtmlNode], attr_name: &str, attr_val: &str, out: &mut Option<String>) {
    if out.is_some() {
        return;
    }
    for n in nodes {
        if let HtmlNode::Element { tag, attrs, children } = n {
            if tag == "meta"
                && attrs
                    .get(attr_name)
                    .is_some_and(|v| v.eq_ignore_ascii_case(attr_val))
            {
                if let Some(c) = attrs.get("content").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    *out = Some(c.to_string());
                    return;
                }
            }
            find_meta(children, attr_name, attr_val, out);
            if out.is_some() {
                return;
            }
        }
    }
}

fn find_tag_text(nodes: &[HtmlNode], target: &str) -> Option<String> {
    for n in nodes {
        if let HtmlNode::Element { tag, children, .. } = n {
            if tag == target {
                let t = collapse_ws(&node_plain_text(children));
                if !t.is_empty() {
                    return Some(t);
                }
            }
            if let Some(found) = find_tag_text(children, target) {
                return Some(found);
            }
        }
    }
    None
}

fn find_time_datetime(nodes: &[HtmlNode]) -> Option<String> {
    for n in nodes {
        if let HtmlNode::Element { tag, attrs, children } = n {
            if tag == "time" {
                if let Some(dt) = attrs.get("datetime").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    return Some(dt.to_string());
                }
            }
            if let Some(found) = find_time_datetime(children) {
                return Some(found);
            }
        }
    }
    None
}

fn find_body_nodes(nodes: &[HtmlNode]) -> &[HtmlNode] {
    for n in nodes {
        if let HtmlNode::Element { tag, children, .. } = n {
            if tag == "body" {
                return children.as_slice();
            }
            if tag == "html" {
                let inner = find_body_nodes(children);
                if !inner.is_empty() {
                    return inner;
                }
            }
        }
    }
    nodes
}

fn node_plain_text(nodes: &[HtmlNode]) -> String {
    let mut out = String::new();
    for n in nodes {
        match n {
            HtmlNode::Text(t) => out.push_str(t),
            HtmlNode::Element { tag, children, .. } => {
                if matches!(tag.as_str(), "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    out.push(' ');
                }
                out.push_str(&node_plain_text(children));
            }
        }
    }
    out
}

fn strip_noise_nodes(nodes: Vec<HtmlNode>, stripped_count: &mut usize) -> Vec<HtmlNode> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            HtmlNode::Text(t) => out.push(HtmlNode::Text(t)),
            HtmlNode::Element { tag, attrs, children } => {
                // Hard-dropped tags.
                if matches!(
                    tag.as_str(),
                    "script" | "style" | "noscript" | "template" | "svg" | "head" | "meta" | "link" | "nav" | "aside" | "footer" | "form" | "dialog"
                ) {
                    *stripped_count += 1;
                    continue;
                }
                if tag == "iframe" {
                    let src = attrs
                        .get("src")
                        .or_else(|| attrs.get("data-src"))
                        .map(String::as_str)
                        .unwrap_or("");
                    if is_whitelisted_video_embed(src) {
                        out.push(HtmlNode::Element { tag, attrs, children });
                    } else {
                        *stripped_count += 1;
                    }
                    continue;
                }
                if is_noise_container_attrs(&attrs) {
                    *stripped_count += 1;
                    continue;
                }
                let clean_children = strip_noise_nodes(children, stripped_count);
                out.push(HtmlNode::Element {
                    tag,
                    attrs,
                    children: clean_children,
                });
            }
        }
    }
    out
}

fn count_tag(nodes: &[HtmlNode], target: &[&str]) -> usize {
    let mut c = 0;
    for n in nodes {
        if let HtmlNode::Element { tag, children, .. } = n {
            if target.contains(&tag.as_str()) {
                c += 1;
            }
            c += count_tag(children, target);
        }
    }
    c
}

fn link_text_len(nodes: &[HtmlNode]) -> usize {
    let mut c = 0;
    for n in nodes {
        if let HtmlNode::Element { tag, children, .. } = n {
            if tag == "a" {
                c += collapse_ws(&node_plain_text(children)).chars().count();
            } else {
                c += link_text_len(children);
            }
        }
    }
    c
}

fn pick_best_article_subtree<'a>(nodes: &'a [HtmlNode]) -> &'a [HtmlNode] {
    let mut best: Option<(i64, &'a [HtmlNode])> = None;
    fn visit<'a>(
        nodes: &'a [HtmlNode],
        best: &mut Option<(i64, &'a [HtmlNode])>,
    ) {
        for n in nodes {
            if let HtmlNode::Element { tag, attrs, children } = n {
                if matches!(tag.as_str(), "article" | "main" | "section" | "div") {
                    let is_role_main = attrs
                        .get("role")
                        .is_some_and(|r| r.eq_ignore_ascii_case("main"));
                    let text_len = collapse_ws(&node_plain_text(children)).chars().count() as i64;
                    if text_len >= 60 {
                        let p_count = count_tag(children, &["p"]) as i64;
                        let h_count = count_tag(children, &["h1", "h2", "h3"]) as i64;
                        let media_count = count_tag(children, &["img", "video", "pre", "table"]) as i64;
                        let a_len = link_text_len(children) as f64;
                        let density = if text_len > 0 {
                            (a_len / text_len as f64).min(0.85)
                        } else {
                            0.0
                        };
                        let mut score = (text_len as f64 * (1.0 - density)) as i64
                            + p_count * 40
                            + h_count * 25
                            + media_count * 20;
                        if matches!(tag.as_str(), "article" | "main") || is_role_main {
                            score += 250;
                        }
                        if has_positive_article_token(attrs) {
                            score += 180;
                        }
                        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                            *best = Some((score, children.as_slice()));
                        }
                    }
                }
                visit(children, best);
            }
        }
    }
    visit(nodes, &mut best);
    best.map(|(_, s)| s).unwrap_or(nodes)
}

fn detect_code_lang(el_attrs: &BTreeMap<String, String>) -> String {
    let cls = el_attrs.get("class").map(String::as_str).unwrap_or("");
    for tok in cls.split_whitespace() {
        if let Some(l) = tok
            .strip_prefix("language-")
            .or_else(|| tok.strip_prefix("lang-"))
        {
            let clean: String = l
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '_' | '-'))
                .collect();
            if !clean.is_empty() {
                return clean;
            }
        }
    }
    String::new()
}

struct AutoDownRenderer {
    base_url: String,
    out: String,
    plain: String,
    media: Vec<(ClipMediaKind, String, String)>,
    seen_media: BTreeSet<String>,
    first_h1_skipped: bool,
    page_title_lower: String,
}

impl AutoDownRenderer {
    fn new(base_url: &str, page_title: &str) -> Self {
        Self {
            base_url: base_url.to_string(),
            out: String::new(),
            plain: String::new(),
            media: Vec::new(),
            seen_media: BTreeSet::new(),
            first_h1_skipped: false,
            page_title_lower: page_title.trim().to_ascii_lowercase(),
        }
    }

    fn record_media(&mut self, kind: ClipMediaKind, url: String, caption: String) {
        if self.seen_media.insert(url.clone()) {
            self.media.push((kind, url, caption));
        }
    }

    fn ensure_blank_line(&mut self) {
        if self.out.is_empty() {
            return;
        }
        if !self.out.ends_with("\n\n") {
            if self.out.ends_with('\n') {
                self.out.push('\n');
            } else {
                self.out.push_str("\n\n");
            }
        }
    }

    fn render_blocks(&mut self, nodes: &[HtmlNode]) {
        let mut inline_buf = String::new();
        let flush_inline = |r: &mut AutoDownRenderer, buf: &mut String| {
            let trimmed = collapse_ws(buf);
            if !trimmed.is_empty() {
                r.ensure_blank_line();
                r.out.push_str(&trimmed);
                r.out.push('\n');
                r.plain.push_str(&trimmed);
                r.plain.push('\n');
            }
            buf.clear();
        };

        for node in nodes {
            match node {
                HtmlNode::Text(t) => inline_buf.push_str(t),
                HtmlNode::Element { tag, attrs, children } => {
                    if attrs.get("data-autoscape-video").is_some_and(|v| v == "1") {
                        flush_inline(self, &mut inline_buf);
                        let raw_v = attrs.get("data-video-url").map(String::as_str).unwrap_or("");
                        let v_title = attrs
                            .get("data-video-title")
                            .map(String::as_str)
                            .unwrap_or("视频");
                        let v_poster = attrs
                            .get("data-video-poster")
                            .map(String::as_str)
                            .unwrap_or("");
                        self.emit_video(raw_v, v_title, v_poster);
                        continue;
                    }
                    match tag.as_str() {
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            flush_inline(self, &mut inline_buf);
                            let txt = collapse_ws(&node_plain_text(children));
                            if txt.is_empty() {
                                continue;
                            }
                            if tag == "h1"
                                && !self.first_h1_skipped
                                && txt.to_ascii_lowercase() == self.page_title_lower
                            {
                                self.first_h1_skipped = true;
                                continue;
                            }
                            let level = tag[1..].parse::<usize>().unwrap_or(2).clamp(2, 6);
                            let hashes = "#".repeat(level);
                            self.ensure_blank_line();
                            self.out.push_str(&format!("{hashes} {txt}\n"));
                            self.plain.push_str(&format!("{txt}\n"));
                        }
                        "p" => {
                            flush_inline(self, &mut inline_buf);
                            let rendered = self.render_inline_nodes(children);
                            let trimmed = rendered.trim();
                            if !trimmed.is_empty() {
                                self.ensure_blank_line();
                                self.out.push_str(trimmed);
                                self.out.push('\n');
                                let p = collapse_ws(&node_plain_text(children));
                                if !p.is_empty() {
                                    self.plain.push_str(&p);
                                    self.plain.push('\n');
                                }
                            }
                        }
                        "pre" => {
                            flush_inline(self, &mut inline_buf);
                            let mut lang = detect_code_lang(attrs);
                            let code_text = if let Some(HtmlNode::Element {
                                tag: ct,
                                attrs: ca,
                                children: cc,
                            }) = children.iter().find(|c| {
                                matches!(c, HtmlNode::Element { tag, .. } if tag == "code")
                            }) {
                                let _ = ct;
                                if lang.is_empty() {
                                    lang = detect_code_lang(ca);
                                }
                                node_plain_text(cc)
                            } else {
                                node_plain_text(children)
                            };
                            let trimmed = code_text.trim_matches('\n');
                            if !trimmed.is_empty() {
                                self.ensure_blank_line();
                                self.out.push_str(&format!("```{lang}\n{trimmed}\n```\n"));
                                self.plain.push_str(trimmed);
                                self.plain.push('\n');
                            }
                        }
                        "blockquote" => {
                            flush_inline(self, &mut inline_buf);
                            let txt = self.render_inline_nodes(children);
                            let cleaned = txt.trim();
                            if !cleaned.is_empty() {
                                self.ensure_blank_line();
                                for line in cleaned.lines() {
                                    let l = line.trim();
                                    if !l.is_empty() {
                                        self.out.push_str(&format!("> {l}\n"));
                                        self.plain.push_str(l);
                                        self.plain.push('\n');
                                    }
                                }
                            }
                        }
                        "ul" | "ol" => {
                            flush_inline(self, &mut inline_buf);
                            self.ensure_blank_line();
                            let ordered = tag == "ol";
                            let mut idx = 1usize;
                            for child in children {
                                if let HtmlNode::Element {
                                    tag: lt,
                                    children: lc,
                                    ..
                                } = child
                                {
                                    if lt == "li" {
                                        let item = self.render_inline_nodes(lc);
                                        let item_trimmed = collapse_ws(&item);
                                        if !item_trimmed.is_empty() {
                                            if ordered {
                                                self.out.push_str(&format!("{idx}. {item_trimmed}\n"));
                                                idx += 1;
                                            } else {
                                                self.out.push_str(&format!("- {item_trimmed}\n"));
                                            }
                                            self.plain.push_str(&item_trimmed);
                                            self.plain.push('\n');
                                        }
                                    }
                                }
                            }
                        }
                        "table" => {
                            flush_inline(self, &mut inline_buf);
                            self.render_table(children);
                        }
                        "hr" => {
                            flush_inline(self, &mut inline_buf);
                            self.ensure_blank_line();
                            self.out.push_str("---\n");
                        }
                        "figure" => {
                            flush_inline(self, &mut inline_buf);
                            let caption = find_tag_text(children, "figcaption").unwrap_or_default();
                            let mut emitted_img = false;
                            for child in children {
                                if let HtmlNode::Element {
                                    tag: ct,
                                    attrs: ca,
                                    children: cc,
                                } = child
                                {
                                    if ct == "img" {
                                        self.emit_image(ca, &caption);
                                        emitted_img = true;
                                    } else if ct == "video" {
                                        self.emit_video_node(ca, cc, &caption);
                                        emitted_img = true;
                                    } else if ct != "figcaption" {
                                        self.render_blocks(std::slice::from_ref(child));
                                    }
                                }
                            }
                            if emitted_img && !caption.is_empty() {
                                self.out.push_str(&format!("*{caption}*\n"));
                                self.plain.push_str(&caption);
                                self.plain.push('\n');
                            }
                        }
                        "img" => {
                            flush_inline(self, &mut inline_buf);
                            self.emit_image(attrs, "");
                        }
                        "video" => {
                            flush_inline(self, &mut inline_buf);
                            self.emit_video_node(attrs, children, "");
                        }
                        "iframe" => {
                            flush_inline(self, &mut inline_buf);
                            let src = attrs
                                .get("src")
                                .or_else(|| attrs.get("data-src"))
                                .map(String::as_str)
                                .unwrap_or("");
                            let title = attrs.get("title").map(String::as_str).unwrap_or("视频");
                            self.emit_video(src, title, "");
                        }
                        "div" | "section" | "article" | "main" | "header" => {
                            flush_inline(self, &mut inline_buf);
                            self.render_blocks(children);
                        }
                        _ => {
                            inline_buf.push_str(&self.render_inline_nodes(std::slice::from_ref(node)));
                        }
                    }
                }
            }
        }
        flush_inline(self, &mut inline_buf);
    }

    fn render_inline_nodes(&mut self, nodes: &[HtmlNode]) -> String {
        let mut s = String::new();
        for node in nodes {
            match node {
                HtmlNode::Text(t) => s.push_str(t),
                HtmlNode::Element { tag, attrs, children } => match tag.as_str() {
                    "br" => s.push('\n'),
                    "strong" | "b" => {
                        let inner = self.render_inline_nodes(children);
                        let t = inner.trim();
                        if !t.is_empty() {
                            s.push_str(&format!("**{t}**"));
                        }
                    }
                    "em" | "i" => {
                        let inner = self.render_inline_nodes(children);
                        let t = inner.trim();
                        if !t.is_empty() {
                            s.push_str(&format!("*{t}*"));
                        }
                    }
                    "code" => {
                        let inner = node_plain_text(children);
                        let t = inner.trim();
                        if !t.is_empty() {
                            s.push_str(&format!("`{t}`"));
                        }
                    }
                    "a" => {
                        let label = collapse_ws(&self.render_inline_nodes(children));
                        let href_opt = attrs
                            .get("href")
                            .and_then(|h| resolve_clip_url(&self.base_url, h));
                        match href_opt {
                            Some(url) if !label.is_empty() => {
                                s.push_str(&format!("[{label}]({url})"));
                            }
                            Some(url) => s.push_str(&url),
                            None => s.push_str(&label),
                        }
                    }
                    "img" => {
                        if let Some((alt, abs_url)) = self.extract_image_info(attrs, "") {
                            self.record_media(ClipMediaKind::Image, abs_url.clone(), alt.clone());
                            s.push_str(&format!("![{alt}]({abs_url})"));
                        }
                    }
                    _ => s.push_str(&self.render_inline_nodes(children)),
                },
            }
        }
        s
    }

    fn extract_image_info(&self, attrs: &BTreeMap<String, String>, fallback_alt: &str) -> Option<(String, String)> {
        let w = attrs.get("width").and_then(|v| v.parse::<u32>().ok());
        let h = attrs.get("height").and_then(|v| v.parse::<u32>().ok());
        if w.is_some_and(|v| v > 0 && v < 32) || h.is_some_and(|v| v > 0 && v < 32) {
            return None;
        }
        let cand = attrs
            .get("data-src")
            .or_else(|| attrs.get("data-original"))
            .or_else(|| attrs.get("data-lazy-src"))
            .or_else(|| attrs.get("data-url"))
            .map(|s| s.to_string())
            .or_else(|| attrs.get("srcset").and_then(|ss| pick_best_srcset(ss)))
            .or_else(|| attrs.get("src").cloned())?;
        let abs = resolve_clip_url(&self.base_url, &cand)?;
        if is_tracking_image_url(&abs) {
            return None;
        }
        let alt_raw = attrs
            .get("alt")
            .filter(|s| !s.trim().is_empty())
            .map(String::as_str)
            .unwrap_or(if fallback_alt.trim().is_empty() {
                "image"
            } else {
                fallback_alt
            });
        Some((escape_md_alt(alt_raw), abs))
    }

    fn emit_image(&mut self, attrs: &BTreeMap<String, String>, fallback_alt: &str) {
        if let Some((alt, abs)) = self.extract_image_info(attrs, fallback_alt) {
            self.record_media(ClipMediaKind::Image, abs.clone(), alt.clone());
            self.ensure_blank_line();
            self.out.push_str(&format!("![{alt}]({abs})\n"));
        }
    }

    fn emit_video_node(&mut self, attrs: &BTreeMap<String, String>, children: &[HtmlNode], fallback_title: &str) {
        let poster = attrs
            .get("poster")
            .map(String::as_str)
            .unwrap_or("");
        let mut src = attrs.get("src").map(String::as_str).unwrap_or("").to_string();
        if src.is_empty() {
            for c in children {
                if let HtmlNode::Element { tag, attrs: sa, .. } = c {
                    if tag == "source" {
                        if let Some(u) = sa.get("src").filter(|s| !s.trim().is_empty()) {
                            src = u.clone();
                            break;
                        }
                    }
                }
            }
        }
        let title = attrs
            .get("title")
            .filter(|s| !s.trim().is_empty())
            .map(String::as_str)
            .unwrap_or(if fallback_title.trim().is_empty() {
                "视频"
            } else {
                fallback_title
            });
        self.emit_video(&src, title, poster);
    }

    fn emit_video(&mut self, raw_url: &str, title: &str, raw_poster: &str) {
        let abs_video = resolve_clip_url(&self.base_url, raw_url);
        let abs_poster = resolve_clip_url(&self.base_url, raw_poster);
        if abs_video.is_none() && abs_poster.is_none() {
            return;
        }
        self.ensure_blank_line();
        if let Some(poster) = &abs_poster {
            let alt = escape_md_alt(title);
            self.record_media(ClipMediaKind::Image, poster.clone(), format!("{alt} 封面"));
            self.out.push_str(&format!("![{alt}]({poster})\n\n"));
        }
        if let Some(vurl) = abs_video {
            let safe_title = escape_autodown_attr(title);
            self.record_media(ClipMediaKind::Video, vurl.clone(), safe_title.clone());
            self.out.push_str(&format!(
                "$callout(type: \"note\", title: \"视频: {safe_title}\") {{\n  {vurl}\n}}\n"
            ));
            self.plain.push_str(&format!("[视频] {safe_title}: {vurl}\n"));
        }
    }

    fn render_table(&mut self, nodes: &[HtmlNode]) {
        let mut rows: Vec<Vec<String>> = Vec::new();
        fn collect_rows(
            nodes: &[HtmlNode],
            r: &mut AutoDownRenderer,
            rows: &mut Vec<Vec<String>>,
        ) {
            for n in nodes {
                if let HtmlNode::Element { tag, children, .. } = n {
                    if tag == "tr" {
                        let mut cells = Vec::new();
                        for c in children {
                            if let HtmlNode::Element {
                                tag: ct,
                                children: cc,
                                ..
                            } = c
                            {
                                if ct == "th" || ct == "td" {
                                    let txt = collapse_ws(&r.render_inline_nodes(cc))
                                        .replace('|', "\\|");
                                    cells.push(txt);
                                }
                            }
                        }
                        if !cells.is_empty() {
                            rows.push(cells);
                        }
                    } else if matches!(tag.as_str(), "thead" | "tbody" | "tfoot") {
                        collect_rows(children, r, rows);
                    }
                }
            }
        }
        collect_rows(nodes, self, &mut rows);
        if rows.is_empty() {
            return;
        }
        let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
        self.ensure_blank_line();
        for (idx, row) in rows.iter().enumerate() {
            let padded: Vec<&str> = (0..cols)
                .map(|c| row.get(c).map(String::as_str).unwrap_or(""))
                .collect();
            self.out.push_str(&format!("| {} |\n", padded.join(" | ")));
            if idx == 0 {
                let sep = vec!["---"; cols].join(" | ");
                self.out.push_str(&format!("| {sep} |\n"));
            }
            self.plain.push_str(&padded.join(" "));
            self.plain.push('\n');
        }
    }
}

/// Pure-Rust dual-layer HTML sanitizer + rich AutoDown extractor.
#[allow(clippy::too_many_arguments)]
pub fn extract_clip_autodown(
    source_url: &str,
    raw_html: &str,
    mode: ClipMode,
    author_hint: &str,
    site_hint: &str,
    published_hint: &str,
    personal_note: &str,
    tags: &[String],
    extra_stripped_count: usize,
) -> ExtractedWebClip {
    let parsed = parse_html_tree(raw_html);

    let mut og_title = None;
    find_meta(&parsed, "property", "og:title", &mut og_title);
    let mut tw_title = None;
    find_meta(&parsed, "name", "twitter:title", &mut tw_title);
    let doc_title = find_tag_text(&parsed, "title");
    let h1_title = find_tag_text(&parsed, "h1");
    let title = og_title
        .or(tw_title)
        .or(doc_title)
        .or(h1_title)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let h = extract_host(source_url);
            if h.is_empty() {
                source_url.to_string()
            } else {
                h
            }
        });

    let mut meta_author = None;
    find_meta(&parsed, "name", "author", &mut meta_author);
    find_meta(&parsed, "property", "article:author", &mut meta_author);
    let author = if !author_hint.trim().is_empty() {
        author_hint.trim().to_string()
    } else if let Some(a) = meta_author {
        a
    } else {
        let h = extract_host(source_url);
        if h.is_empty() { "local".into() } else { h }
    };

    let mut meta_site = None;
    find_meta(&parsed, "property", "og:site_name", &mut meta_site);
    let site_name = if !site_hint.trim().is_empty() {
        site_hint.trim().to_string()
    } else if let Some(s) = meta_site {
        s
    } else {
        let h = extract_host(source_url);
        if h.is_empty() { "local".into() } else { h }
    };

    let mut meta_pub = None;
    find_meta(&parsed, "property", "article:published_time", &mut meta_pub);
    find_meta(&parsed, "name", "publish_date", &mut meta_pub);
    let published_at = if !published_hint.trim().is_empty() {
        published_hint.trim().to_string()
    } else {
        meta_pub
            .or_else(|| find_time_datetime(&parsed))
            .unwrap_or_default()
    };

    let mut stripped_count = extra_stripped_count;
    let body_raw = find_body_nodes(&parsed).to_vec();
    let stripped_tree = strip_noise_nodes(body_raw, &mut stripped_count);

    let mut renderer = AutoDownRenderer::new(source_url, &title);
    match mode {
        ClipMode::Article => {
            let best = pick_best_article_subtree(&stripped_tree);
            renderer.render_blocks(best);
        }
        ClipMode::FullPage | ClipMode::Selection => {
            renderer.render_blocks(&stripped_tree);
        }
        ClipMode::Bookmark => {
            let plain = collapse_ws(&node_plain_text(&stripped_tree));
            if !plain.is_empty() {
                let summary = truncate_chars(&plain, 280);
                renderer.out.push_str(&format!("{summary}\n"));
                renderer.plain.push_str(&summary);
                renderer.plain.push('\n');
            }
        }
    }

    let plain_clean = collapse_ws(&renderer.plain);
    let excerpt = if plain_clean.is_empty() {
        truncate_chars(&title, 220)
    } else {
        truncate_chars(&plain_clean, 220)
    };

    // Build final AutoDown document with header callout & optional user note.
    let mut doc = String::new();
    doc.push_str(&format!("# {title}\n\n"));
    doc.push_str("$callout(type: \"info\", title: \"网页剪藏来源\") {\n");
    doc.push_str(&format!("  - 来源：{source_url}\n"));
    doc.push_str(&format!("  - 站点：{site_name}\n"));
    doc.push_str(&format!("  - 作者：{author}\n"));
    if !published_at.is_empty() {
        doc.push_str(&format!("  - 发布时间：{published_at}\n"));
    }
    doc.push_str(&format!("  - 模式：{}\n", mode.label_zh()));
    if stripped_count > 0 {
        doc.push_str(&format!("  - 已净化噪声块：{stripped_count}\n"));
    }
    let clean_tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if !clean_tags.is_empty() {
        doc.push_str(&format!("  - 标签：{}\n", clean_tags.join(", ")));
    }
    doc.push_str("}\n");

    if !personal_note.trim().is_empty() {
        doc.push_str("\n$callout(type: \"tip\", title: \"剪藏笔记\") {\n");
        for line in personal_note.trim().lines() {
            doc.push_str(&format!("  {}\n", line.trim()));
        }
        doc.push_str("}\n");
    }

    let body_content = renderer.out.trim();
    if !body_content.is_empty() {
        doc.push('\n');
        doc.push_str(body_content);
        doc.push('\n');
    }

    let plain_text = if plain_clean.is_empty() {
        excerpt.clone()
    } else {
        plain_clean
    };
    ExtractedWebClip {
        url: source_url.to_string(),
        title,
        author,
        site_name,
        published_at,
        excerpt,
        autodown_body: doc,
        plain_text,
        stripped_noise_count: stripped_count,
        media_urls: renderer.media,
        clip_mode: mode,
    }
}

// ============================================================================
// 2B. URL-Normalized Highlight Replay & In-Page Selection Popover Bridge (PLAN-074)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightReplayItem {
    pub clip_id: String,
    pub highlight_id: String,
    pub quote: String,
    pub note: String,
    pub color: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

/// Normalizes a URL for highlight matching: trims whitespace, drops `#fragment`,
/// lowercases scheme & host, and strips redundant trailing `/` on non-root paths.
pub fn normalize_clip_url_for_match(url: &str) -> String {
    let raw = url.trim();
    if raw.is_empty() {
        return String::new();
    }
    let no_frag = raw.split('#').next().unwrap_or(raw);
    let Some((scheme, rest)) = no_frag.split_once("://") else {
        return no_frag.to_string();
    };
    let scheme_lc = scheme.to_ascii_lowercase();
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let authority_lc = authority.to_ascii_lowercase();
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };
    let clean_path = if path.is_empty() {
        "/"
    } else if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    match query {
        Some(q) => format!("{scheme_lc}://{authority_lc}{clean_path}?{q}"),
        None => format!("{scheme_lc}://{authority_lc}{clean_path}"),
    }
}

/// Returns an idempotent, Shadow-DOM-isolated WebView2 script that:
/// - Shows a floating selection popover with 4 highlight colors, `剪藏选区`, `翻译`, and `问 AI`.
/// - Exposes `window.__autoscapeReplayHighlights(items)` using a TreeWalker with prefix/suffix matching.
/// - Sends nonce-authenticated actions via `window.__autoscapeSelection(JSON.stringify(payload))`.
pub fn build_selection_popover_bridge_script(nonce: &str) -> String {
    let nonce_json = serde_json::to_string(nonce).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"(() => {{
  if (window.__autoscapeSelBridgeInstalled) return;
  window.__autoscapeSelBridgeInstalled = true;
  const NONCE = {nonce_json};

  const emit = (payload) => {{
    try {{
      if (typeof window.__autoscapeSelection === "function") {{
        window.__autoscapeSelection(JSON.stringify(Object.assign({{ nonce: NONCE }}, payload)));
      }}
    }} catch (_) {{}}
  }};

  const injectStyle = () => {{
    if (document.getElementById("__autoscape-hl-style")) return;
    const st = document.createElement("style");
    st.id = "__autoscape-hl-style";
    st.textContent = `
      mark.autoscape-hl {{ border-radius: 3px; padding: 0 1px; cursor: pointer; color: inherit; }}
      mark.autoscape-hl[data-color="yellow"] {{ background: rgba(254, 240, 138, 0.85); }}
      mark.autoscape-hl[data-color="green"] {{ background: rgba(187, 247, 208, 0.85); }}
      mark.autoscape-hl[data-color="blue"] {{ background: rgba(191, 219, 254, 0.85); }}
      mark.autoscape-hl[data-color="pink"] {{ background: rgba(251, 207, 232, 0.85); }}
    `;
    (document.head || document.documentElement).appendChild(st);
  }};
  injectStyle();

  let host = document.getElementById("__autoscape-sel-popover");
  if (!host) {{
    host = document.createElement("div");
    host.id = "__autoscape-sel-popover";
    host.style.cssText = "position:fixed;z-index:2147483647;display:none;pointer-events:auto;";
    (document.documentElement || document.body).appendChild(host);
  }}
  const shadow = host.shadowRoot || host.attachShadow({{ mode: "open" }});
  shadow.innerHTML = `
    <style>
      .bar {{ display:flex; align-items:center; gap:5px; padding:5px 8px; background:#18181b; color:#fafafa;
        border:1px solid #3f3f46; border-radius:8px; box-shadow:0 8px 24px rgba(0,0,0,.28);
        font:12px/1.2 system-ui,-apple-system,sans-serif; user-select:none; }}
      .dot {{ width:16px; height:16px; border-radius:999px; border:1px solid rgba(255,255,255,.35);
        cursor:pointer; padding:0; }}
      .dot[data-color="yellow"] {{ background:#fde047; }}
      .dot[data-color="green"] {{ background:#86efac; }}
      .dot[data-color="blue"] {{ background:#93c5fd; }}
      .dot[data-color="pink"] {{ background:#f9a8d4; }}
      .btn {{ background:#27272a; color:#fafafa; border:1px solid #52525b; border-radius:5px;
        padding:3px 7px; font-size:11px; cursor:pointer; white-space:nowrap; }}
      .btn:hover {{ background:#3f3f46; }}
      .sep {{ width:1px; height:14px; background:#3f3f46; }}
    </style>
    <div class="bar" role="toolbar">
      <button class="dot" data-color="yellow" title="黄色高亮"></button>
      <button class="dot" data-color="green" title="绿色高亮"></button>
      <button class="dot" data-color="blue" title="蓝色高亮"></button>
      <button class="dot" data-color="pink" title="粉色高亮"></button>
      <span class="sep"></span>
      <button class="btn" data-action="clip_selection">剪藏选区</button>
      <button class="btn" data-action="translate">翻译</button>
      <button class="btn" data-action="ask_ai">问 AI</button>
    </div>
  `;

  let currentSel = null;
  const hide = () => {{ host.style.display = "none"; }};

  const isEditable = (el) => {{
    if (!el || el.nodeType !== 1) return false;
    const tag = el.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || el.isContentEditable;
  }};

  const captureSelection = () => {{
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
    if (isEditable(document.activeElement)) return null;
    const quote = String(sel.toString() || "").trim();
    if (quote.length < 2) return null;
    const range = sel.getRangeAt(0);
    const rect = range.getBoundingClientRect();
    if (!rect || (rect.width === 0 && rect.height === 0)) return null;
    let prefix = "", suffix = "";
    try {{
      const pre = range.cloneRange();
      pre.collapse(true);
      const startNode = range.startContainer;
      if (startNode && startNode.nodeType === 3) {{
        const t = startNode.nodeValue || "";
        prefix = t.slice(Math.max(0, range.startOffset - 40), range.startOffset);
      }}
      const endNode = range.endContainer;
      if (endNode && endNode.nodeType === 3) {{
        const t = endNode.nodeValue || "";
        suffix = t.slice(range.endOffset, range.endOffset + 40);
      }}
    }} catch (_) {{}}
    let selectionHtml = "";
    try {{
      const box = document.createElement("div");
      box.appendChild(range.cloneContents());
      selectionHtml = box.innerHTML || "";
    }} catch (_) {{}}
    return {{ quote, prefix, suffix, selectionHtml, rect }};
  }};

  const show = () => {{
    const info = captureSelection();
    if (!info) {{ hide(); return; }}
    currentSel = info;
    const top = Math.max(8, info.rect.top - 42);
    const left = Math.min(window.innerWidth - 320, Math.max(8, info.rect.left));
    host.style.top = top + "px";
    host.style.left = left + "px";
    host.style.display = "block";
  }};

  shadow.addEventListener("mousedown", (e) => {{ e.stopPropagation(); }});
  shadow.addEventListener("click", (e) => {{
    const target = e.target;
    if (!target || !currentSel) return;
    const color = target.getAttribute("data-color");
    const action = target.getAttribute("data-action");
    const url = String(location.href || "");
    const title = String(document.title || "");
    if (color) {{
      emit({{ type: "highlight", color, quote: currentSel.quote, prefix: currentSel.prefix, suffix: currentSel.suffix, url, title }});
      hide();
    }} else if (action) {{
      emit({{ type: action, quote: currentSel.quote, selection_html: currentSel.selectionHtml, url, title }});
      hide();
    }}
  }});

  document.addEventListener("mouseup", () => setTimeout(show, 10), true);
  document.addEventListener("keyup", (e) => {{
    if (e.key === "Escape") hide();
    else setTimeout(show, 10);
  }}, true);
  document.addEventListener("mousedown", (e) => {{ if (e.target !== host) hide(); }}, true);
  window.addEventListener("scroll", hide, true);

  document.addEventListener("click", (e) => {{
    const mark = e.target && e.target.closest ? e.target.closest("mark.autoscape-hl") : null;
    if (!mark) return;
    const hlId = mark.getAttribute("data-autoscape-hl") || "";
    const clipId = mark.getAttribute("data-clip-id") || "";
    if (!hlId || !clipId) return;
    const parent = mark.parentNode;
    if (parent && confirm("移除此高亮批注？")) {{
      emit({{ type: "delete_highlight", clip_id: clipId, highlight_id: hlId }});
      while (mark.firstChild) parent.insertBefore(mark.firstChild, mark);
      parent.removeChild(mark);
    }}
  }}, false);

  window.__autoscapeReplayHighlights = (items) => {{
    injectStyle();
    if (!Array.isArray(items) || !document.body) return 0;
    const SKIP = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEXTAREA", "INPUT"]);
    let applied = 0;
    for (const item of items) {{
      if (!item || !item.highlight_id || !item.quote) continue;
      if (document.querySelector('mark.autoscape-hl[data-autoscape-hl="' + CSS.escape(item.highlight_id) + '"]')) {{
        continue;
      }}
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      let best = null, bestScore = -1;
      let node;
      while ((node = walker.nextNode())) {{
        const p = node.parentElement;
        if (!p || SKIP.has(p.tagName) || p.closest("mark.autoscape-hl")) continue;
        const val = node.nodeValue || "";
        let idx = val.indexOf(item.quote);
        while (idx !== -1) {{
          let score = 1;
          if (item.prefix) {{
            const before = val.slice(Math.max(0, idx - item.prefix.length), idx);
            if (before.endsWith(item.prefix)) score += 4;
          }}
          if (item.suffix) {{
            const after = val.slice(idx + item.quote.length, idx + item.quote.length + item.suffix.length);
            if (after.startsWith(item.suffix)) score += 4;
          }}
          if (score > bestScore) {{
            bestScore = score;
            best = {{ node, idx }};
          }}
          idx = val.indexOf(item.quote, idx + 1);
        }}
      }}
      if (best) {{
        try {{
          const range = document.createRange();
          range.setStart(best.node, best.idx);
          range.setEnd(best.node, best.idx + item.quote.length);
          const mark = document.createElement("mark");
          mark.className = "autoscape-hl";
          mark.setAttribute("data-autoscape-hl", item.highlight_id);
          mark.setAttribute("data-clip-id", item.clip_id || "");
          mark.setAttribute("data-color", item.color || "yellow");
          if (item.note) mark.setAttribute("title", item.note);
          range.surroundContents(mark);
          applied++;
        }} catch (_) {{}}
      }}
    }}
    return applied;
  }};
}})();"##
    )
}

/// Returns a tiny JS snippet that replays `items` into the active document via
/// `window.__autoscapeReplayHighlights(...)`.
pub fn build_highlight_replay_script(items: &[HighlightReplayItem]) -> String {
    let payload = serde_json::to_string(items).unwrap_or_else(|_| "[]".into());
    format!(
        "(() => {{ if (typeof window.__autoscapeReplayHighlights === 'function') {{ return window.__autoscapeReplayHighlights({payload}); }} return 0; }})();"
    )
}

// ============================================================================
// 3. Offline Web Clipper & Highlight Store
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipHighlight {
    pub highlight_id: String,
    pub quote: String,
    pub note: String,
    pub color: String,
    pub locator: NotesSourceLocator,
    pub created_at_ms: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipRecord {
    pub clip_id: String,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub author: String,
    pub excerpt: String,
    pub markdown_body: String,
    pub source_hash: String,
    pub snapshot_path: String,
    pub clipped_at_ms: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub highlights: Vec<ClipHighlight>,
    #[serde(default)]
    pub notes_receipt: Option<NotesSyncReceipt>,
    #[serde(default)]
    pub clip_mode: ClipMode,
    #[serde(default)]
    pub site_name: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub personal_note: String,
    #[serde(default)]
    pub autodown_body: String,
    #[serde(default)]
    pub autodown_path: String,
    #[serde(default)]
    pub stripped_noise_count: usize,
    #[serde(default)]
    pub media: Vec<ClipMediaAsset>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedClipIndex {
    next_id: u64,
    clips: BTreeMap<String, ClipRecord>,
}

fn infer_media_ext(url: &str, content_type: &str, kind: ClipMediaKind) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("image/png") {
        return "png";
    }
    if ct.contains("image/webp") {
        return "webp";
    }
    if ct.contains("image/gif") {
        return "gif";
    }
    if ct.contains("image/svg") {
        return "svg";
    }
    if ct.contains("image/jpeg") || ct.contains("image/jpg") {
        return "jpg";
    }
    if ct.contains("video/webm") {
        return "webm";
    }
    if ct.contains("video/mp4") {
        return "mp4";
    }
    if ct.contains("video/ogg") {
        return "ogv";
    }
    let path = url.split(['?', '#']).next().unwrap_or("");
    if let Some((_, ext)) = path.rsplit_once('.') {
        let e = ext.to_ascii_lowercase();
        match e.as_str() {
            "png" => return "png",
            "jpg" | "jpeg" => return "jpg",
            "webp" => return "webp",
            "gif" => return "gif",
            "svg" => return "svg",
            "mp4" | "m4v" => return "mp4",
            "webm" => return "webm",
            "mov" => return "mov",
            "ogv" => return "ogv",
            _ => {}
        }
    }
    match kind {
        ClipMediaKind::Image => "png",
        ClipMediaKind::Video => "mp4",
    }
}

fn infer_mime_from_ext(ext: &str, kind: ClipMediaKind) -> String {
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png".into(),
        "jpg" | "jpeg" => "image/jpeg".into(),
        "webp" => "image/webp".into(),
        "gif" => "image/gif".into(),
        "svg" => "image/svg+xml".into(),
        "mp4" | "m4v" => "video/mp4".into(),
        "webm" => "video/webm".into(),
        "mov" => "video/quicktime".into(),
        "ogv" => "video/ogg".into(),
        "ad" | "md" => "text/markdown".into(),
        _ => match kind {
            ClipMediaKind::Image => "image/png".into(),
            ClipMediaKind::Video => "video/mp4".into(),
        },
    }
}

fn is_direct_downloadable_video(url: &str) -> bool {
    let lower = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if lower.ends_with(".m3u8") || lower.ends_with(".mpd") {
        return false;
    }
    [".mp4", ".webm", ".mov", ".m4v", ".ogv"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn download_clip_media_asset(
    client: &reqwest::blocking::Client,
    assets_dir: &Path,
    seq: usize,
    kind: ClipMediaKind,
    url: &str,
    caption: &str,
) -> Option<ClipMediaAsset> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    if matches!(kind, ClipMediaKind::Video) && !is_direct_downloadable_video(url) {
        return None;
    }
    let max_bytes = match kind {
        ClipMediaKind::Image => MAX_CLIP_IMAGE_BYTES,
        ClipMediaKind::Video => MAX_CLIP_VIDEO_BYTES,
    };
    let mut resp = client.get(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    // Skip HTML pages returned for video embeds or broken image links.
    if ct.to_ascii_lowercase().contains("text/html") {
        return None;
    }
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return None;
        }
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = resp.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        if buf.len() + n > max_bytes {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    if buf.is_empty() {
        return None;
    }

    let ext = infer_media_ext(url, &ct, kind);
    let url_stem = url
        .split(['?', '#'])
        .next()
        .unwrap_or("asset")
        .rsplit('/')
        .next()
        .unwrap_or("asset");
    let stem_clean = sanitize_filename(
        url_stem
            .rsplit_once('.')
            .map(|(s, _)| s)
            .unwrap_or(url_stem),
    );
    let filename = format!("{seq:02}-{}.{ext}", truncate_chars(&stem_clean, 40));
    fs::create_dir_all(assets_dir).ok()?;
    let target = assets_dir.join(&filename);
    let tmp = assets_dir.join(format!("{filename}.tmp"));
    fs::write(&tmp, &buf).ok()?;
    fs::rename(&tmp, &target).ok()?;

    let mime = if ct.trim().is_empty() {
        infer_mime_from_ext(ext, kind)
    } else {
        ct.split(';').next().unwrap_or("").trim().to_string()
    };
    Some(ClipMediaAsset {
        kind,
        original_url: url.to_string(),
        local_path: target.to_string_lossy().to_string(),
        mime,
        bytes: buf.len() as u64,
        sha256: sha256_hex(&buf),
        caption: caption.to_string(),
    })
}

pub struct WebClipperStore {
    root: PathBuf,
    next_id: u64,
    clips: BTreeMap<String, ClipRecord>,
}

impl WebClipperStore {
    pub fn open(config_root: &Path) -> Self {
        let root = config_root.join("clips");
        let index_path = root.join("index.json");
        let mut store = Self {
            root,
            next_id: 1,
            clips: BTreeMap::new(),
        };
        if let Ok(raw) = fs::read_to_string(&index_path) {
            if let Ok(idx) = serde_json::from_str::<PersistedClipIndex>(&raw) {
                store.next_id = idx.next_id.max(1);
                store.clips = idx.clips;
            }
        }
        store
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn save(&self) -> Result<(), String> {
        fs::create_dir_all(&self.root).map_err(|e| format!("create clips dir: {e}"))?;
        let payload = PersistedClipIndex {
            next_id: self.next_id,
            clips: self.clips.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        let index_path = self.root.join("index.json");
        let tmp = self.root.join("index.json.tmp");
        fs::write(&tmp, bytes).map_err(|e| format!("write clips tmp: {e}"))?;
        fs::rename(&tmp, &index_path).map_err(|e| format!("commit clips index: {e}"))?;
        Ok(())
    }

    pub fn clip_page(
        &mut self,
        url: &str,
        title: &str,
        author: &str,
        markdown_body: &str,
        tags: Vec<String>,
    ) -> Result<ClipRecord, String> {
        let clean_url = url.trim();
        if clean_url.is_empty() {
            return Err("clip url must not be empty".into());
        }
        let body = markdown_body.trim();
        let effective_body = if body.is_empty() { title.trim() } else { body };
        let clip_id = format!("clip-{}", self.next_id);
        self.next_id += 1;
        let domain = {
            let h = extract_host(clean_url);
            if h.is_empty() { "local".into() } else { h }
        };
        let clean_title = if title.trim().is_empty() {
            clean_url.to_string()
        } else {
            title.trim().to_string()
        };
        let clean_author = if author.trim().is_empty() {
            domain.clone()
        } else {
            author.trim().to_string()
        };
        let excerpt = truncate_chars(effective_body, 220);
        let source_hash = sha256_hex(effective_body.as_bytes());
        let clip_dir = self.root.join(&clip_id);
        fs::create_dir_all(&clip_dir).map_err(|e| format!("create clip dir: {e}"))?;
        let snap_path = clip_dir.join("snapshot.md");
        let ad_path = clip_dir.join("clip.ad");
        let snap_content = format!(
            "---\nclip_id: {clip_id}\nurl: {clean_url}\ntitle: {clean_title}\nauthor: {clean_author}\nsource_hash: {source_hash}\n---\n\n# {clean_title}\n\n{effective_body}\n"
        );
        let ad_content = format!(
            "# {clean_title}\n\n$callout(type: \"info\", title: \"网页剪藏来源\") {{\n  - 来源：{clean_url}\n  - 作者：{clean_author}\n}}\n\n{effective_body}\n"
        );
        fs::write(&snap_path, snap_content.as_bytes())
            .map_err(|e| format!("write clip snapshot: {e}"))?;
        fs::write(&ad_path, ad_content.as_bytes())
            .map_err(|e| format!("write clip.ad: {e}"))?;
        let rec = ClipRecord {
            clip_id: clip_id.clone(),
            url: clean_url.to_string(),
            domain: domain.clone(),
            title: clean_title,
            author: clean_author,
            excerpt,
            markdown_body: effective_body.to_string(),
            source_hash,
            snapshot_path: snap_path.to_string_lossy().to_string(),
            clipped_at_ms: now_ms(),
            tags,
            highlights: Vec::new(),
            notes_receipt: None,
            clip_mode: ClipMode::Article,
            site_name: domain,
            published_at: String::new(),
            personal_note: String::new(),
            autodown_body: ad_content,
            autodown_path: ad_path.to_string_lossy().to_string(),
            stripped_noise_count: 0,
            media: Vec::new(),
        };
        self.clips.insert(clip_id, rec.clone());
        self.save()?;
        Ok(rec)
    }

    /// Saves a rich extracted AutoDown clip, optionally downloading up to 16
    /// media assets (images/posters <=8 MiB, direct videos <=20 MiB) locally
    /// and rewriting links in `clip.ad` to local relative `assets/...` paths.
    pub fn clip_autodown_article(
        &mut self,
        extracted: &ExtractedWebClip,
        personal_note: &str,
        tags: Vec<String>,
        download_media: bool,
        proxy_url: Option<&str>,
    ) -> Result<ClipRecord, String> {
        let clean_url = extracted.url.trim();
        if clean_url.is_empty() {
            return Err("clip url must not be empty".into());
        }
        let clip_id = format!("clip-{}", self.next_id);
        self.next_id += 1;
        let domain = {
            let h = extract_host(clean_url);
            if h.is_empty() { "local".into() } else { h }
        };
        let clip_dir = self.root.join(&clip_id);
        fs::create_dir_all(&clip_dir).map_err(|e| format!("create clip dir: {e}"))?;

        let mut ad_body = extracted.autodown_body.clone();
        let mut media_assets = Vec::new();
        if download_media && !extracted.media_urls.is_empty() {
            let direct_client = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(5))
                .no_proxy()
                .user_agent("AutoScape/0.1 WebClipper")
                .build()
                .ok();
            let proxied_client = proxy_url
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .and_then(|pu| {
                    let proxy = reqwest::Proxy::all(pu).ok()?;
                    reqwest::blocking::Client::builder()
                        .timeout(Duration::from_secs(5))
                        .proxy(proxy)
                        .user_agent("AutoScape/0.1 WebClipper")
                        .build()
                        .ok()
                });
            let assets_dir = clip_dir.join("assets");
            for (kind, media_url, caption) in
                extracted.media_urls.iter().take(MAX_CLIP_MEDIA_ASSETS)
            {
                let host = extract_host(media_url);
                let is_loopback = host.eq_ignore_ascii_case("localhost")
                    || host == "127.0.0.1"
                    || host == "::1"
                    || host == "[::1]";
                let Some(client) = (if is_loopback {
                    direct_client.as_ref()
                } else {
                    proxied_client.as_ref().or(direct_client.as_ref())
                }) else {
                    continue;
                };
                let seq = media_assets.len() + 1;
                if let Some(asset) = download_clip_media_asset(
                    client,
                    &assets_dir,
                    seq,
                    *kind,
                    media_url,
                    caption,
                ) {
                    if let Some(fname) = Path::new(&asset.local_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                    {
                        let rel = format!("assets/{fname}");
                        let needle = format!("({})", asset.original_url);
                        let repl = format!("({rel})");
                        ad_body = ad_body.replace(&needle, &repl);
                    }
                    media_assets.push(asset);
                }
            }
        }

        let effective_body = if ad_body.trim().is_empty() {
            extracted.title.clone()
        } else {
            ad_body.clone()
        };
        let source_hash = sha256_hex(effective_body.as_bytes());
        let ad_path = clip_dir.join("clip.ad");
        let snap_path = clip_dir.join("snapshot.md");
        let ad_tmp = clip_dir.join("clip.ad.tmp");
        fs::write(&ad_tmp, effective_body.as_bytes())
            .map_err(|e| format!("write clip.ad tmp: {e}"))?;
        fs::rename(&ad_tmp, &ad_path).map_err(|e| format!("commit clip.ad: {e}"))?;

        let snap_content = format!(
            "---\nclip_id: {clip_id}\nurl: {clean_url}\ntitle: {}\nauthor: {}\nsite: {}\nmode: {}\nstripped_noise_count: {}\nsource_hash: {source_hash}\n---\n\n{effective_body}\n",
            extracted.title,
            extracted.author,
            extracted.site_name,
            extracted.clip_mode.as_str(),
            extracted.stripped_noise_count,
        );
        fs::write(&snap_path, snap_content.as_bytes())
            .map_err(|e| format!("write clip snapshot: {e}"))?;

        let rec = ClipRecord {
            clip_id: clip_id.clone(),
            url: clean_url.to_string(),
            domain,
            title: extracted.title.clone(),
            author: extracted.author.clone(),
            excerpt: extracted.excerpt.clone(),
            markdown_body: effective_body.clone(),
            source_hash,
            snapshot_path: snap_path.to_string_lossy().to_string(),
            clipped_at_ms: now_ms(),
            tags,
            highlights: Vec::new(),
            notes_receipt: None,
            clip_mode: extracted.clip_mode,
            site_name: extracted.site_name.clone(),
            published_at: extracted.published_at.clone(),
            personal_note: personal_note.trim().to_string(),
            autodown_body: effective_body,
            autodown_path: ad_path.to_string_lossy().to_string(),
            stripped_noise_count: extracted.stripped_noise_count,
            media: media_assets,
        };
        self.clips.insert(clip_id, rec.clone());
        self.save()?;
        Ok(rec)
    }

    pub fn delete_clip(&mut self, clip_id: &str) -> Result<bool, String> {
        let removed = self.clips.remove(clip_id).is_some();
        if removed {
            let dir = self.root.join(clip_id);
            let _ = fs::remove_dir_all(&dir);
            self.save()?;
        }
        Ok(removed)
    }

    pub fn add_highlight(
        &mut self,
        clip_id: &str,
        quote: &str,
        note: &str,
        color: &str,
        locator: Option<NotesSourceLocator>,
    ) -> Result<ClipHighlight, String> {
        let q = quote.trim();
        if q.is_empty() {
            return Err("highlight quote must not be empty".into());
        }
        let valid_color = match color.trim().to_ascii_lowercase().as_str() {
            "green" => "green",
            "blue" => "blue",
            "pink" => "pink",
            _ => "yellow",
        };
        let clip = self
            .clips
            .get_mut(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let hid = format!("{clip_id}-hl-{}", clip.highlights.len() + 1);
        let loc = locator.unwrap_or_else(|| NotesSourceLocator {
            kind: "url".into(),
            value: truncate_chars(&clip.url, 1024),
            v: Some(1),
        });
        let hl = ClipHighlight {
            highlight_id: hid,
            quote: q.to_string(),
            note: note.trim().to_string(),
            color: valid_color.into(),
            locator: loc,
            created_at_ms: now_ms(),
            revision: 1,
        };
        clip.highlights.push(hl.clone());
        self.save()?;
        Ok(hl)
    }

    pub fn update_highlight_note(
        &mut self,
        clip_id: &str,
        highlight_id: &str,
        new_note: &str,
    ) -> Result<ClipHighlight, String> {
        let clip = self
            .clips
            .get_mut(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let hl = clip
            .highlights
            .iter_mut()
            .find(|h| h.highlight_id == highlight_id)
            .ok_or_else(|| format!("highlight `{highlight_id}` not found"))?;
        hl.note = new_note.trim().to_string();
        hl.revision += 1;
        let updated = hl.clone();
        self.save()?;
        Ok(updated)
    }

    pub fn delete_highlight(&mut self, clip_id: &str, highlight_id: &str) -> Result<bool, String> {
        let clip = self
            .clips
            .get_mut(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let before = clip.highlights.len();
        clip.highlights.retain(|h| h.highlight_id != highlight_id);
        let removed = clip.highlights.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Returns all persisted highlights across clips matching `url` (normalized),
    /// ready for idempotent DOM replay in WebView2.
    pub fn highlights_for_url(&self, url: &str) -> Vec<HighlightReplayItem> {
        let target = normalize_clip_url_for_match(url);
        if target.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for clip in self.clips.values() {
            if normalize_clip_url_for_match(&clip.url) != target {
                continue;
            }
            for hl in &clip.highlights {
                let (prefix, suffix) = if hl.locator.kind == "text_quote" {
                    serde_json::from_str::<serde_json::Value>(&hl.locator.value)
                        .ok()
                        .map(|v| {
                            (
                                v.get("prefix")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                v.get("suffix")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                            )
                        })
                        .unwrap_or_default()
                } else {
                    (String::new(), String::new())
                };
                out.push(HighlightReplayItem {
                    clip_id: clip.clip_id.clone(),
                    highlight_id: hl.highlight_id.clone(),
                    quote: hl.quote.clone(),
                    note: hl.note.clone(),
                    color: hl.color.clone(),
                    prefix,
                    suffix,
                });
            }
        }
        out
    }

    /// Finds an existing clip for `url` (normalized) or creates a new selection clip,
    /// then appends a highlight with a bounded `text_quote` locator (`exact`, `prefix`, `suffix`).
    #[allow(clippy::too_many_arguments)]
    pub fn add_or_append_selection_highlight(
        &mut self,
        url: &str,
        title: &str,
        quote: &str,
        note: &str,
        color: &str,
        prefix: &str,
        suffix: &str,
    ) -> Result<(ClipRecord, ClipHighlight), String> {
        let clean_url = url.trim();
        let clean_quote = quote.trim();
        if clean_url.is_empty() {
            return Err("highlight url must not be empty".into());
        }
        if clean_quote.is_empty() {
            return Err("highlight quote must not be empty".into());
        }
        let target = normalize_clip_url_for_match(clean_url);
        let existing_id = self
            .clips
            .values()
            .find(|c| normalize_clip_url_for_match(&c.url) == target)
            .map(|c| c.clip_id.clone());
        let clip_id = match existing_id {
            Some(id) => id,
            None => {
                let rec = self.clip_page(
                    clean_url,
                    if title.trim().is_empty() {
                        clean_url
                    } else {
                        title.trim()
                    },
                    "",
                    clean_quote,
                    vec!["highlight".into()],
                )?;
                rec.clip_id
            }
        };

        let exact_short = truncate_chars(clean_quote, 240);
        let prefix_short = truncate_chars(prefix.trim(), 64);
        let suffix_short = truncate_chars(suffix.trim(), 64);
        let loc_json = serde_json::json!({
            "exact": exact_short,
            "prefix": prefix_short,
            "suffix": suffix_short,
        })
        .to_string();
        let loc_value = if loc_json.chars().count() <= 1024 {
            loc_json
        } else {
            truncate_chars(clean_quote, 1024)
        };
        let locator = NotesSourceLocator {
            kind: "text_quote".into(),
            value: loc_value,
            v: Some(1),
        };
        let hl = self.add_highlight(&clip_id, clean_quote, note, color, Some(locator))?;
        let clip = self
            .clips
            .get(&clip_id)
            .cloned()
            .ok_or_else(|| format!("clip `{clip_id}` disappeared"))?;
        Ok((clip, hl))
    }

    pub fn set_notes_receipt(
        &mut self,
        clip_id: &str,
        receipt: NotesSyncReceipt,
    ) -> Result<(), String> {
        let clip = self
            .clips
            .get_mut(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        clip.notes_receipt = Some(receipt);
        self.save()
    }

    pub fn clip_dir(&self, clip_id: &str) -> PathBuf {
        self.root.join(clip_id)
    }

    pub fn get_clip(&self, clip_id: &str) -> Option<&ClipRecord> {
        self.clips.get(clip_id)
    }

    pub fn list_clips(&self, domain_filter: Option<&str>) -> Vec<ClipRecord> {
        let mut out: Vec<ClipRecord> = self
            .clips
            .values()
            .filter(|c| match domain_filter {
                Some(d) if !d.trim().is_empty() => c.domain.contains(d.trim()),
                _ => true,
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| b.clipped_at_ms.cmp(&a.clipped_at_ms));
        out
    }

    pub fn render_annotated_markdown(&self, clip_id: &str) -> Result<String, String> {
        let clip = self
            .get_clip(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let base = if !clip.autodown_body.trim().is_empty() {
            clip.autodown_body.clone()
        } else {
            format!("# {}\n\nSource: {}\n\n{}\n", clip.title, clip.url, clip.markdown_body)
        };
        let mut md = base;
        if !clip.highlights.is_empty() {
            md.push_str("\n## Highlights & Annotations\n\n");
            for hl in &clip.highlights {
                md.push_str(&format!("- [{}] > {}\n", hl.color, hl.quote));
                if !hl.note.is_empty() {
                    md.push_str(&format!("  - Note: {}\n", hl.note));
                }
            }
        }
        Ok(md)
    }
}

// ============================================================================
// 4. `notes.fpack/1` HTTP/1.1 Client (real nested + legacy flat contract)
// ============================================================================

/// Truncates the synced body cleanly to <= 15,500 UTF-8 bytes to stay safely
/// inside `auto-notes`'s 16 KiB `text` limit.
pub fn prepare_notes_sync_body(autodown_body: &str) -> (String, bool) {
    if autodown_body.len() <= MAX_NOTES_BODY_BYTES {
        return (autodown_body.to_string(), false);
    }
    let notice = "\n\n> 内容已截断（完整 AutoDown 文档已随附件 clip.ad 导入）。\n";
    let budget = MAX_NOTES_BODY_BYTES.saturating_sub(notice.len());
    let sliced = truncate_utf8_bytes(autodown_body, budget);
    (format!("{sliced}{notice}"), true)
}

/// Normalizes and caps tags per `notes.fpack/1` NOTES-008:
/// at most 10 unique non-empty tags, each <= 32 UTF-8 bytes.
pub fn normalize_notes_tags(tags: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in tags {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let capped = truncate_utf8_bytes(trimmed, MAX_NOTES_TAG_BYTES).trim();
        if capped.is_empty() {
            continue;
        }
        let key = capped.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(capped.to_string());
            if out.len() >= MAX_NOTES_TAGS {
                break;
            }
        }
    }
    out
}

pub fn is_offline_notes_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("connect notes.fpack/1")
        || lower.contains("connection refused")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("resolve ")
        || lower.contains("no address for")
        || lower.contains("unreachable")
        || lower.contains("os error 10061")
        || lower.contains("os error 111")
}

fn decode_chunked_body(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    loop {
        let Some((len_line, after)) = rest.split_once("\r\n") else {
            return raw.to_string();
        };
        let len_hex = len_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(len_hex, 16) else {
            return raw.to_string();
        };
        if chunk_len == 0 {
            break;
        }
        if after.len() < chunk_len {
            out.push_str(after);
            break;
        }
        out.push_str(&after[..chunk_len]);
        let next = &after[chunk_len..];
        rest = next.strip_prefix("\r\n").unwrap_or(next);
    }
    out
}

fn unwrap_json_value(raw: &str) -> Result<serde_json::Value, String> {
    let mut val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("parse json: {e}"))?;
    for _ in 0..2 {
        if let serde_json::Value::String(inner) = val {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&inner) {
                val = parsed;
            } else {
                val = serde_json::Value::String(inner);
                break;
            }
        } else {
            break;
        }
    }
    Ok(val)
}

fn parse_note_id_pair(raw: &serde_json::Value) -> (Option<i64>, Option<String>) {
    let extract_from = |v: &serde_json::Value| -> (Option<i64>, Option<String>) {
        if let Some(n) = v.as_i64() {
            return (Some(n), Some(format!("n-{n}")));
        }
        if let Some(s) = v.as_str() {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return (None, None);
            }
            let num = trimmed
                .strip_prefix("n-")
                .unwrap_or(trimmed)
                .parse::<i64>()
                .ok();
            let normalized = if trimmed.starts_with("n-") {
                trimmed.to_string()
            } else if let Some(n) = num {
                format!("n-{n}")
            } else {
                trimmed.to_string()
            };
            return (num, Some(normalized));
        }
        (None, None)
    };
    if let Some(v) = raw
        .get("note")
        .and_then(|n| n.get("note_id").or_else(|| n.get("id")))
    {
        let pair = extract_from(v);
        if pair.0.is_some() || pair.1.is_some() {
            return pair;
        }
    }
    if let Some(v) = raw.get("receipt").and_then(|r| r.get("note_id")) {
        let pair = extract_from(v);
        if pair.0.is_some() || pair.1.is_some() {
            return pair;
        }
    }
    if let Some(v) = raw.get("note_id") {
        return extract_from(v);
    }
    (None, None)
}

#[derive(Clone, Debug)]
pub struct NotesFeaturePackClient {
    base_url: String,
    timeout: Duration,
}

impl NotesFeaturePackClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            timeout: Duration::from_secs(5),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn from_env() -> Self {
        let url = std::env::var("015_NOTES_DAEMON")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("NOTES_DAEMON")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                std::env::var("AUTOSCAPE_NOTES_FP_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| DEFAULT_NOTES_FP_URL.to_string());
        Self::new(url)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn parse_host_port(&self) -> Result<(String, u16, String), String> {
        let rest = self
            .base_url
            .strip_prefix("http://")
            .ok_or_else(|| {
                format!(
                    "only http:// supported for local notes.fpack/1 client: `{}`",
                    self.base_url
                )
            })?;
        let (host_port, base_path) = match rest.split_once('/') {
            Some((hp, p)) => (hp, format!("/{p}")),
            None => (rest, String::new()),
        };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>()
                    .map_err(|_| format!("invalid port `{p}`"))?,
            ),
            None => (host_port.to_string(), 80),
        };
        Ok((host, port, base_path))
    }

    fn http_request(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<(u16, String), String> {
        let (host, port, base_path) = self.parse_host_port()?;
        let addr = format!("{host}:{port}")
            .to_socket_addrs()
            .map_err(|e| format!("resolve {host}:{port}: {e}"))?
            .next()
            .ok_or_else(|| format!("no address for {host}:{port}"))?;
        let mut stream = TcpStream::connect_timeout(&addr, self.timeout)
            .map_err(|e| format!("connect notes.fpack/1 {host}:{port}: {e}"))?;
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(self.timeout));

        let full_path = format!("{base_path}{path}");
        let payload = body.unwrap_or("");
        let req = if body.is_some() {
            format!(
                "{method} {full_path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
        } else {
            format!(
                "{method} {full_path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
            )
        };
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("write request: {e}"))?;
        let mut resp = String::new();
        stream
            .read_to_string(&mut resp)
            .map_err(|e| format!("read response: {e}"))?;
        let (head, raw_body) = resp
            .split_once("\r\n\r\n")
            .or_else(|| resp.split_once("\n\n"))
            .ok_or_else(|| "malformed HTTP response".to_string())?;
        let status_code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let is_chunked = head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked");
        let resp_body = if is_chunked {
            decode_chunked_body(raw_body)
        } else {
            raw_body.to_string()
        };
        Ok((status_code, resp_body))
    }

    pub fn probe_health(&self) -> Result<NotesHealthReport, String> {
        let (status, body) = self.http_request("GET", "/api/health", None)?;
        if status != 200 {
            return Err(format!("notes.fpack/1 health HTTP {status}: {body}"));
        }
        let val = unwrap_json_value(&body).map_err(|e| format!("parse health json: {e}"))?;
        let st = val
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let iface = val
            .get("interface")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(NotesHealthReport {
            compatible: st == "ok" && iface == NOTES_FP_INTERFACE,
            status: st,
            interface: iface,
        })
    }

    /// Calls `POST /api/entry/v1/source/capture` with ALL 7 envelope fields present.
    #[allow(clippy::too_many_arguments)]
    pub fn capture_source_adapter(
        &self,
        cred: &str,
        producer: &str,
        operation_id: &str,
        source: &NotesFpSourceSnapshot,
        text: &str,
        attachment_path: &str,
        attachment_name: &str,
    ) -> Result<NotesSyncReceipt, String> {
        if !matches!(producer, "scape" | "lens" | "reader") {
            return Err(format!(
                "unknown producer `{producer}` (expected scape|lens|reader)"
            ));
        }
        validate_operation_id(operation_id)?;
        validate_frozen_source(source)?;
        let source_json = serde_json::to_string(source).map_err(|e| e.to_string())?;
        let payload = serde_json::json!({
            "cred": cred,
            "producer": producer,
            "operation_id": operation_id,
            "source_json": source_json,
            "text": text,
            "attachment_path": attachment_path,
            "attachment_name": attachment_name,
        });
        let (status, body) = self.http_request(
            "POST",
            "/api/entry/v1/source/capture",
            Some(&serde_json::to_string(&payload).map_err(|e| e.to_string())?),
        )?;
        parse_receipt_response(status, &body, operation_id, "/api/entry/v1/source/capture")
    }

    /// Calls `POST /api/fp/v1/capture` directly.
    pub fn capture_fp_v1(
        &self,
        operation_id: &str,
        attempt_id: &str,
        source: &NotesFpSourceSnapshot,
        text: &str,
    ) -> Result<NotesSyncReceipt, String> {
        validate_operation_id(operation_id)?;
        validate_operation_id(attempt_id)?;
        validate_frozen_source(source)?;
        let payload = serde_json::json!({
            "operation_id": operation_id,
            "attempt_id": attempt_id,
            "source": source,
            "text": text,
        });
        let (status, body) = self.http_request(
            "POST",
            "/api/fp/v1/capture",
            Some(&serde_json::to_string(&payload).map_err(|e| e.to_string())?),
        )?;
        parse_receipt_response(status, &body, operation_id, "/api/fp/v1/capture")
    }

    /// Calls `POST /api/assets/v1/import` to attach a local media asset or full `clip.ad`.
    #[allow(clippy::too_many_arguments)]
    pub fn import_asset(
        &self,
        operation_id: &str,
        note_id_num: i64,
        path: &Path,
        name: &str,
        kind: &str,
        mime: &str,
        source: &str,
    ) -> Result<serde_json::Value, String> {
        validate_operation_id(operation_id)?;
        if !matches!(kind, "image" | "video" | "file") {
            return Err(format!("invalid asset kind `{kind}`"));
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if FORBIDDEN_ASSET_EXTS.contains(&ext.as_str()) {
            return Err(format!("forbidden asset extension `.{ext}`"));
        }
        let meta = fs::metadata(path).map_err(|e| format!("stat asset {}: {e}", path.display()))?;
        let limit = match kind {
            "image" => MAX_ASSET_IMPORT_IMAGE_BYTES,
            "video" => MAX_ASSET_IMPORT_VIDEO_BYTES,
            _ => MAX_ASSET_IMPORT_FILE_BYTES,
        };
        if meta.len() > limit {
            return Err(format!("asset exceeds {kind} size limit ({} > {limit})", meta.len()));
        }
        let payload = serde_json::json!({
            "operation_id": operation_id,
            "note_id": note_id_num.to_string(),
            "path": path.to_string_lossy(),
            "name": name,
            "kind": kind,
            "mime": mime,
            "source": source,
        });
        let (status, body) = self.http_request(
            "POST",
            "/api/assets/v1/import",
            Some(&serde_json::to_string(&payload).map_err(|e| e.to_string())?),
        )?;
        if status != 200 {
            return Err(format!("notes.fpack/1 asset import HTTP {status}: {body}"));
        }
        let val = unwrap_json_value(&body).map_err(|e| format!("parse asset import json: {e}"))?;
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let code = val.get("err_code").and_then(|v| v.as_str()).unwrap_or("error");
            let detail = val.get("err_detail").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!("asset import rejected ({code}): {detail}"));
        }
        Ok(val)
    }

    /// Calls `POST /api/fp/v1/tags` (NOTES-008) with normalized tags.
    #[allow(clippy::too_many_arguments)]
    pub fn set_tags(
        &self,
        cred: &str,
        attempt_id: &str,
        note_id_str: &str,
        expected_revision: i64,
        tags: &[String],
        operation_id: &str,
    ) -> Result<Vec<String>, String> {
        validate_operation_id(operation_id)?;
        validate_operation_id(attempt_id)?;
        let normalized = normalize_notes_tags(tags);
        if normalized.is_empty() {
            return Ok(Vec::new());
        }
        let tags_json = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
        let payload = serde_json::json!({
            "cred": cred,
            "interface_version": NOTES_FP_INTERFACE,
            "attempt_id": attempt_id,
            "note_id": note_id_str,
            "expected_revision": expected_revision,
            "tags_json": tags_json,
            "operation_id": operation_id,
        });
        let (status, body) = self.http_request(
            "POST",
            "/api/fp/v1/tags",
            Some(&serde_json::to_string(&payload).map_err(|e| e.to_string())?),
        )?;
        if status != 200 {
            return Err(format!("notes.fpack/1 tags HTTP {status}: {body}"));
        }
        let val = unwrap_json_value(&body).map_err(|e| format!("parse tags json: {e}"))?;
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let code = val.get("err_code").and_then(|v| v.as_str()).unwrap_or("error");
            let detail = val.get("err_detail").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!("tags update rejected ({code}): {detail}"));
        }
        Ok(normalized)
    }
}

fn parse_receipt_response(
    status: u16,
    body: &str,
    operation_id: &str,
    endpoint: &str,
) -> Result<NotesSyncReceipt, String> {
    if status != 200 {
        return Err(format!("notes.fpack/1 {endpoint} HTTP {status}: {body}"));
    }
    let val = unwrap_json_value(body).map_err(|e| format!("parse receipt json: {e}"))?;
    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true);
    if !ok {
        let code = val.get("err_code").and_then(|v| v.as_str()).unwrap_or("error");
        let detail = val.get("err_detail").and_then(|v| v.as_str()).unwrap_or("");
        return Err(format!("notes.fpack/1 rejected ({code}): {detail}"));
    }
    let (note_id, note_id_str) = parse_note_id_pair(&val);
    let revision = val
        .get("note")
        .and_then(|n| n.get("revision"))
        .and_then(|v| v.as_i64())
        .or_else(|| val.get("revision").and_then(|v| v.as_i64()));
    let replayed = val
        .get("replayed")
        .and_then(|v| v.as_bool())
        .or_else(|| {
            val.get("receipt")
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str())
                .map(|s| s == "replayed")
        })
        .unwrap_or(false);
    Ok(NotesSyncReceipt {
        ok: true,
        operation_id: operation_id.to_string(),
        note_id,
        revision,
        replayed,
        endpoint: endpoint.to_string(),
        raw_json: body.to_string(),
        synced_at_ms: now_ms(),
        note_id_str,
        synced_assets: 0,
        synced_tags: Vec::new(),
        handoff_path: None,
    })
}

// ============================================================================
// 5. Offline Fallbacks: Launcher File Handoff & Upgraded Jade Snapshot Bundle
// ============================================================================

/// Writes a v1 Launcher handoff envelope atomically under `<handoff_dir>/incoming/<operation_id>.json`.
pub fn write_launcher_handoff(
    handoff_dir: &Path,
    operation_id: &str,
    producer: &str,
    source: &NotesFpSourceSnapshot,
    text: &str,
) -> Result<PathBuf, String> {
    validate_operation_id(operation_id)?;
    validate_frozen_source(source)?;
    let incoming = handoff_dir.join("incoming");
    fs::create_dir_all(&incoming).map_err(|e| format!("create handoff dir: {e}"))?;
    let envelope = serde_json::json!({
        "schema_version": 1,
        "producer": producer,
        "producer_version": env!("CARGO_PKG_VERSION"),
        "operation_id": operation_id,
        "intent": "capture",
        "text": text,
        "source": source,
    });
    let bytes = serde_json::to_vec_pretty(&envelope).map_err(|e| e.to_string())?;
    let target = incoming.join(format!("{operation_id}.json"));
    let tmp = incoming.join(format!("{operation_id}.json.tmp"));
    fs::write(&tmp, bytes).map_err(|e| format!("write handoff tmp: {e}"))?;
    fs::rename(&tmp, &target).map_err(|e| format!("commit handoff envelope: {e}"))?;
    Ok(target)
}

/// Exports a clip as a Jade snapshot bundle (`manifest.json` written LAST as integrity marker).
/// Upgraded in PLAN-072 to also emit `note.ad`, copy local media files into `attachments/`
/// with SHA-256 verification, and populate `manifest.json`'s `attachments` array.
/// Rejects re-exporting the same `export_id` with different content (`request_conflict`).
pub fn export_jade_snapshot(
    export_dir: &Path,
    export_id: &str,
    clip: &ClipRecord,
) -> Result<PathBuf, String> {
    validate_operation_id(export_id)?;
    let safe_id = sanitize_filename(export_id);
    let pkg_dir = export_dir.join(&safe_id);
    let manifest_path = pkg_dir.join("manifest.json");
    let source = build_scape_source_snapshot(
        &clip.url,
        &clip.title,
        &clip.author,
        &clip.excerpt,
        &clip.markdown_body,
        "url",
        &clip.url,
    )?;
    if manifest_path.exists() {
        let existing_raw = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("read existing manifest: {e}"))?;
        let existing: serde_json::Value = serde_json::from_str(&existing_raw)
            .map_err(|e| format!("parse existing manifest: {e}"))?;
        let prev_hash = existing
            .get("source")
            .and_then(|s| s.get("source_hash"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let prev_clip = existing
            .get("clip_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if prev_hash != source.source_hash || prev_clip != clip.clip_id {
            return Err(format!(
                "request_conflict: export_id `{export_id}` already exists with different content"
            ));
        }
        return Ok(pkg_dir);
    }

    let attachments_dir = pkg_dir.join("attachments");
    fs::create_dir_all(&attachments_dir)
        .map_err(|e| format!("create jade export dir: {e}"))?;

    let note_ad = if !clip.autodown_body.trim().is_empty() {
        clip.autodown_body.clone()
    } else {
        format!("# {}\n\n{}\n", clip.title, clip.markdown_body)
    };
    let note_md = if clip.markdown_body.trim_start().starts_with("# ") {
        format!("{}\n", clip.markdown_body.trim())
    } else {
        format!("# {}\n\n{}\n", clip.title, clip.markdown_body)
    };
    let note_json = serde_json::to_vec_pretty(clip).map_err(|e| e.to_string())?;
    let source_json = serde_json::to_vec_pretty(&source).map_err(|e| e.to_string())?;
    fs::write(pkg_dir.join("note.json"), note_json)
        .map_err(|e| format!("storage_unwritable note.json: {e}"))?;
    fs::write(pkg_dir.join("note.md"), note_md.as_bytes())
        .map_err(|e| format!("storage_unwritable note.md: {e}"))?;
    fs::write(pkg_dir.join("note.ad"), note_ad.as_bytes())
        .map_err(|e| format!("storage_unwritable note.ad: {e}"))?;
    fs::write(pkg_dir.join("note.txt"), clip.markdown_body.as_bytes())
        .map_err(|e| format!("storage_unwritable note.txt: {e}"))?;
    fs::write(pkg_dir.join("source.json"), source_json)
        .map_err(|e| format!("storage_unwritable source.json: {e}"))?;

    let mut manifest_attachments = Vec::new();
    for (idx, media) in clip.media.iter().enumerate() {
        let src_path = Path::new(&media.local_path);
        if !src_path.exists() {
            continue;
        }
        let raw_name = src_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset");
        let dest_name = format!("{:02}-{}", idx + 1, sanitize_filename(raw_name));
        let dest_path = attachments_dir.join(&dest_name);
        let bytes = fs::read(src_path)
            .map_err(|e| format!("read media asset {}: {e}", src_path.display()))?;
        let actual_sha = sha256_hex(&bytes);
        if !media.sha256.is_empty() && actual_sha != media.sha256 {
            return Err(format!(
                "sha256 mismatch for media asset `{raw_name}`"
            ));
        }
        fs::write(&dest_path, &bytes)
            .map_err(|e| format!("storage_unwritable attachment {dest_name}: {e}"))?;
        manifest_attachments.push(serde_json::json!({
            "name": dest_name,
            "path": format!("attachments/{dest_name}"),
            "kind": media.kind.as_str(),
            "mime": media.mime,
            "bytes": bytes.len(),
            "sha256": actual_sha,
            "original_url": media.original_url,
            "caption": media.caption,
        }));
    }

    // Write manifest.json LAST as atomic completion marker.
    let manifest = serde_json::json!({
        "export_id": export_id,
        "clip_id": clip.clip_id,
        "producer": "scape",
        "source": source,
        "attachments": manifest_attachments,
        "exported_at_ms": now_ms(),
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let tmp = pkg_dir.join("manifest.json.tmp");
    fs::write(&tmp, manifest_bytes).map_err(|e| format!("storage_unwritable manifest tmp: {e}"))?;
    fs::rename(&tmp, &manifest_path).map_err(|e| format!("storage_unwritable manifest: {e}"))?;
    Ok(pkg_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_sentinel_v1_and_invalid_op_id() {
        let mut src = build_scape_source_snapshot(
            "https://docs.example.com/guide",
            "Guide",
            "Author",
            "Important quote",
            "Full guide body",
            "url",
            "https://docs.example.com/guide",
        )
        .unwrap();
        assert_eq!(src.book_id, "book:docs.example.com");
        assert_eq!(src.source_hash.len(), 64);
        assert!(validate_frozen_source(&src).is_ok());
        src.source_hash = "v1".into();
        assert!(validate_frozen_source(&src).is_err());
        assert!(validate_operation_id("valid-op_1.2:3").is_ok());
        assert!(validate_operation_id("bad op/with space").is_err());
    }
}
