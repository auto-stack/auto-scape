//! PLAN-079: Rich offline media rendering for AutoScape's native VM `WebDoc` view.
//!
//! Splits AutoDown bodies outside fenced code blocks so standalone image lines
//! (`![alt](src)`, `![alt](src "title")`, `![alt](<src>)`, `[![alt](src)](href)`)
//! project as real `View::Image` widgets for locally cached offline assets and
//! inline `svgdoc:` graphics, while strictly blocking path traversal, UNC paths,
//! dangerous schemes, non-image extensions, and unsolicited remote HTTP fetches.

use crate::browser_shell::WebDocPage;
use crate::web_clipper::{ClipMediaAsset, ClipMediaKind};
use auto_ui_runtime::ui::autodown_render::render_document;
use auto_ui_runtime::ui::scroll::ScrollAxes;
use auto_ui_runtime::ui::style::Style;
use auto_ui_runtime::ui::View;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

pub const WEBDOC_SCROLL_STYLE: &str = "flex-1 w-full h-full";
pub const WEBDOC_IMAGE_CARD_STYLE: &str = "w-full p-2 gap-1.5 rounded-lg border bg-card";
pub const WEBDOC_IMAGE_STYLE: &str = "w-full h-[260px] rounded object-contain";
pub const WEBDOC_THUMB_STYLE: &str = "w-[220px] h-[140px] rounded object-contain";
pub const WEBDOC_PLACEHOLDER_STYLE: &str = "w-full p-2 gap-1 rounded-lg border bg-muted";
pub const WEBDOC_VIDEO_CARD_STYLE: &str = "w-full p-2.5 gap-1 rounded-lg border bg-card";
pub const WEBDOC_OPEN_BTN_STYLE: &str =
    "h-6 px-2 rounded border bg-background text-xs hover:bg-accent";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedWebDocImage {
    pub resolved_src: String,
    pub is_local_file: bool,
    pub mime: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebDocSegment {
    AutoDown(String),
    Image {
        alt: String,
        src: String,
        title: Option<String>,
        link_href: Option<String>,
    },
}

fn is_safe_image_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn parse_image_target(inner: &str) -> Option<(String, Option<String>)> {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Inline `svgdoc:<svg ...>` payloads contain spaces inside XML attributes.
    if trimmed.to_ascii_lowercase().starts_with("svgdoc:") {
        return Some((trimmed.to_string(), None));
    }
    if let Some(rest) = trimmed.strip_prefix('<') {
        let close = rest.find('>')?;
        let src = rest[..close].trim().to_string();
        if src.is_empty() {
            return None;
        }
        let after = rest[close + 1..].trim();
        let title = if after.is_empty() {
            None
        } else if let Some(t) = after
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| after.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        {
            Some(t.to_string())
        } else {
            return None;
        };
        return Some((src, title));
    }
    // Check optional quoted title separated by whitespace.
    if let Some(ws_pos) = trimmed.find(|c: char| c.is_whitespace()) {
        let src = trimmed[..ws_pos].trim().to_string();
        let after = trimmed[ws_pos..].trim();
        if src.is_empty() {
            return None;
        }
        if let Some(t) = after
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| after.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        {
            return Some((src, Some(t.to_string())));
        }
        return None;
    }
    Some((trimmed.to_string(), None))
}

fn parse_plain_image(s: &str) -> Option<(String, String, Option<String>)> {
    let rest = s.strip_prefix("![")?;
    let mut depth = 1usize;
    let mut close_bracket = None;
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    close_bracket = Some(i);
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let cb = close_bracket?;
    let alt = rest[..cb].to_string();
    let after_bracket = rest[cb + 1..].strip_prefix('(')?;
    let close_paren = after_bracket.rfind(')')?;
    if close_paren + 1 != after_bracket.len() {
        return None;
    }
    let (src, title) = parse_image_target(&after_bracket[..close_paren])?;
    Some((alt, src, title))
}

/// Parses a trimmed standalone markdown image line:
/// - `![alt](src)`
/// - `![alt](src "title")` / `![alt](<src>)`
/// - `[![alt](src)](href)` / `[![alt](src "title")](href)`
pub fn parse_standalone_image_line(
    line: &str,
) -> Option<(String, String, Option<String>, Option<String>)> {
    let trimmed = line.trim();
    if trimmed.starts_with("![") {
        let (alt, src, title) = parse_plain_image(trimmed)?;
        return Some((alt, src, title, None));
    }
    if let Some(rest) = trimmed.strip_prefix("[![") {
        let inner_candidate = format!("![{rest}");
        // Find matching `](href)` closing the outer link.
        let split_marker = inner_candidate.rfind("](")?;
        let img_part = &inner_candidate[..split_marker];
        let href_part = inner_candidate[split_marker + 2..].strip_suffix(')')?;
        if href_part.trim().is_empty() {
            return None;
        }
        let (alt, src, title) = parse_plain_image(img_part)?;
        return Some((alt, src, title, Some(href_part.trim().to_string())));
    }
    None
}

fn parse_fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    if leading > 3 {
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

/// Splits an AutoDown document into alternating AutoDown text chunks and
/// standalone image segments while leaving fenced code blocks untouched.
pub fn split_autodown_segments(body: &str) -> Vec<WebDocSegment> {
    let mut segments = Vec::new();
    let mut buf: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;

    for line in body.lines() {
        if let Some((fchar, flen)) = fence {
            buf.push(line);
            if let Some((c, len)) = parse_fence_marker(line) {
                let after = line.trim_start().trim_start_matches(c);
                if c == fchar && len >= flen && after.trim().is_empty() {
                    fence = None;
                }
            }
            continue;
        }
        if let Some(marker) = parse_fence_marker(line) {
            fence = Some(marker);
            buf.push(line);
            continue;
        }
        if let Some((alt, src, title, link_href)) = parse_standalone_image_line(line) {
            if !buf.is_empty() {
                let chunk = buf.join("\n");
                if !chunk.trim().is_empty() {
                    segments.push(WebDocSegment::AutoDown(chunk));
                }
                buf.clear();
            }
            segments.push(WebDocSegment::Image {
                alt,
                src,
                title,
                link_href,
            });
        } else {
            buf.push(line);
        }
    }
    if !buf.is_empty() {
        let chunk = buf.join("\n");
        if !chunk.trim().is_empty() {
            segments.push(WebDocSegment::AutoDown(chunk));
        }
    }
    segments
}

fn decode_percent_spaces(raw: &str) -> String {
    raw.replace("%20", " ")
}

fn validate_contained_image_file(base_dir: &Path, candidate: &Path) -> Option<ResolvedWebDocImage> {
    let mime = is_safe_image_ext(candidate)?;
    let canon_base = std::fs::canonicalize(base_dir).ok()?;
    let canon_target = std::fs::canonicalize(candidate).ok()?;
    if !canon_target.starts_with(&canon_base) {
        return None;
    }
    let meta = std::fs::metadata(&canon_target).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(ResolvedWebDocImage {
        resolved_src: canon_target.to_string_lossy().to_string(),
        is_local_file: true,
        mime: mime.to_string(),
        bytes: meta.len(),
    })
}

/// Resolves an image source strictly for offline VM rendering:
/// - `svgdoc:` inline SVGs pass through.
/// - Matching cached `ClipMediaAsset` images resolve to their verified local file.
/// - Uncached `http://` / `https://` URLs return `None` (no remote fetches).
/// - `file://` URLs and relative paths are strictly confined inside `base_dir`
///   and restricted to safe image extensions.
pub fn resolve_webdoc_image_src(
    raw_src: &str,
    base_dir: Option<&Path>,
    media_assets: &[ClipMediaAsset],
) -> Option<ResolvedWebDocImage> {
    let trimmed = raw_src.trim();
    let unbracketed = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed)
        .trim();
    if unbracketed.is_empty() {
        return None;
    }
    let lower = unbracketed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("data:text/html")
        || unbracketed.starts_with("\\\\")
        || unbracketed.starts_with("//")
    {
        return None;
    }
    if lower.starts_with("svgdoc:") {
        return Some(ResolvedWebDocImage {
            resolved_src: unbracketed.to_string(),
            is_local_file: false,
            mime: "image/svg+xml".to_string(),
            bytes: unbracketed.len() as u64,
        });
    }

    // 1. Prefer explicitly cached clip media assets.
    let norm_rel = unbracketed.replace('\\', "/");
    let stripped_dot = norm_rel.strip_prefix("./").unwrap_or(&norm_rel);
    let candidate_fname = stripped_dot
        .strip_prefix("assets/")
        .unwrap_or(stripped_dot);
    for asset in media_assets {
        if asset.kind != ClipMediaKind::Image {
            continue;
        }
        let local_path = Path::new(&asset.local_path);
        let asset_fname = local_path.file_name().and_then(|n| n.to_str());
        let matches_url = asset.original_url == unbracketed;
        let matches_local = asset_fname.is_some_and(|fn_str| {
            fn_str == candidate_fname && !candidate_fname.contains('/')
        });
        if (matches_url || matches_local)
            && local_path.is_file()
            && is_safe_image_ext(local_path).is_some()
        {
            return Some(ResolvedWebDocImage {
                resolved_src: asset.local_path.clone(),
                is_local_file: true,
                mime: asset.mime.clone(),
                bytes: asset.bytes,
            });
        }
    }

    // 2. Reject uncached remote HTTP/HTTPS images (strict offline isolation).
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return None;
    }

    // 3. Handle file:// URLs strictly confined within base_dir.
    if lower.starts_with("file://") {
        let dir = base_dir?;
        let raw_path = if let Some(rest) = unbracketed.strip_prefix("file:///") {
            let decoded = decode_percent_spaces(rest);
            // Windows drive path `C:/...` vs POSIX `/...`.
            if decoded.len() >= 2 && decoded.as_bytes()[1] == b':' {
                PathBuf::from(decoded)
            } else {
                PathBuf::from(format!("/{decoded}"))
            }
        } else if let Some(rest) = unbracketed.strip_prefix("file://") {
            PathBuf::from(decode_percent_spaces(rest))
        } else {
            return None;
        };
        return validate_contained_image_file(dir, &raw_path);
    }

    // 4. Reject other unknown URI schemes (allow Windows drive letter only via file://).
    if let Some((scheme, _)) = unbracketed.split_once(':') {
        if !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
            return None;
        }
    }

    // 5. Handle relative local paths strictly confined within base_dir.
    let dir = base_dir?;
    let rel_path = Path::new(stripped_dot);
    for comp in rel_path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    let joined = dir.join(rel_path);
    validate_contained_image_file(dir, &joined)
}

pub fn format_media_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Renders a `WebDocPage` as a vertically scrollable native VM view with real
/// `View::Image` widgets for offline cached images and attachment cards for
/// offline videos and unreferenced cached images.
pub fn render_webdoc_view<M: Clone + std::fmt::Debug + 'static>(
    web: &WebDocPage,
    on_open_url: Option<&dyn Fn(String) -> M>,
) -> View<M> {
    let mut inner = View::col().spacing(8).padding(12);
    inner = inner
        .child(View::text_styled(
            format!("{} — {}（release {}）", web.title, web.address, web.release),
            "text-sm font-medium",
        ))
        .child(View::text_styled(
            format!("sha256 {}", web.sha256_hex),
            "text-xs text-muted-foreground",
        ));

    let mut rendered_local_paths: HashSet<String> = HashSet::new();

    for seg in split_autodown_segments(&web.body) {
        match seg {
            WebDocSegment::AutoDown(chunk) => {
                inner = inner.child(render_document::<M>(&chunk, true));
            }
            WebDocSegment::Image {
                alt,
                src,
                title,
                link_href,
            } => {
                let label = if !alt.trim().is_empty() {
                    alt.trim()
                } else if let Some(t) = title.as_deref().filter(|s| !s.trim().is_empty()) {
                    t.trim()
                } else {
                    "图片"
                };
                if let Some(resolved) =
                    resolve_webdoc_image_src(&src, web.base_dir.as_deref(), &web.media_assets)
                {
                    if resolved.is_local_file {
                        rendered_local_paths.insert(resolved.resolved_src.clone());
                        if let Ok(canon) = std::fs::canonicalize(&resolved.resolved_src) {
                            rendered_local_paths.insert(canon.to_string_lossy().to_string());
                        }
                    }
                    let badge = if resolved.is_local_file {
                        format!(
                            "离线图片 · {} · {}",
                            resolved.mime,
                            format_media_size(resolved.bytes)
                        )
                    } else {
                        "内联 SVG".to_string()
                    };
                    let mut card = View::col().with_style(
                        Style::parse(WEBDOC_IMAGE_CARD_STYLE).expect("valid image card style"),
                    );
                    card = card.child(View::Image {
                        src: resolved.resolved_src,
                        style: Style::parse(WEBDOC_IMAGE_STYLE).ok(),
                    });
                    card = card.child(View::text_styled(
                        format!("{label} — {badge}"),
                        "text-xs text-muted-foreground",
                    ));
                    if let (Some(href), Some(cb)) = (link_href.as_deref(), on_open_url) {
                        if is_http_url(href) {
                            card = card.child(View::button_styled(
                                "打开图片链接",
                                cb(href.to_string()),
                                WEBDOC_OPEN_BTN_STYLE,
                            ));
                        }
                    }
                    inner = inner.child(card.build());
                } else {
                    let mut card = View::col().with_style(
                        Style::parse(WEBDOC_PLACEHOLDER_STYLE).expect("valid placeholder style"),
                    );
                    card = card.child(View::text_styled(
                        format!("🖼 {label}（未离线缓存）"),
                        "text-xs font-medium text-foreground",
                    ));
                    card = card.child(View::text_styled(src.clone(), "text-xs text-muted-foreground"));
                    let open_target = link_href
                        .as_deref()
                        .filter(|u| is_http_url(u))
                        .or_else(|| is_http_url(&src).then_some(src.as_str()));
                    if let (Some(url), Some(cb)) = (open_target, on_open_url) {
                        card = card.child(View::button_styled(
                            "打开原链接",
                            cb(url.to_string()),
                            WEBDOC_OPEN_BTN_STYLE,
                        ));
                    }
                    inner = inner.child(card.build());
                }
            }
        }
    }

    // Offline Media Attachments Footer (videos + unreferenced cached images).
    let mut footer_items: Vec<View<M>> = Vec::new();
    for asset in &web.media_assets {
        match asset.kind {
            ClipMediaKind::Video => {
                let caption = if !asset.caption.trim().is_empty() {
                    asset.caption.trim().to_string()
                } else {
                    Path::new(&asset.local_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("video")
                        .to_string()
                };
                let mut card = View::col().with_style(
                    Style::parse(WEBDOC_VIDEO_CARD_STYLE).expect("valid video card style"),
                );
                card = card.child(View::text_styled(
                    format!("🎬 {caption}"),
                    "text-xs font-medium text-foreground",
                ));
                card = card.child(View::text_styled(
                    format!(
                        "{} · {} · {}",
                        asset.mime,
                        format_media_size(asset.bytes),
                        asset.local_path
                    ),
                    "text-xs text-muted-foreground",
                ));
                if is_http_url(&asset.original_url) {
                    if let Some(cb) = on_open_url {
                        card = card.child(View::button_styled(
                            "打开原视频链接",
                            cb(asset.original_url.clone()),
                            WEBDOC_OPEN_BTN_STYLE,
                        ));
                    }
                }
                footer_items.push(card.build());
            }
            ClipMediaKind::Image => {
                let lp = Path::new(&asset.local_path);
                let canon_str = std::fs::canonicalize(lp)
                    .ok()
                    .map(|p| p.to_string_lossy().to_string());
                let already_rendered = rendered_local_paths.contains(&asset.local_path)
                    || canon_str
                        .as_deref()
                        .is_some_and(|c| rendered_local_paths.contains(c));
                if !already_rendered && lp.is_file() && is_safe_image_ext(lp).is_some() {
                    let caption = if !asset.caption.trim().is_empty() {
                        asset.caption.trim().to_string()
                    } else {
                        lp.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image")
                            .to_string()
                    };
                    let mut card = View::col().with_style(
                        Style::parse(WEBDOC_IMAGE_CARD_STYLE).expect("valid image card style"),
                    );
                    card = card.child(View::Image {
                        src: asset.local_path.clone(),
                        style: Style::parse(WEBDOC_THUMB_STYLE).ok(),
                    });
                    card = card.child(View::text_styled(
                        format!(
                            "{caption} — 离线图片 · {} · {}",
                            asset.mime,
                            format_media_size(asset.bytes)
                        ),
                        "text-xs text-muted-foreground",
                    ));
                    footer_items.push(card.build());
                }
            }
        }
    }

    if !footer_items.is_empty() {
        inner = inner.child(View::text_styled(
            "离线媒体附件",
            "text-sm font-semibold text-foreground",
        ));
        for item in footer_items {
            inner = inner.child(item);
        }
    }

    View::scrollable(inner.build())
        .axes(ScrollAxes::Y)
        .with_style(Style::parse(WEBDOC_SCROLL_STYLE).expect("valid scroll style"))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_standalone_images_and_reject_prose() {
        assert_eq!(
            parse_standalone_image_line("![logo](assets/01.png)"),
            Some(("logo".into(), "assets/01.png".into(), None, None))
        );
        assert_eq!(
            parse_standalone_image_line(r#"![diagram](assets/d.webp "架构图")"#),
            Some((
                "diagram".into(),
                "assets/d.webp".into(),
                Some("架构图".into()),
                None
            ))
        );
        assert_eq!(
            parse_standalone_image_line("![shot](<assets/my image.png>)"),
            Some(("shot".into(), "assets/my image.png".into(), None, None))
        );
        assert_eq!(
            parse_standalone_image_line("[![badge](assets/b.png)](https://example.com/full)"),
            Some((
                "badge".into(),
                "assets/b.png".into(),
                None,
                Some("https://example.com/full".into())
            ))
        );
        assert!(parse_standalone_image_line("See ![inline](assets/a.png) here").is_none());
        assert!(parse_standalone_image_line("![trailing](assets/a.png) extra").is_none());
        assert!(parse_standalone_image_line("# Heading").is_none());
    }

    #[test]
    fn split_autodown_preserves_code_fences() {
        let doc = "# Title\n\n```md\n![in-fence](assets/fake.png)\n```\n\n~~~txt\n![tilde](assets/fake2.png)\n~~~\n\n![real](assets/real.png)\n\nEnd.";
        let segs = split_autodown_segments(doc);
        assert_eq!(segs.len(), 3);
        assert!(matches!(&segs[0], WebDocSegment::AutoDown(t) if t.contains("![in-fence]") && t.contains("![tilde]")));
        assert!(matches!(&segs[1], WebDocSegment::Image { alt, src, .. } if alt == "real" && src == "assets/real.png"));
        assert!(matches!(&segs[2], WebDocSegment::AutoDown(t) if t.trim() == "End."));
    }

    #[test]
    fn resolve_image_src_enforces_offline_and_containment_security() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("clip-1");
        let assets = base.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        let ok_png = assets.join("01.png");
        std::fs::write(&ok_png, [0x89u8, 0x50, 0x4E, 0x47]).unwrap();
        let secret = tmp.path().join("secret.png");
        std::fs::write(&secret, [0x89u8, 0x50, 0x4E, 0x47]).unwrap();
        let bad_txt = assets.join("note.txt");
        std::fs::write(&bad_txt, b"hello").unwrap();

        let r = resolve_webdoc_image_src("assets/01.png", Some(&base), &[]).expect("safe relative");
        assert!(r.is_local_file);
        assert_eq!(r.mime, "image/png");

        let svg = resolve_webdoc_image_src("svgdoc:<svg/>", None, &[]).expect("svgdoc");
        assert!(!svg.is_local_file);
        assert_eq!(svg.mime, "image/svg+xml");

        // Blocked cases.
        assert!(resolve_webdoc_image_src("../secret.png", Some(&base), &[]).is_none());
        assert!(resolve_webdoc_image_src("assets/note.txt", Some(&base), &[]).is_none());
        assert!(resolve_webdoc_image_src(r"\\server\share\a.png", Some(&base), &[]).is_none());
        assert!(resolve_webdoc_image_src("javascript:alert(1)", Some(&base), &[]).is_none());
        assert!(resolve_webdoc_image_src("data:text/html,<script>", Some(&base), &[]).is_none());
        assert!(resolve_webdoc_image_src("https://example.com/a.png", Some(&base), &[]).is_none());

        // Cached remote asset resolves cleanly without network.
        let cached = vec![ClipMediaAsset {
            kind: ClipMediaKind::Image,
            original_url: "https://example.com/a.png".into(),
            local_path: ok_png.to_string_lossy().to_string(),
            mime: "image/png".into(),
            bytes: 4,
            sha256: "deadbeef".into(),
            caption: "A".into(),
        }];
        let r2 = resolve_webdoc_image_src("https://example.com/a.png", Some(&base), &cached)
            .expect("cached asset");
        assert_eq!(r2.resolved_src, ok_png.to_string_lossy().to_string());
    }

    #[test]
    fn style_constants_have_zero_unmapped_tokens() {
        for (name, s) in [
            ("WEBDOC_SCROLL_STYLE", WEBDOC_SCROLL_STYLE),
            ("WEBDOC_IMAGE_CARD_STYLE", WEBDOC_IMAGE_CARD_STYLE),
            ("WEBDOC_IMAGE_STYLE", WEBDOC_IMAGE_STYLE),
            ("WEBDOC_THUMB_STYLE", WEBDOC_THUMB_STYLE),
            ("WEBDOC_PLACEHOLDER_STYLE", WEBDOC_PLACEHOLDER_STYLE),
            ("WEBDOC_VIDEO_CARD_STYLE", WEBDOC_VIDEO_CARD_STYLE),
            ("WEBDOC_OPEN_BTN_STYLE", WEBDOC_OPEN_BTN_STYLE),
        ] {
            let (_, unmapped) = Style::parse_reported(s);
            assert!(
                unmapped.is_empty(),
                "{name} has unmapped tokens {unmapped:?}: {s}"
            );
        }
    }
}
