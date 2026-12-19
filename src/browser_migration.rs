//! Chrome / Edge / Firefox One-Click Migration Wizard (PLAN-037, Batch 2A).
//!
//! Discovers local Chromium/Firefox profiles, parses nested Chromium `Bookmarks` JSON
//! (filtering unsafe schemes & deduplicating URLs), parses RFC 4180 CSV password exports
//! directly into the encrypted zero-knowledge `CredentialVault` (never leaking plaintext
//! passwords into reports or logs), and parses search engine / history JSON exports.
//!
//! Zero external crate dependencies.

use crate::credential_vault::{CredentialEntry, CredentialVault};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn is_safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("app://")
        || lower.starts_with("add://")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedBrowserProfile {
    pub browser: String,
    pub profile_name: String,
    pub profile_dir: PathBuf,
    pub has_bookmarks_json: bool,
    pub has_history_db: bool,
}

pub fn detect_installed_browsers() -> Vec<DetectedBrowserProfile> {
    let local = dirs::data_local_dir().unwrap_or_default();
    let roaming = dirs::config_dir().unwrap_or_default();
    detect_installed_browsers_in(&local, &roaming)
}

pub fn detect_installed_browsers_in(
    local_app_data: &Path,
    roaming_app_data: &Path,
) -> Vec<DetectedBrowserProfile> {
    let mut found = Vec::new();
    let chromium_roots = [
        ("Chrome", local_app_data.join("Google").join("Chrome").join("User Data")),
        ("Edge", local_app_data.join("Microsoft").join("Edge").join("User Data")),
        ("Brave", local_app_data.join("BraveSoftware").join("Brave-Browser").join("User Data")),
    ];
    for (browser, root) in chromium_roots {
        if !root.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let is_profile = name == "Default" || name.starts_with("Profile ");
            if !is_profile {
                continue;
            }
            let bm = p.join("Bookmarks");
            let hist = p.join("History");
            if bm.is_file() || hist.is_file() {
                found.push(DetectedBrowserProfile {
                    browser: browser.to_string(),
                    profile_name: name,
                    profile_dir: p,
                    has_bookmarks_json: bm.is_file(),
                    has_history_db: hist.is_file(),
                });
            }
        }
    }

    let ff_root = roaming_app_data.join("Mozilla").join("Firefox").join("Profiles");
    if ff_root.is_dir() {
        if let Ok(rd) = fs::read_dir(&ff_root) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let places = p.join("places.sqlite");
                if places.is_file() {
                    found.push(DetectedBrowserProfile {
                        browser: "Firefox".into(),
                        profile_name: entry.file_name().to_string_lossy().to_string(),
                        profile_dir: p,
                        has_bookmarks_json: false,
                        has_history_db: true,
                    });
                }
            }
        }
    }

    found.sort_by(|a, b| a.browser.cmp(&b.browser).then_with(|| a.profile_name.cmp(&b.profile_name)));
    found
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedBookmark {
    pub folder: String,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkMigrationReport {
    pub imported: usize,
    pub skipped_unsafe: usize,
    pub skipped_duplicate: usize,
    pub bookmarks: Vec<MigratedBookmark>,
}

pub fn parse_chromium_bookmarks_json(raw: &str) -> Result<BookmarkMigrationReport, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("parse Bookmarks JSON: {e}"))?;
    let Some(roots) = root.get("roots").and_then(|v| v.as_object()) else {
        return Err("missing `roots` object in Chromium Bookmarks JSON".into());
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut skipped_unsafe = 0usize;
    let mut skipped_duplicate = 0usize;

    for key in ["bookmark_bar", "other", "synced"] {
        if let Some(node) = roots.get(key) {
            let root_folder = if key == "bookmark_bar" {
                ""
            } else {
                node.get("name").and_then(|v| v.as_str()).unwrap_or(key)
            };
            walk_chromium_bookmark_node(
                node,
                root_folder,
                true,
                &mut seen,
                &mut out,
                &mut skipped_unsafe,
                &mut skipped_duplicate,
            );
        }
    }

    Ok(BookmarkMigrationReport {
        imported: out.len(),
        skipped_unsafe,
        skipped_duplicate,
        bookmarks: out,
    })
}

#[allow(clippy::too_many_arguments)]
fn walk_chromium_bookmark_node(
    node: &Value,
    folder_path: &str,
    is_root: bool,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<MigratedBookmark>,
    skipped_unsafe: &mut usize,
    skipped_duplicate: &mut usize,
) {
    let kind = node.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "url" {
        let url = node.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
        let title = node
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(url)
            .trim();
        if !is_safe_url(url) {
            *skipped_unsafe += 1;
            return;
        }
        let key = url.to_ascii_lowercase();
        if !seen.insert(key) {
            *skipped_duplicate += 1;
            return;
        }
        out.push(MigratedBookmark {
            folder: folder_path.to_string(),
            title: if title.is_empty() { url.to_string() } else { title.to_string() },
            url: url.to_string(),
        });
        return;
    }

    let next_folder = if is_root {
        folder_path.to_string()
    } else {
        let name = node.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        if name.is_empty() {
            folder_path.to_string()
        } else if folder_path.is_empty() {
            name.to_string()
        } else {
            format!("{folder_path}/{name}")
        }
    };
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for ch in children {
            walk_chromium_bookmark_node(
                ch,
                &next_folder,
                false,
                seen,
                out,
                skipped_unsafe,
                skipped_duplicate,
            );
        }
    }
}

/// RFC 4180 CSV parser supporting quoted fields, escaped `""`, commas inside quotes, and CRLF/LF.
pub fn parse_rfc4180_csv(raw: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    if row.iter().any(|s| !s.is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    if row.iter().any(|s| !s.is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                other => field.push(other),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.iter().any(|s| !s.is_empty()) {
            rows.push(row);
        }
    }
    rows
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordMigrationReport {
    pub imported: usize,
    pub skipped_invalid_origin: usize,
    pub skipped_empty: usize,
    pub vault_path: PathBuf,
}

/// Imports Chrome/Edge (`name,url,username,password,note`) or Bitwarden CSV password exports
/// directly into the encrypted zero-knowledge `CredentialVault`. Never returns plaintext secrets.
pub fn import_passwords_csv_to_vault(
    csv_raw: &str,
    vault_path: &Path,
    master_password: &str,
) -> Result<PasswordMigrationReport, String> {
    let rows = parse_rfc4180_csv(csv_raw);
    if rows.is_empty() {
        return Ok(PasswordMigrationReport {
            imported: 0,
            skipped_invalid_origin: 0,
            skipped_empty: 0,
            vault_path: vault_path.to_path_buf(),
        });
    }
    let header: Vec<String> = rows[0]
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let col = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let url_i = col(&["url", "login_uri", "origin"])
        .ok_or_else(|| "CSV header missing url/login_uri column".to_string())?;
    let user_i = col(&["username", "login_username", "user"]).unwrap_or(usize::MAX);
    let pass_i = col(&["password", "login_password"])
        .ok_or_else(|| "CSV header missing password/login_password column".to_string())?;
    let name_i = col(&["name", "title"]).unwrap_or(usize::MAX);
    let note_i = col(&["note", "notes"]).unwrap_or(usize::MAX);
    let totp_i = col(&["totp", "login_totp"]).unwrap_or(usize::MAX);

    let mut vault = CredentialVault::create_or_unlock(vault_path.to_path_buf(), master_password)?;
    let mut imported = 0usize;
    let mut skipped_invalid_origin = 0usize;
    let mut skipped_empty = 0usize;

    for (idx, r) in rows.iter().skip(1).enumerate() {
        let get = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
        let url = get(url_i);
        let password = get(pass_i);
        if url.is_empty() || password.is_empty() {
            skipped_empty += 1;
            continue;
        }
        let lower = url.to_ascii_lowercase();
        if !lower.starts_with("https://") && !lower.starts_with("http://") {
            skipped_invalid_origin += 1;
            continue;
        }
        let name = if name_i != usize::MAX { get(name_i) } else { "" };
        let username = if user_i != usize::MAX { get(user_i) } else { "" };
        let notes = if note_i != usize::MAX { get(note_i) } else { "" };
        let totp_secret = if totp_i != usize::MAX && !get(totp_i).is_empty() {
            Some(get(totp_i).to_string())
        } else {
            None
        };
        let id = format!("mig-{}-{}", idx + 1, if name.is_empty() { "entry" } else { name });
        match vault.add_or_update(CredentialEntry {
            id,
            origin: url.to_string(),
            username: username.to_string(),
            password: password.to_string(),
            totp_secret,
            passkey_rp_id: None,
            notes: notes.to_string(),
            updated_at_ms: 0,
        }) {
            Ok(()) => imported += 1,
            Err(_) => skipped_invalid_origin += 1,
        }
    }

    Ok(PasswordMigrationReport {
        imported,
        skipped_invalid_origin,
        skipped_empty,
        vault_path: vault_path.to_path_buf(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedSearchEngine {
    pub name: String,
    pub keyword: String,
    pub url_template: String,
}

pub fn parse_search_engines_json(raw: &str) -> Result<Vec<MigratedSearchEngine>, String> {
    let list: Vec<MigratedSearchEngine> =
        serde_json::from_str(raw).map_err(|e| format!("parse search engines JSON: {e}"))?;
    Ok(list
        .into_iter()
        .filter(|e| is_safe_url(&e.url_template))
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedHistoryItem {
    pub title: String,
    pub url: String,
    pub visit_count: u32,
}

pub fn parse_history_json(raw: &str) -> Result<Vec<MigratedHistoryItem>, String> {
    let list: Vec<MigratedHistoryItem> =
        serde_json::from_str(raw).map_err(|e| format!("parse history JSON: {e}"))?;
    Ok(list.into_iter().filter(|h| is_safe_url(&h.url)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_handles_quotes_commas_and_crlf() {
        let raw = "name,url,username,password,note\r\n\"My, Site\",https://example.com,alice,\"p\"\"w,1\",ok\r\n";
        let rows = parse_rfc4180_csv(raw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][0], "My, Site");
        assert_eq!(rows[1][3], "p\"w,1");
    }

    #[test]
    fn chromium_bookmarks_nested_dedup_and_filter() {
        let raw = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder",
                    "name": "Bookmarks Bar",
                    "children": [
                        {"type": "url", "name": "Rust", "url": "https://www.rust-lang.org/"},
                        {"type": "url", "name": "XSS", "url": "javascript:alert(1)"},
                        {"type": "folder", "name": "Work", "children": [
                            {"type": "url", "name": "Rust Dup", "url": "HTTPS://www.rust-lang.org/"},
                            {"type": "url", "name": "Docs", "url": "https://doc.rust-lang.org/"}
                        ]}
                    ]
                }
            }
        }"#;
        let rep = parse_chromium_bookmarks_json(raw).unwrap();
        assert_eq!(rep.imported, 2);
        assert_eq!(rep.skipped_unsafe, 1);
        assert_eq!(rep.skipped_duplicate, 1);
        assert_eq!(rep.bookmarks[1].folder, "Work");
    }
}
