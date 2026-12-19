use auto_scape::browser_shell::resolve_fixture_root;
use auto_scape::credential_vault::{
    export_encrypted_sync_bundle, generate_strong_password, import_encrypted_sync_bundle,
    CredentialEntry, CredentialVault, PortableSyncPayload,
};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use serde_json::json;
use std::fs;
use tempfile::TempDir;

#[test]
fn p034_v02_v03_v04_vault_lifecycle_origin_isolation_and_ai_redaction() {
    let dir = TempDir::new().unwrap();
    let vpath = CredentialVault::vault_path(dir.path());
    let mut vault = CredentialVault::create_or_unlock(vpath.clone(), "correct-horse-battery").unwrap();
    assert!(vault.is_unlocked());

    vault
        .add_or_update(CredentialEntry {
            id: "gh".into(),
            origin: "https://github.com/login".into(),
            username: "alice@example.com".into(),
            password: "super-secret-password".into(),
            totp_secret: Some("JBSWY3DPEHPK3PXP".into()),
            passkey_rp_id: Some("github.com".into()),
            notes: "work".into(),
            updated_at_ms: 0,
        })
        .unwrap();

    // Strict exact-origin matching rejects subdomain spoofing and HTTP downgrade.
    assert_eq!(vault.autofill_for_origin("https://github.com/settings").unwrap().len(), 1);
    assert!(vault.autofill_for_origin("https://evil.github.com/login").unwrap().is_empty());
    assert!(vault.autofill_for_origin("http://github.com/login").unwrap().is_empty());

    // TOTP generation returns 6 digits.
    let code = vault.generate_totp("gh", 59).unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.chars().all(|c| c.is_ascii_digit()));

    // AI summary NEVER contains plaintext secrets.
    let summary = vault.redacted_summary_for_ai("https://github.com");
    let json_s = serde_json::to_string(&summary).unwrap();
    assert!(!json_s.contains("super-secret-password"));
    assert!(!json_s.contains("JBSWY3DPEHPK3PXP"));
    assert_eq!(summary.credential_count, 1);
    assert!(summary.has_totp);

    // Lock clears access and rejects operations.
    vault.lock();
    assert!(!vault.is_unlocked());
    assert!(vault.autofill_for_origin("https://github.com").is_err());

    // Wrong passphrase rejected.
    assert!(CredentialVault::create_or_unlock(vpath.clone(), "wrong-password").is_err());

    // Reopen succeeds with right passphrase.
    let v2 = CredentialVault::create_or_unlock(vpath.clone(), "correct-horse-battery").unwrap();
    assert_eq!(v2.autofill_for_origin("https://github.com").unwrap().len(), 1);

    // Tampered ciphertext rejected.
    let mut raw = fs::read_to_string(&vpath).unwrap();
    let idx = raw.find("\"ciphertext_hex\": \"").unwrap() + 19;
    let rep = if raw.as_bytes()[idx] == b'0' { "1" } else { "0" };
    raw.replace_range(idx..idx + 1, rep);
    fs::write(&vpath, raw).unwrap();
    assert!(CredentialVault::create_or_unlock(vpath, "correct-horse-battery").is_err());

    // Strong password generator sanity.
    let pw = generate_strong_password(24, b"entropy-seed");
    assert_eq!(pw.len(), 24);
}

#[test]
fn p034_v04_v05_sync_bundle_and_mcp_vault_status() {
    let dir = TempDir::new().unwrap();
    let bundle_path = dir.path().join("profile.sync.enc");
    let payload = PortableSyncPayload {
        bookmarks_json: "[]".into(),
        workspaces_json: "[]".into(),
        search_engines_json: "[]".into(),
        shield_policy_json: "{}".into(),
        exported_at_ms: 12345,
    };
    let size = export_encrypted_sync_bundle(&payload, "sync-pass", &bundle_path).unwrap();
    assert!(size > 0);
    assert_eq!(
        import_encrypted_sync_bundle(&bundle_path, "sync-pass").unwrap(),
        payload
    );
    assert!(import_encrypted_sync_bundle(&bundle_path, "bad-pass").is_err());

    // MCP vault_status exposes zero secrets.
    let cfg = TempDir::new().unwrap();
    let pool = HeadlessContextPool::new(
        resolve_fixture_root().unwrap(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let res = sess
        .handle_mcp_message(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "vault_status", "arguments": { "origin": "https://github.com" } }
        }))
        .unwrap();
    assert_eq!(res["result"]["isError"], false);
    assert_eq!(res["result"]["structuredContent"]["secrets_exposed"], false);
}
