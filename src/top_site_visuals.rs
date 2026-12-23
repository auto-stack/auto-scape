//! Visual assets (domain label, cached screenshot thumbnails, favicons, and
//! graceful pastel SVG fallbacks) for the `about:start` Top Sites card grid.
//!
//! Cache layout under `<config_root>/site-cache/`:
//! - `thumbs/<sha256_16>.jpg` (or `.png`): compressed webpage screenshot captures
//! - `icons/<origin_sha256_16>.png`: cached site favicons

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopSiteVisuals {
    pub domain: String,
    pub preview_src: String,
    pub icon_src: String,
}

#[derive(Clone, Copy)]
struct BrandPalette {
    bg_start: &'static str,
    bg_end: &'static str,
    accent: &'static str,
    badge_text: &'static str,
}

/// Deterministic 16-hex-char SHA-256 key for a normalized URL or origin.
pub fn cache_key(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.trim().to_ascii_lowercase().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn thumbs_dir(config_root: &Path) -> PathBuf {
    config_root.join("site-cache").join("thumbs")
}

pub fn icons_dir(config_root: &Path) -> PathBuf {
    config_root.join("site-cache").join("icons")
}

/// Extracts a clean display domain (stripping scheme, `www.`, path/query/fragment).
pub fn extract_domain(address: &str) -> String {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .map(|s| format!("{s}]"))
            .unwrap_or_else(|| host_port.to_string())
    } else {
        host_port
            .split(':')
            .next()
            .unwrap_or(host_port)
            .to_string()
    };
    let lower = host.to_ascii_lowercase();
    lower
        .strip_prefix("www.")
        .unwrap_or(&lower)
        .to_string()
}

fn origin_key(address: &str) -> String {
    let domain = extract_domain(address);
    if domain.is_empty() {
        cache_key(address)
    } else {
        cache_key(&domain)
    }
}

fn monogram_for(title: &str, domain: &str) -> String {
    let src = if !domain.is_empty() { domain } else { title };
    src.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "W".to_string())
}

fn brand_palette(domain: &str, title: &str) -> BrandPalette {
    let d = domain.to_ascii_lowercase();
    if d == "zhihu.com" || d.ends_with(".zhihu.com") {
        return BrandPalette {
            bg_start: "#E0EEFF",
            bg_end: "#F2F7FF",
            accent: "#0066FF",
            badge_text: "知",
        };
    }
    if d == "github.com" || d.ends_with(".github.com") {
        return BrandPalette {
            bg_start: "#E2E8F0",
            bg_end: "#F8FAFC",
            accent: "#1F2937",
            badge_text: "G",
        };
    }
    if d == "bilibili.com" || d.ends_with(".bilibili.com") {
        return BrandPalette {
            bg_start: "#FFE4EF",
            bg_end: "#FFF5F9",
            accent: "#FB7299",
            badge_text: "B",
        };
    }
    if d == "youtube.com" || d.ends_with(".youtube.com") || d == "youtu.be" {
        return BrandPalette {
            bg_start: "#FEE2E2",
            bg_end: "#FFF5F5",
            accent: "#EF4444",
            badge_text: "▶",
        };
    }
    if d == "google.com" || d.ends_with(".google.com") {
        return BrandPalette {
            bg_start: "#E0F2FE",
            bg_end: "#F0F9FF",
            accent: "#2563EB",
            badge_text: "G",
        };
    }
    if d == "baidu.com" || d.ends_with(".baidu.com") {
        return BrandPalette {
            bg_start: "#DBEAFE",
            bg_end: "#ECFEFF",
            accent: "#2932E1",
            badge_text: "百",
        };
    }
    if d == "deepseek.com" || d.ends_with(".deepseek.com") {
        return BrandPalette {
            bg_start: "#1E293B",
            bg_end: "#312E81",
            accent: "#4F46E5",
            badge_text: "D",
        };
    }
    if d == "x.com" || d == "twitter.com" || d.ends_with(".x.com") {
        return BrandPalette {
            bg_start: "#E2E8F0",
            bg_end: "#F1F5F9",
            accent: "#0F172A",
            badge_text: "X",
        };
    }
    if d == "duckduckgo.com" || d.ends_with(".duckduckgo.com") {
        return BrandPalette {
            bg_start: "#FFEDD5",
            bg_end: "#FFF7ED",
            accent: "#DE5833",
            badge_text: "D",
        };
    }
    if d == "bing.com" || d.ends_with(".bing.com") {
        return BrandPalette {
            bg_start: "#CCFBF1",
            bg_end: "#F0FDFA",
            accent: "#0D9488",
            badge_text: "b",
        };
    }

    // Deterministic calm pastel palette for all other domains.
    const PALETTES: &[(&str, &str, &str)] = &[
        ("#E0E7FF", "#EEF2FF", "#4F46E5"),
        ("#DBEAFE", "#EFF6FF", "#2563EB"),
        ("#D1FAE5", "#ECFDF5", "#059669"),
        ("#FEF3C7", "#FFFBEB", "#D97706"),
        ("#FCE7F3", "#FDF2F8", "#DB2777"),
        ("#E0F2FE", "#F0F9FF", "#0284C7"),
        ("#EDE9FE", "#F5F3FF", "#7C3AED"),
        ("#F1F5F9", "#F8FAFC", "#334155"),
    ];
    let mut hash = 0usize;
    for b in domain.bytes().chain(title.bytes()) {
        hash = hash.wrapping_mul(31).wrapping_add(b as usize);
    }
    let (bg_start, bg_end, accent) = PALETTES[hash % PALETTES.len()];
    let _ = title;
    BrandPalette {
        bg_start,
        bg_end,
        accent,
        badge_text: "",
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn fallback_preview_svg(title: &str, domain: &str) -> String {
    let palette = brand_palette(domain, title);
    let glyph = if palette.badge_text.is_empty() {
        monogram_for(title, domain)
    } else {
        palette.badge_text.to_string()
    };
    let escaped_glyph = xml_escape(&glyph);
    let escaped_domain = xml_escape(if domain.is_empty() { "web" } else { domain });
    let is_dark_card = palette.bg_start == "#1E293B";
    let label_color = if is_dark_card { "#CBD5E1" } else { "#64748B" };
    let grad_id = format!("g_{}", cache_key(domain));
    format!(
        "svgdoc:<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 320 200\" width=\"320\" height=\"200\">\
<defs><linearGradient id=\"{grad_id}\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
<stop offset=\"0%\" stop-color=\"{}\"/><stop offset=\"100%\" stop-color=\"{}\"/>\
</linearGradient></defs>\
<rect width=\"320\" height=\"200\" fill=\"url(#{grad_id})\"/>\
<rect x=\"128\" y=\"58\" width=\"64\" height=\"64\" rx=\"16\" fill=\"{}\"/>\
<text x=\"160\" y=\"100\" text-anchor=\"middle\" font-family=\"Segoe UI, Microsoft YaHei, sans-serif\" font-size=\"30\" font-weight=\"700\" fill=\"#FFFFFF\">{escaped_glyph}</text>\
<text x=\"160\" y=\"152\" text-anchor=\"middle\" font-family=\"Segoe UI, Microsoft YaHei, sans-serif\" font-size=\"13\" fill=\"{label_color}\">{escaped_domain}</text>\
</svg>",
        palette.bg_start, palette.bg_end, palette.accent
    )
}

fn fallback_icon_svg(title: &str, domain: &str) -> String {
    let palette = brand_palette(domain, title);
    let glyph = if palette.badge_text.is_empty() {
        monogram_for(title, domain)
    } else {
        palette.badge_text.to_string()
    };
    let escaped_glyph = xml_escape(&glyph);
    format!(
        "svgdoc:<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\">\
<rect width=\"24\" height=\"24\" rx=\"6\" fill=\"{}\"/>\
<text x=\"12\" y=\"16.5\" text-anchor=\"middle\" font-family=\"Segoe UI, Microsoft YaHei, sans-serif\" font-size=\"12\" font-weight=\"700\" fill=\"#FFFFFF\">{escaped_glyph}</text>\
</svg>",
        palette.accent
    )
}

fn existing_nonempty_file(path: &Path, min_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.is_file() && meta.len() >= min_bytes {
        Some(path.to_string_lossy().to_string())
    } else {
        None
    }
}

const ICON_EXTS: &[&str] = &["png", "ico", "jpg", "webp", "gif"];
const MAX_FAVICON_BYTES: usize = 256 * 1024;

/// Detects image format from magic bytes, rejecting HTML error pages or invalid data.
pub fn detect_icon_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 4 && bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("ico");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

fn find_cached_favicon(config_root: &Path, address: &str) -> Option<String> {
    let i_dir = icons_dir(config_root);
    let icon_key = origin_key(address);
    for ext in ICON_EXTS {
        if let Some(found) = existing_nonempty_file(&i_dir.join(format!("{icon_key}.{ext}")), 16) {
            return Some(found);
        }
    }
    None
}

pub fn has_cached_favicon(config_root: &Path, address: &str) -> bool {
    find_cached_favicon(config_root, address).is_some()
}

/// Validates and atomically caches a site favicon under `<config_root>/site-cache/icons/`.
pub fn save_favicon_bytes(
    config_root: &Path,
    address: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if bytes.len() < 16 {
        return Err("favicon bytes too small".to_string());
    }
    if bytes.len() > MAX_FAVICON_BYTES {
        return Err("favicon exceeds 256 KiB limit".to_string());
    }
    let ext = detect_icon_extension(bytes)
        .ok_or_else(|| "unsupported or invalid favicon format".to_string())?;
    let path = icons_dir(config_root).join(format!("{}.{ext}", origin_key(address)));
    atomic_write_bytes(&path, bytes)?;
    Ok(path)
}

fn favicon_url_for(page_url: &str) -> Option<String> {
    let trimmed = page_url.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{authority}/favicon.ico"))
}

/// Spawns a lightweight background fetch for `<origin>/favicon.ico`, honoring the active proxy.
pub fn spawn_favicon_fetch(
    config_root: PathBuf,
    page_url: String,
    proxy_url: Option<String>,
    visual_epoch: Arc<AtomicU64>,
) {
    let Some(icon_url) = favicon_url_for(&page_url) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("autoscape-favicon".to_string())
        .spawn(move || {
            let mut builder = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::limited(4));
            if let Some(p) = proxy_url.as_deref().filter(|s| !s.trim().is_empty()) {
                if let Ok(proxy) = reqwest::Proxy::all(p) {
                    builder = builder.proxy(proxy);
                }
            }
            let Ok(client) = builder.build() else {
                return;
            };
            let Ok(resp) = client.get(&icon_url).send() else {
                return;
            };
            if !resp.status().is_success() {
                return;
            }
            let Ok(bytes) = resp.bytes() else {
                return;
            };
            if save_favicon_bytes(&config_root, &page_url, &bytes).is_ok() {
                visual_epoch.fetch_add(1, Ordering::Relaxed);
                auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
            }
        });
}

/// Resolves display domain, thumbnail `preview_src`, and favicon `icon_src` for a Top Site card.
pub fn resolve_visuals(config_root: &Path, title: &str, address: &str) -> TopSiteVisuals {
    let domain = extract_domain(address);
    let url_key = cache_key(address);
    let t_dir = thumbs_dir(config_root);
    let preview_src = existing_nonempty_file(&t_dir.join(format!("{url_key}.jpg")), 100)
        .or_else(|| existing_nonempty_file(&t_dir.join(format!("{url_key}.png")), 100))
        .or_else(|| {
            // Also match domain-level thumbnail if exact URL has not been captured yet.
            let dom_key = origin_key(address);
            existing_nonempty_file(&t_dir.join(format!("{dom_key}.jpg")), 100)
                .or_else(|| existing_nonempty_file(&t_dir.join(format!("{dom_key}.png")), 100))
        })
        .unwrap_or_else(|| fallback_preview_svg(title, &domain));

    let icon_src = find_cached_favicon(config_root, address)
        .unwrap_or_else(|| fallback_icon_svg(title, &domain));

    TopSiteVisuals {
        domain,
        preview_src,
        icon_src,
    }
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "cache path has no parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("create cache dir: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("asset"),
        std::process::id()
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("write temp cache file: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename cache file: {e}")
    })
}

/// Atomically stores a captured webpage screenshot thumbnail for both the exact
/// URL and its domain fallback key.
pub fn save_thumbnail_bytes(
    config_root: &Path,
    address: &str,
    bytes: &[u8],
    ext: &str,
) -> Result<PathBuf, String> {
    if bytes.is_empty() {
        return Err("thumbnail bytes must not be empty".to_string());
    }
    let clean_ext = match ext.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "png" => "png",
        _ => "jpg",
    };
    let dir = thumbs_dir(config_root);
    let url_path = dir.join(format!("{}.{clean_ext}", cache_key(address)));
    atomic_write_bytes(&url_path, bytes)?;
    let dom_path = dir.join(format!("{}.{clean_ext}", origin_key(address)));
    if dom_path != url_path {
        let _ = atomic_write_bytes(&dom_path, bytes);
    }
    Ok(url_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_domain_strips_scheme_www_and_path() {
        assert_eq!(extract_domain("https://www.zhihu.com/question/123?a=1"), "zhihu.com");
        assert_eq!(extract_domain("http://github.com/auto-stack/auto-scape"), "github.com");
        assert_eq!(extract_domain("https://user:pass@sub.example.com:8443/x"), "sub.example.com");
    }

    #[test]
    fn fallback_svg_escapes_xml_and_switches_to_cached_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let addr = "https://www.zhihu.com/question/1";
        let miss = resolve_visuals(dir.path(), "知乎 <问答> & 专栏", addr);
        assert_eq!(miss.domain, "zhihu.com");
        assert!(miss.preview_src.starts_with("svgdoc:<svg "));
        assert!(miss.icon_src.starts_with("svgdoc:<svg "));
        assert!(!miss.preview_src.contains("<问答>"));

        let fake_jpg = vec![0xFFu8; 256];
        let saved = save_thumbnail_bytes(dir.path(), addr, &fake_jpg, "jpg").expect("save thumb");
        assert!(saved.exists());

        let hit = resolve_visuals(dir.path(), "知乎", addr);
        assert_eq!(hit.preview_src, saved.to_string_lossy().to_string());
    }

    #[test]
    fn favicon_magic_bytes_validation_and_cache_switch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let addr = "https://github.com/auto-stack/auto-scape";

        assert_eq!(detect_icon_extension(b"\x89PNG\r\n\x1a\n0123456789"), Some("png"));
        assert_eq!(detect_icon_extension(&[0x00, 0x00, 0x01, 0x00, 1, 0, 16, 16]), Some("ico"));
        assert_eq!(detect_icon_extension(b"<html>404</html>"), None);
        assert!(save_favicon_bytes(dir.path(), addr, b"<html>not an icon</html>").is_err());

        let mut fake_png = b"\x89PNG\r\n\x1a\n".to_vec();
        fake_png.extend_from_slice(&[0u8; 32]);
        let saved = save_favicon_bytes(dir.path(), addr, &fake_png).expect("save png favicon");
        assert!(saved.exists());
        assert!(has_cached_favicon(dir.path(), addr));
        let vis = resolve_visuals(dir.path(), "GitHub", addr);
        assert_eq!(vis.icon_src, saved.to_string_lossy().to_string());
    }
}
