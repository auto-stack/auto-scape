//! Tier 1B page tools for AutoScape (PLAN-026):
//! - Companion bookmark folder/favicon metadata store (keeps `Bookmark` struct backward compatible)
//! - Netscape/Chrome/Edge HTML bookmark import & export
//! - HTML -> AutoDown native reader mode extraction & WebView2 JS helper
//! - Self-contained Markdown / HTML5 document export helpers
//! - Tab group model

use auto_host_runtime::state_file::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Bookmark Metadata & Folder Tree
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkEntryMeta {
    #[serde(default)]
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favicon: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BookmarkMetaStore {
    path: PathBuf,
}

impl BookmarkMetaStore {
    pub fn new(config_root: PathBuf) -> Self {
        Self {
            path: config_root.join("bookmarks-meta.json"),
        }
    }

    pub fn load(&self) -> BTreeMap<String, BookmarkEntryMeta> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return BTreeMap::new();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self, map: &BTreeMap<String, BookmarkEntryMeta>) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(map)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write(&self.path, &bytes)
    }
}

pub fn normalize_folder_path(raw: &str) -> String {
    raw.replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportBookmarkRow {
    pub title: String,
    pub address: String,
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedBookmark {
    pub title: String,
    pub address: String,
    pub folder: String,
}

pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn html_unescape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                s if s.starts_with("#x") || s.starts_with("#X") => {
                    u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32)
                }
                s if s.starts_with('#') => s[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

#[derive(Default)]
struct FolderNode {
    bookmarks: Vec<(String, String)>,
    children: BTreeMap<String, FolderNode>,
}

fn write_folder_node(node: &FolderNode, indent: usize, out: &mut String) {
    let pad = "    ".repeat(indent);
    for (title, addr) in &node.bookmarks {
        out.push_str(&format!(
            "{pad}<DT><A HREF=\"{}\">{}</A>\n",
            html_escape(addr),
            html_escape(title)
        ));
    }
    for (name, child) in &node.children {
        out.push_str(&format!(
            "{pad}<DT><H3>{}</H3>\n{pad}<DL><p>\n",
            html_escape(name)
        ));
        write_folder_node(child, indent + 1, out);
        out.push_str(&format!("{pad}</DL><p>\n"));
    }
}

pub fn export_bookmarks_netscape_html(items: &[ExportBookmarkRow]) -> String {
    let mut root = FolderNode::default();
    for item in items {
        let folder = normalize_folder_path(&item.folder);
        let mut cursor = &mut root;
        if !folder.is_empty() {
            for seg in folder.split('/') {
                cursor = cursor.children.entry(seg.to_string()).or_default();
            }
        }
        cursor
            .bookmarks
            .push((item.title.clone(), item.address.clone()));
    }
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n\
         <H1>Bookmarks</H1>\n\
         <DL><p>\n",
    );
    write_folder_node(&root, 1, &mut out);
    out.push_str("</DL><p>\n");
    out
}

fn is_unsafe_bookmark_href(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("blob:")
        || lower.starts_with("vbscript:")
}

fn extract_attr_value(tag_inner: &str, attr_name: &str) -> Option<String> {
    let lower = tag_inner.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let mut search = 0;
    while let Some(pos) = lower[search..].find(&needle) {
        let abs = search + pos;
        let boundary_ok = abs == 0
            || tag_inner.as_bytes()[abs - 1].is_ascii_whitespace();
        if !boundary_ok {
            search = abs + needle.len();
            continue;
        }
        let val_start = abs + needle.len();
        let bytes = tag_inner[val_start..].as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let first = bytes[0];
        if first == b'"' || first == b'\'' {
            let inner = &tag_inner[val_start + 1..];
            let end = inner.find(first as char)?;
            return Some(html_unescape(&inner[..end]));
        } else {
            let inner = &tag_inner[val_start..];
            let end = inner
                .find(|c: char| c.is_ascii_whitespace() || c == '>')
                .unwrap_or(inner.len());
            return Some(html_unescape(&inner[..end]));
        }
    }
    None
}

pub fn import_bookmarks_netscape_html(html: &str) -> Vec<ImportedBookmark> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut folder_stack: Vec<String> = Vec::new();
    let mut pending_folder: Option<String> = None;
    let mut pos = 0;
    let bytes = html.as_bytes();

    while pos < bytes.len() {
        let Some(lt_rel) = html[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        let Some(gt_rel) = html[lt + 1..].find('>') else {
            break;
        };
        let gt = lt + 1 + gt_rel;
        let tag_raw = html[lt + 1..gt].trim();
        let tag_lower = tag_raw.to_ascii_lowercase();
        pos = gt + 1;

        if tag_lower.starts_with("h3")
            && (tag_lower.len() == 2 || tag_raw.as_bytes()[2].is_ascii_whitespace())
        {
            if let Some(end_rel) = html[pos..].to_ascii_lowercase().find("</h3") {
                let name = html_unescape(html[pos..pos + end_rel].trim());
                let norm = normalize_folder_path(&name);
                if !norm.is_empty() {
                    pending_folder = Some(norm);
                }
                if let Some(close_gt) = html[pos + end_rel..].find('>') {
                    pos = pos + end_rel + close_gt + 1;
                }
            }
        } else if tag_lower.starts_with("dl")
            && (tag_lower.len() == 2 || tag_raw.as_bytes()[2].is_ascii_whitespace())
        {
            folder_stack.push(pending_folder.take().unwrap_or_default());
        } else if tag_lower.starts_with("/dl") {
            folder_stack.pop();
        } else if tag_lower.starts_with("a ") || tag_lower == "a" {
            let href = extract_attr_value(tag_raw, "href").unwrap_or_default();
            if let Some(end_rel) = html[pos..].to_ascii_lowercase().find("</a") {
                let title = html_unescape(html[pos..pos + end_rel].trim());
                if let Some(close_gt) = html[pos + end_rel..].find('>') {
                    pos = pos + end_rel + close_gt + 1;
                }
                let href_trimmed = href.trim();
                if href_trimmed.is_empty() || is_unsafe_bookmark_href(href_trimmed) {
                    continue;
                }
                let folder = folder_stack
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("/");
                let dedup = href_trimmed.to_ascii_lowercase();
                if seen.insert(dedup) {
                    out.push(ImportedBookmark {
                        title: if title.is_empty() {
                            href_trimmed.to_string()
                        } else {
                            title
                        },
                        address: href_trimmed.to_string(),
                        folder,
                    });
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// HTML -> AutoDown Native Reader Mode
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderArticle {
    pub title: String,
    pub source_url: String,
    pub autodown_body: String,
    pub word_count: usize,
}

fn find_tag_range_ci(html: &str, tag: &str) -> Option<(usize, usize)> {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(&open_pat) {
        let start = from + rel;
        let after = start + open_pat.len();
        let next_b = lower.as_bytes().get(after).copied().unwrap_or(b' ');
        if !matches!(next_b, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/') {
            from = after;
            continue;
        }
        let open_end = start + html[start..].find('>')? + 1;
        let close_rel = lower[open_end..].find(&close_pat)?;
        return Some((open_end, open_end + close_rel));
    }
    None
}

fn strip_comments_and_blocks(html: &str) -> String {
    // Strip HTML comments first.
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        no_comments.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    no_comments.push_str(rest);

    let mut cur = no_comments;
    for tag in [
        "script", "style", "noscript", "nav", "header", "footer", "aside", "svg",
    ] {
        loop {
            let lower = cur.to_ascii_lowercase();
            let open_pat = format!("<{tag}");
            let close_pat = format!("</{tag}>");
            let mut found = None;
            let mut from = 0;
            while let Some(rel) = lower[from..].find(&open_pat) {
                let start = from + rel;
                let after = start + open_pat.len();
                let nb = lower.as_bytes().get(after).copied().unwrap_or(b' ');
                if !matches!(nb, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/') {
                    from = after;
                    continue;
                }
                let end = if let Some(c_rel) = lower[after..].find(&close_pat) {
                    after + c_rel + close_pat.len()
                } else {
                    cur.len()
                };
                found = Some((start, end));
                break;
            }
            let Some((s, e)) = found else { break };
            cur.replace_range(s..e, "");
        }
    }
    cur
}

pub fn extract_reader_autodown(source_url: &str, raw_html: &str) -> ReaderArticle {
    let page_title = find_tag_range_ci(raw_html, "title")
        .map(|(s, e)| html_unescape(raw_html[s..e].trim()))
        .unwrap_or_default();

    let scope = find_tag_range_ci(raw_html, "article")
        .or_else(|| find_tag_range_ci(raw_html, "main"))
        .or_else(|| find_tag_range_ci(raw_html, "body"))
        .map(|(s, e)| &raw_html[s..e])
        .unwrap_or(raw_html);

    let cleaned = strip_comments_and_blocks(scope);
    let mut out = String::new();
    let mut in_pre = false;
    let mut active_href: Option<String> = None;
    let mut link_buf = String::new();
    let mut first_h1 = String::new();
    let mut capturing_h1 = false;
    let mut h1_buf = String::new();

    let mut pos = 0;
    while pos < cleaned.len() {
        let Some(lt_rel) = cleaned[pos..].find('<') else {
            let chunk = html_unescape(&cleaned[pos..]);
            push_reader_text(
                &chunk,
                in_pre,
                active_href.is_some(),
                capturing_h1,
                &mut out,
                &mut link_buf,
                &mut h1_buf,
            );
            break;
        };
        let lt = pos + lt_rel;
        if lt > pos {
            let chunk = html_unescape(&cleaned[pos..lt]);
            push_reader_text(
                &chunk,
                in_pre,
                active_href.is_some(),
                capturing_h1,
                &mut out,
                &mut link_buf,
                &mut h1_buf,
            );
        }
        let Some(gt_rel) = cleaned[lt + 1..].find('>') else {
            break;
        };
        let gt = lt + 1 + gt_rel;
        let tag_raw = cleaned[lt + 1..gt].trim();
        let tag_lower = tag_raw.to_ascii_lowercase();
        let tag_name = tag_lower
            .split_ascii_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        pos = gt + 1;

        match tag_name {
            "h1" => {
                out.push_str("\n\n# ");
                capturing_h1 = true;
                h1_buf.clear();
            }
            "h2" => out.push_str("\n\n## "),
            "h3" => out.push_str("\n\n### "),
            "h4" => out.push_str("\n\n#### "),
            "h5" => out.push_str("\n\n##### "),
            "h6" => out.push_str("\n\n###### "),
            "/h1" => {
                if first_h1.is_empty() && !h1_buf.trim().is_empty() {
                    first_h1 = h1_buf.trim().to_string();
                }
                capturing_h1 = false;
                out.push_str("\n\n");
            }
            "/h2" | "/h3" | "/h4" | "/h5" | "/h6" | "p" | "/p" | "div" | "/div" | "br" => {
                out.push_str("\n\n");
            }
            "li" => out.push_str("\n- "),
            "/li" => out.push('\n'),
            "blockquote" => out.push_str("\n\n> "),
            "/blockquote" => out.push_str("\n\n"),
            "pre" => {
                in_pre = true;
                out.push_str("\n\n```\n");
            }
            "/pre" => {
                in_pre = false;
                out.push_str("\n```\n\n");
            }
            "a" => {
                let href = extract_attr_value(tag_raw, "href").unwrap_or_default();
                if !href.is_empty() && !is_unsafe_bookmark_href(&href) {
                    active_href = Some(href);
                    link_buf.clear();
                }
            }
            "/a" => {
                if let Some(href) = active_href.take() {
                    let label = link_buf.trim();
                    if !label.is_empty() {
                        out.push_str(&format!("[{label}]({href})"));
                        if capturing_h1 {
                            h1_buf.push_str(label);
                        }
                    }
                    link_buf.clear();
                }
            }
            _ => {}
        }
    }

    let mut lines = Vec::new();
    let mut prev_blank = true;
    for raw_line in out.lines() {
        let trimmed = raw_line.trim_end();
        if trimmed.trim().is_empty() {
            if !prev_blank {
                lines.push(String::new());
                prev_blank = true;
            }
        } else {
            lines.push(trimmed.trim_start().to_string());
            prev_blank = false;
        }
    }
    let body_core = lines.join("\n").trim().to_string();
    let title = if !first_h1.is_empty() {
        first_h1
    } else if !page_title.is_empty() {
        page_title
    } else {
        source_url.to_string()
    };

    let autodown_body = if body_core.starts_with("# ") {
        format!("{body_core}\n\n> 来源: {source_url}\n")
    } else {
        format!("# {title}\n\n> 来源: {source_url}\n\n{body_core}\n")
    };
    let word_count = body_core.split_whitespace().count();
    ReaderArticle {
        title,
        source_url: source_url.to_string(),
        autodown_body,
        word_count,
    }
}

fn push_reader_text(
    chunk: &str,
    in_pre: bool,
    in_link: bool,
    capturing_h1: bool,
    out: &mut String,
    link_buf: &mut String,
    h1_buf: &mut String,
) {
    let text = if in_pre {
        chunk.to_string()
    } else {
        let mut s = String::with_capacity(chunk.len());
        let mut last_ws = false;
        for ch in chunk.chars() {
            if ch.is_whitespace() {
                if !last_ws {
                    s.push(' ');
                    last_ws = true;
                }
            } else {
                s.push(ch);
                last_ws = false;
            }
        }
        s
    };
    if in_link {
        link_buf.push_str(&text);
    } else {
        out.push_str(&text);
        if capturing_h1 {
            h1_buf.push_str(&text);
        }
    }
}

pub fn build_reader_extract_script() -> String {
    "(() => { \
        const root = document.querySelector('article, main') || document.body; \
        return { \
            title: String(document.title || ''), \
            url: String(location.href || ''), \
            html: root ? String(root.outerHTML || '') : '' \
        }; \
    })()"
    .to_string()
}

// ---------------------------------------------------------------------------
// Document Export Helpers
// ---------------------------------------------------------------------------

pub fn export_autodown_to_markdown(title: &str, source: &str, body: &str) -> String {
    let body_trimmed = body.trim();
    if body_trimmed.starts_with("# ") {
        format!("{body_trimmed}\n\n---\nSource: {source}\n")
    } else {
        format!("# {title}\n\n> Source: {source}\n\n{body_trimmed}\n")
    }
}

pub fn export_autodown_to_html(title: &str, source: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>{}</title>\n\
         <style>body{{font-family:system-ui,sans-serif;max-width:780px;margin:2rem auto;padding:0 1rem;line-height:1.6}}pre{{white-space:pre-wrap;background:#f4f4f5;padding:1rem;border-radius:8px}}small{{color:#666}}</style>\n\
         </head><body><h1>{}</h1><small>{}</small><pre>{}</pre></body></html>\n",
        html_escape(title),
        html_escape(title),
        html_escape(source),
        html_escape(body)
    )
}

pub fn sanitize_export_filename(title: &str, ext: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('_');
    let stem = if trimmed.is_empty() { "page" } else { trimmed };
    let short: String = stem.chars().take(48).collect();
    format!("{short}.{ext}")
}

pub fn write_export_file(path: &Path, bytes: &[u8]) -> std::io::Result<usize> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    atomic_write(path, bytes)?;
    Ok(bytes.len())
}

// ---------------------------------------------------------------------------
// Tab Groups
// ---------------------------------------------------------------------------

pub const TAB_GROUP_COLORS: &[&str] = &[
    "indigo", "blue", "emerald", "amber", "rose", "purple", "cyan", "slate",
];

pub fn normalize_tab_group_color(raw: &str) -> &'static str {
    let trimmed = raw.trim().to_ascii_lowercase();
    TAB_GROUP_COLORS
        .iter()
        .copied()
        .find(|c| *c == trimmed.as_str())
        .unwrap_or("indigo")
}

pub fn next_tab_group_color(index: usize) -> &'static str {
    TAB_GROUP_COLORS[index % TAB_GROUP_COLORS.len()]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub collapsed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netscape_bookmark_html_roundtrip_and_security_filter() {
        let rows = vec![
            ExportBookmarkRow {
                title: "Gallery & Docs".into(),
                address: "app://auto.gallery/".into(),
                folder: "".into(),
            },
            ExportBookmarkRow {
                title: "Rust Book".into(),
                address: "https://doc.rust-lang.org/book/".into(),
                folder: "Dev/Rust".into(),
            },
            ExportBookmarkRow {
                title: "AutoScape".into(),
                address: "https://autostack.example/".into(),
                folder: "Dev\\Rust".into(),
            },
        ];
        let mut html = export_bookmarks_netscape_html(&rows);
        html.push_str("<DT><A HREF=\"javascript:alert(1)\">Evil</A>\n");
        html.push_str("<DT><A HREF=\"https://doc.rust-lang.org/book/\">Dup</A>\n");

        let imported = import_bookmarks_netscape_html(&html);
        assert_eq!(imported.len(), 3);
        assert!(imported
            .iter()
            .any(|b| b.title == "Gallery & Docs" && b.folder.is_empty()));
        assert!(imported
            .iter()
            .any(|b| b.title == "Rust Book" && b.folder == "Dev/Rust"));
        assert!(imported
            .iter()
            .any(|b| b.title == "AutoScape" && b.folder == "Dev/Rust"));
        assert!(!imported.iter().any(|b| b.address.starts_with("javascript:")));
    }

    #[test]
    fn reader_extracts_article_and_strips_noise() {
        let html = r#"
        <html><head><title>Ignored Title</title><style>.x{color:red}</style></head>
        <body>
          <nav><a href="/home">Menu</a></nav>
          <article>
            <h1>AutoScape 原生阅读</h1>
            <script>alert('bad')</script>
            <p>First paragraph with <a href="https://example.org">link</a> &amp; 中文.</p>
            <ul><li>Item one</li><li>Item two</li></ul>
            <blockquote>Quote here</blockquote>
            <p><a href="javascript:evil()">bad link</a></p>
          </article>
          <footer>Copyright</footer>
        </body></html>"#;

        let art = extract_reader_autodown("https://example.org/post", html);
        assert_eq!(art.title, "AutoScape 原生阅读");
        assert!(art.autodown_body.contains("# AutoScape 原生阅读"));
        assert!(art.autodown_body.contains("[link](https://example.org)"));
        assert!(art.autodown_body.contains("& 中文"));
        assert!(art.autodown_body.contains("- Item one"));
        assert!(art.autodown_body.contains("> Quote here"));
        assert!(!art.autodown_body.contains("alert("));
        assert!(!art.autodown_body.contains("Copyright"));
        assert!(!art.autodown_body.contains("Menu"));
        assert!(!art.autodown_body.contains("javascript:"));
    }

    #[test]
    fn export_helpers_and_atomic_write() {
        let dir = tempfile::tempdir().unwrap();
        let md = export_autodown_to_markdown("Demo", "https://example.org", "Body text");
        assert!(md.contains("# Demo"));
        let html = export_autodown_to_html("Demo <1>", "https://example.org", "a & b");
        assert!(html.contains("Demo &lt;1&gt;"));
        assert!(html.contains("a &amp; b"));

        let out = dir.path().join("nested").join(sanitize_export_filename("a/b:c", "md"));
        let written = write_export_file(&out, md.as_bytes()).unwrap();
        assert_eq!(written, md.len());
        assert_eq!(std::fs::read_to_string(out).unwrap(), md);
    }

    #[test]
    fn tab_group_color_normalization_and_cycling() {
        assert_eq!(TAB_GROUP_COLORS.len(), 8);
        assert_eq!(normalize_tab_group_color("EMERALD"), "emerald");
        assert_eq!(normalize_tab_group_color(" rose "), "rose");
        assert_eq!(normalize_tab_group_color("unknown"), "indigo");
        assert_eq!(normalize_tab_group_color(""), "indigo");
        assert_eq!(next_tab_group_color(0), "indigo");
        assert_eq!(next_tab_group_color(1), "blue");
        assert_eq!(next_tab_group_color(8), "indigo");
    }
}
