#![cfg(windows)]

use auto_scape::browser_migration::{
    detect_installed_browsers_in, import_passwords_csv_to_vault, parse_history_json,
    parse_search_engines_json,
};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::credential_vault::CredentialVault;
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p037_v01_v02_v03_detect_bookmarks_csv_vault_and_json_helpers() {
    let dir = TempDir::new().unwrap();
    let local = dir.path().join("Local");
    let roaming = dir.path().join("Roaming");

    let chrome_def = local.join("Google/Chrome/User Data/Default");
    let edge_p1 = local.join("Microsoft/Edge/User Data/Profile 1");
    let ff_prof = roaming.join("Mozilla/Firefox/Profiles/abc.default-release");
    fs::create_dir_all(&chrome_def).unwrap();
    fs::create_dir_all(&edge_p1).unwrap();
    fs::create_dir_all(&ff_prof).unwrap();
    fs::write(chrome_def.join("Bookmarks"), "{}").unwrap();
    fs::write(edge_p1.join("History"), "").unwrap();
    fs::write(ff_prof.join("places.sqlite"), "").unwrap();

    let found = detect_installed_browsers_in(&local, &roaming);
    assert_eq!(found.len(), 3);
    assert!(found.iter().any(|p| p.browser == "Chrome" && p.has_bookmarks_json));
    assert!(found.iter().any(|p| p.browser == "Edge" && p.has_history_db));
    assert!(found.iter().any(|p| p.browser == "Firefox" && p.has_history_db));

    // CSV password import directly into encrypted CredentialVault.
    let csv = "name,url,username,password,note\r\nGitHub,https://github.com/login,alice,\"s,ec\"\"ret\",dev\r\nBad,ftp://old.example,bob,123,\r\nEmpty,https://x.example,u,,\r\n";
    let vpath = CredentialVault::vault_path(dir.path());
    let rep = import_passwords_csv_to_vault(csv, &vpath, "master-pw-123").unwrap();
    assert_eq!(rep.imported, 1);
    assert_eq!(rep.skipped_invalid_origin, 1);
    assert_eq!(rep.skipped_empty, 1);

    let vault = CredentialVault::create_or_unlock(vpath, "master-pw-123").unwrap();
    let entries = vault.autofill_for_origin("https://github.com").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].password, "s,ec\"ret");

    // Search engines & history unsafe filtering.
    let engines = parse_search_engines_json(
        r#"[{"name":"DDG","keyword":"d","url_template":"https://duckduckgo.com/?q=%s"},{"name":"Bad","keyword":"b","url_template":"javascript:void(0)"}]"#,
    )
    .unwrap();
    assert_eq!(engines.len(), 1);
    let hist = parse_history_json(
        r#"[{"title":"Rust","url":"https://www.rust-lang.org","visit_count":5},{"title":"Bad","url":"file:///c:/x","visit_count":1}]"#,
    )
    .unwrap();
    assert_eq!(hist.len(), 1);
}

#[test]
fn p037_v04_v05_host_import_idempotent_and_mcp_migration_tool() {
    let cfg = TempDir::new().unwrap();
    let bm_path = cfg.path().join("Bookmarks");
    let raw_bm = r#"{
        "roots": {
            "bookmark_bar": {
                "type": "folder",
                "name": "Bar",
                "children": [
                    {"type": "url", "name": "Example", "url": "https://example.com/"},
                    {"type": "url", "name": "Bad", "url": "data:text/html,x"}
                ]
            }
        }
    }"#;
    fs::write(&bm_path, raw_bm).unwrap();

    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    let first = host.import_chromium_bookmarks_json(&bm_path).unwrap();
    assert_eq!(first.imported, 1);
    assert_eq!(first.skipped_unsafe, 1);
    let second = host.import_chromium_bookmarks_json(&bm_path).unwrap();
    assert_eq!(second.imported, 0);
    assert_eq!(second.skipped_duplicate, 1);

    // MCP migration_import tool (no secret exposure).
    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let res = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"migration_import","arguments":{"action":"passwords_csv","master_password":"pw","raw":"name,url,username,password\nSite,https://site.example,u,TOPSECRET"}}
        }))
        .unwrap();
    let serialized = serde_json::to_string(&res).unwrap();
    assert!(!serialized.contains("TOPSECRET"));
    assert_eq!(res["result"]["structuredContent"]["imported"], 1);
    assert_eq!(res["result"]["structuredContent"]["secrets_exposed"], false);
}
