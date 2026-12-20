//! Offline Web Clipper, Persistent Highlights & AutoNotes FeaturePack (`notes.fpack/1`) Bridge
//! (PLAN-043, Design 35).
//!
//! Strictly follows `auto-notes/docs/specs/notes/featurepack-service-and-editor.md`
//! and `entry-and-knowledge-adapters.md`:
//! - Frozen 7-key closed `source` snapshot (`book_id`, `source_hash`, `title`, `author`, `quote`, optional `chapter`, `locator`)
//! - Real SHA-256 `source_hash` (strictly rejects sentinel `"v1"`)
//! - `POST /api/entry/v1/source/capture` with ALL 7 envelope fields present
//! - `POST /api/fp/v1/capture` native FeaturePack endpoint
//! - Offline Launcher handoff (`<dir>/incoming/<op>.json`)
//! - Offline Jade snapshot bundle (`note.json`, `note.md`, `note.txt`, `source.json`, `manifest.json`)
//!
//! Zero external crate dependencies.

use crate::ai_guardrails::extract_host;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const NOTES_FP_INTERFACE: &str = "notes.fpack/1";
pub const DEFAULT_NOTES_FP_URL: &str = "http://127.0.0.1:17819";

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

fn sanitize_filename(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            _ if c.is_control() => '-',
            _ => c,
        })
        .collect()
}

// ============================================================================
// 1. Frozen `notes.fpack/1` T-06 Source Snapshot Contract
// ============================================================================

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
}

// ============================================================================
// 2. Offline Web Clipper & Highlight Store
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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedClipIndex {
    next_id: u64,
    clips: BTreeMap<String, ClipRecord>,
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
        let snap_content = format!(
            "---\nclip_id: {clip_id}\nurl: {clean_url}\ntitle: {clean_title}\nauthor: {clean_author}\nsource_hash: {source_hash}\n---\n\n# {clean_title}\n\n{effective_body}\n"
        );
        fs::write(&snap_path, snap_content.as_bytes())
            .map_err(|e| format!("write clip snapshot: {e}"))?;
        let rec = ClipRecord {
            clip_id: clip_id.clone(),
            url: clean_url.to_string(),
            domain,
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
        };
        self.clips.insert(clip_id, rec.clone());
        self.save()?;
        Ok(rec)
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
        let mut md = format!("# {}\n\nSource: {}\n\n{}\n", clip.title, clip.url, clip.markdown_body);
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
// 3. `notes.fpack/1` HTTP/1.1 Client (zero new crates)
// ============================================================================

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

    pub fn from_env() -> Self {
        let url = std::env::var("AUTOSCAPE_NOTES_FP_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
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
            .ok_or_else(|| format!("only http:// supported for local notes.fpack/1 client: `{}`", self.base_url))?;
        let (host_port, base_path) = match rest.split_once('/') {
            Some((hp, p)) => (hp, format!("/{p}")),
            None => (rest, String::new()),
        };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| format!("invalid port `{p}`"))?),
            None => (host_port.to_string(), 80),
        };
        Ok((host, port, base_path))
    }

    fn http_request(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, String), String> {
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
        let (head, resp_body) = resp
            .split_once("\r\n\r\n")
            .or_else(|| resp.split_once("\n\n"))
            .ok_or_else(|| "malformed HTTP response".to_string())?;
        let status_code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        Ok((status_code, resp_body.to_string()))
    }

    pub fn probe_health(&self) -> Result<NotesHealthReport, String> {
        let (status, body) = self.http_request("GET", "/api/health", None)?;
        if status != 200 {
            return Err(format!("notes.fpack/1 health HTTP {status}: {body}"));
        }
        let val: serde_json::Value =
            serde_json::from_str(&body).map_err(|e| format!("parse health json: {e}"))?;
        let st = val.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let iface = val.get("interface").and_then(|v| v.as_str()).unwrap_or("").to_string();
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
            return Err(format!("unknown producer `{producer}` (expected scape|lens|reader)"));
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
    let val: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("parse receipt json: {e}"))?;
    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true);
    if !ok {
        let code = val.get("err_code").and_then(|v| v.as_str()).unwrap_or("error");
        let detail = val.get("err_detail").and_then(|v| v.as_str()).unwrap_or("");
        return Err(format!("notes.fpack/1 rejected ({code}): {detail}"));
    }
    Ok(NotesSyncReceipt {
        ok: true,
        operation_id: operation_id.to_string(),
        note_id: val.get("note_id").and_then(|v| v.as_i64()),
        revision: val.get("revision").and_then(|v| v.as_i64()),
        replayed: val.get("replayed").and_then(|v| v.as_bool()).unwrap_or(false),
        endpoint: endpoint.to_string(),
        raw_json: body.to_string(),
        synced_at_ms: now_ms(),
    })
}

// ============================================================================
// 4. Offline Fallbacks: Launcher File Handoff & Jade Snapshot Bundle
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
            return Err(format!("request_conflict: export_id `{export_id}` already exists with different content"));
        }
        return Ok(pkg_dir);
    }

    fs::create_dir_all(pkg_dir.join("attachments"))
        .map_err(|e| format!("create jade export dir: {e}"))?;
    let note_md = format!("# {}\n\n{}\n", clip.title, clip.markdown_body);
    let note_json = serde_json::to_vec_pretty(clip).map_err(|e| e.to_string())?;
    let source_json = serde_json::to_vec_pretty(&source).map_err(|e| e.to_string())?;
    fs::write(pkg_dir.join("note.json"), note_json)
        .map_err(|e| format!("storage_unwritable note.json: {e}"))?;
    fs::write(pkg_dir.join("note.md"), note_md.as_bytes())
        .map_err(|e| format!("storage_unwritable note.md: {e}"))?;
    fs::write(pkg_dir.join("note.txt"), clip.markdown_body.as_bytes())
        .map_err(|e| format!("storage_unwritable note.txt: {e}"))?;
    fs::write(pkg_dir.join("source.json"), source_json)
        .map_err(|e| format!("storage_unwritable source.json: {e}"))?;

    // Write manifest.json LAST as atomic completion marker.
    let manifest = serde_json::json!({
        "export_id": export_id,
        "clip_id": clip.clip_id,
        "producer": "scape",
        "source": source,
        "attachments": [],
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
