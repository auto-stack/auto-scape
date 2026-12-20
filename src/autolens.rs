//! AutoLens Region & Structured Context Capture (PLAN-044, Design 35).
//!
//! Aligns with `auto-notes/docs/specs/notes/entry-and-knowledge-adapters.md` (`producer="lens"`):
//! - Deterministic structured extraction of headings, links, fenced code blocks, keywords & summary.
//! - Region snapshot SVG rendering under `<storage_dir>/lens/<capture_id>.svg` with real SHA-256 `source_hash`.
//! - Honest capability reporting (`live_ocr: false` when no external OCR/vision endpoint is configured).

use crate::page_memory::tokenize_multilingual;
use crate::web_clipper::{sha256_hex, validate_frozen_source, NotesFpSourceSnapshot, NotesSourceLocator};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LensRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub coord_system: String,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub dpr: f64,
}

impl Default for LensRegion {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 640.0,
            height: 360.0,
            coord_system: "css_px".into(),
            viewport_width: 1280,
            viewport_height: 800,
            dpr: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LensCapabilityReport {
    pub region_capture: bool,
    pub structured_dom_extract: bool,
    pub notes_featurepack_sync: bool,
    pub hybrid_memory_index: bool,
    pub live_ocr: bool,
    pub ocr_note: String,
}

impl Default for LensCapabilityReport {
    fn default() -> Self {
        Self {
            region_capture: true,
            structured_dom_extract: true,
            notes_featurepack_sync: true,
            hybrid_memory_index: true,
            live_ocr: false,
            ocr_note: "offline mode: live OCR/vision endpoint not configured; structured text extraction only".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LensContextSnapshot {
    pub capture_id: String,
    pub url: String,
    pub title: String,
    pub source_hash: String,
    pub captured_at_ms: u64,
    pub headings: Vec<(u8, String)>,
    pub links: Vec<(String, String)>,
    pub code_blocks: Vec<(String, String)>,
    pub keywords: Vec<String>,
    pub summary: String,
    pub region: Option<LensRegion>,
    pub artifact_path: Option<PathBuf>,
    pub capabilities: LensCapabilityReport,
}

pub fn extract_lens_context(url: &str, title: &str, body: &str) -> LensContextSnapshot {
    let mut headings = Vec::new();
    let mut links = Vec::new();
    let mut code_blocks = Vec::new();
    let mut in_fence = false;
    let mut fence_lang = String::new();
    let mut fence_buf = Vec::new();
    let mut plain_lines = Vec::new();

    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if !in_fence {
                in_fence = true;
                fence_lang = rest.trim().to_string();
                fence_buf.clear();
            } else {
                in_fence = false;
                code_blocks.push((std::mem::take(&mut fence_lang), fence_buf.join("\n")));
                fence_buf.clear();
            }
            continue;
        }
        if in_fence {
            fence_buf.push(line.to_string());
            continue;
        }
        if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|&c| c == '#').count().min(6) as u8;
            let text = trimmed[level as usize..].trim();
            if !text.is_empty() {
                headings.push((level, text.to_string()));
                plain_lines.push(text.to_string());
                continue;
            }
        }
        // Extract markdown links `[label](target)`.
        let mut cursor = trimmed;
        while let Some(open) = cursor.find('[') {
            let after_open = &cursor[open + 1..];
            let Some(mid) = after_open.find("](") else {
                break;
            };
            let label = &after_open[..mid];
            let after_mid = &after_open[mid + 2..];
            let Some(close) = after_mid.find(')') else {
                break;
            };
            let target = &after_mid[..close];
            if !label.is_empty() && !target.is_empty() {
                links.push((label.to_string(), target.to_string()));
            }
            cursor = &after_mid[close + 1..];
        }
        if !trimmed.is_empty() {
            plain_lines.push(trimmed.to_string());
        }
    }

    // Extract top bilingual keywords by term frequency (skip single CJK/short noise where better terms exist).
    let mut freq: BTreeMap<String, usize> = BTreeMap::new();
    for tok in tokenize_multilingual(&format!("{title} {}", plain_lines.join(" "))) {
        if tok.chars().count() >= 2 {
            *freq.entry(tok).or_insert(0) += 1;
        }
    }
    let mut kw_pairs: Vec<(String, usize)> = freq.into_iter().collect();
    kw_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let keywords: Vec<String> = kw_pairs.into_iter().take(10).map(|(k, _)| k).collect();

    let summary_raw = plain_lines.join(" ");
    let summary: String = summary_raw.chars().take(240).collect();
    let ts = now_ms();
    let source_hash = sha256_hex(body.as_bytes());
    let capture_id = format!("lens-{ts}-{}", &source_hash[..8]);

    LensContextSnapshot {
        capture_id,
        url: url.to_string(),
        title: if title.trim().is_empty() { url.to_string() } else { title.trim().to_string() },
        source_hash,
        captured_at_ms: ts,
        headings,
        links,
        code_blocks,
        keywords,
        summary,
        region: None,
        artifact_path: None,
        capabilities: LensCapabilityReport::default(),
    }
}

pub fn capture_lens_region(
    storage_dir: &Path,
    url: &str,
    title: &str,
    body: &str,
    region: LensRegion,
    note: &str,
) -> Result<LensContextSnapshot, String> {
    if region.width <= 0.0 || region.height <= 0.0 {
        return Err("lens region width and height must be positive".into());
    }
    let mut snap = extract_lens_context(url, title, body);
    let lens_dir = storage_dir.join("lens");
    fs::create_dir_all(&lens_dir).map_err(|e| format!("create lens dir: {e}"))?;
    let svg_path = lens_dir.join(format!("{}.svg", snap.capture_id));

    let w = region.width.round().max(120.0) as i32;
    let h = region.height.round().max(80.0) as i32;
    let esc_title = xml_escape(&snap.title);
    let esc_url = xml_escape(&snap.url);
    let esc_note = xml_escape(note);
    let esc_sum = xml_escape(&snap.summary);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
  <rect x="0" y="0" width="{w}" height="{h}" rx="8" fill="#0f172a" stroke="#38bdf8" stroke-width="2"/>
  <rect x="12" y="12" width="{inner_w}" height="32" rx="4" fill="#1e293b"/>
  <text x="22" y="33" font-family="sans-serif" font-size="14" font-weight="bold" fill="#f8fafc">AutoLens: {esc_title}</text>
  <text x="16" y="64" font-family="monospace" font-size="11" fill="#94a3b8">{esc_url} · region ({x:.0},{y:.0},{rw:.0}x{rh:.0} {cs})</text>
  <text x="16" y="92" font-family="sans-serif" font-size="12" fill="#e2e8f0">{esc_sum}</text>
  <text x="16" y="{note_y}" font-family="sans-serif" font-size="11" fill="#fbbf24">{esc_note}</text>
</svg>"##,
        inner_w = (w - 24).max(80),
        x = region.x,
        y = region.y,
        rw = region.width,
        rh = region.height,
        cs = xml_escape(&region.coord_system),
        note_y = (h - 18).max(110),
    );
    fs::write(&svg_path, svg.as_bytes()).map_err(|e| format!("write lens svg: {e}"))?;
    snap.region = Some(region);
    snap.artifact_path = Some(svg_path);
    Ok(snap)
}

/// Builds a `notes.fpack/1`-compliant `producer="lens"` capture payload:
/// `(source_snapshot, attachment_path, attachment_name)`.
pub fn build_lens_notes_payload(
    snap: &LensContextSnapshot,
    note_text: &str,
) -> Result<(NotesFpSourceSnapshot, String, String), String> {
    let region = snap
        .region
        .as_ref()
        .ok_or_else(|| "lens snapshot missing region".to_string())?;
    let artifact = snap
        .artifact_path
        .as_ref()
        .ok_or_else(|| "lens snapshot missing artifact_path".to_string())?;
    let region_json = serde_json::to_string(region).map_err(|e| e.to_string())?;
    let quote_src = if note_text.trim().is_empty() {
        snap.summary.as_str()
    } else {
        note_text.trim()
    };
    let quote: String = if quote_src.trim().is_empty() {
        snap.title.chars().take(256).collect()
    } else {
        quote_src.chars().take(256).collect()
    };
    let host = crate::ai_guardrails::extract_host(&snap.url);
    let book_id: String = format!("book:{}", if host.is_empty() { "lens" } else { host.as_str() })
        .chars()
        .take(128)
        .collect();
    let src = NotesFpSourceSnapshot {
        book_id,
        source_hash: snap.source_hash.clone(),
        title: snap.title.chars().take(256).collect(),
        author: "autolens".into(),
        quote,
        chapter: None,
        locator: NotesSourceLocator {
            kind: "region".into(),
            value: region_json.chars().take(1024).collect(),
            v: Some(1),
        },
    };
    validate_frozen_source(&src)?;
    let attach_path = artifact.to_string_lossy().to_string();
    let attach_name = artifact
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{}.svg", snap.capture_id));
    Ok((src, attach_path, attach_name))
}
