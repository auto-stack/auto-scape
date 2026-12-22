use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::credential_vault::CredentialEntry;
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::hybrid_memory::HybridSearchMode;
use auto_scape::mcp_server::McpSession;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

#[test]
fn plan048_selection_actions_and_inprivate_isolation() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();

    // Normal mode: translate + clip_highlight + lens_capture persist into clipper & page_memory.
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let translated = host
        .handle_context_selection_action(
            "translate",
            "hello browser",
            "https://docs.example.test/intro",
            "Intro",
        )
        .expect("translate action");
    assert!(!translated.trim().is_empty());
    assert!(host.bilingual_status().contains("划词译文"));

    let clip_id = host
        .handle_context_selection_action(
            "clip_highlight",
            "Rust guarantees memory safety without garbage collection.",
            "https://docs.example.test/rust",
            "Rust Safety",
        )
        .expect("clip_highlight action");
    assert!(!clip_id.is_empty());
    let clips = host.clipper().list_clips(None);
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].highlights.len(), 1);

    let lens_summary = host
        .handle_context_selection_action(
            "lens_capture",
            "# AutoLens\nStructured capture of selected section for vector retrieval.",
            "https://docs.example.test/lens",
            "Lens Guide",
        )
        .expect("lens_capture action");
    assert!(lens_summary.contains("AutoLens"));
    let mem_hits = host
        .page_memory()
        .search_hybrid("Rust memory safety", None, 5, false, HybridSearchMode::Hybrid);
    assert!(!mem_hits.is_empty(), "expected clipped/highlighted doc in memory");

    // InPrivate mode: actions succeed, but page_memory stays completely empty.
    let priv_cfg = TempDir::new().unwrap();
    let mut priv_host = AutoscapeHost::with_roots(fixture, priv_cfg.path().to_path_buf())
        .with_in_private(true);
    let _ = priv_host
        .handle_context_selection_action(
            "translate",
            "secret query",
            "https://private.example.test/secret",
            "Secret",
        )
        .expect("private translate");
    let _ = priv_host
        .handle_context_selection_action(
            "lens_capture",
            "Confidential inprivate notes",
            "https://private.example.test/notes",
            "Secret Notes",
        )
        .expect("private lens");
    assert_eq!(priv_host.page_memory().doc_count(), 0);
}

#[test]
fn plan048_login_form_detection_autofill_and_at_ui() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // Unlock vault and save a credential for an exact origin.
    host.vault_unlock("MasterPass#2026!").expect("unlock vault");
    let secret_pw = "UltraSecretVaultPw#99";
    host.vault_mut()
        .add_or_update(CredentialEntry {
            id: "cred-login-test".into(),
            origin: "https://login.example.test".into(),
            username: "alice@example.test".into(),
            password: secret_pw.into(),
            totp_secret: None,
            passkey_rp_id: None,
            notes: String::new(),
            updated_at_ms: 0,
        })
        .expect("add credential");

    // Non-http(s) or zero-input probes are rejected.
    assert!(!host.on_login_form_detected("app://auto.gallery/", 1, 0));
    assert!(!host.on_login_form_detected("https://login.example.test", 0, 0));
    assert!(!host.login_prompt_visible());

    // Valid detection shows prompt with matched_count = 1.
    assert!(host.on_login_form_detected("https://login.example.test/signin", 1, 1));
    assert!(host.login_prompt_visible());
    assert_eq!(host.login_prompt_origin(), "https://login.example.test");
    assert_eq!(host.login_prompt_password_inputs(), 1);
    assert_eq!(host.login_prompt_otp_inputs(), 1);
    assert_eq!(host.login_prompt_matched_count(), 1);

    // Sync into .at runtime and test Dismiss.
    let mut rt = AutoShellRuntime::new().expect("create auto shell runtime");
    rt.sync_from_host(&host, false).expect("initial sync");
    rt.dispatch_ui_event(&mut host, false, None, "LoginPromptDismiss", &[])
        .expect("dismiss event");
    assert!(!host.login_prompt_visible());

    // Navigate active tab to matching origin, re-detect, and click LoginPromptFill.
    let _ = host.navigate("https://login.example.test/signin");
    assert!(host.on_login_form_detected("https://login.example.test/signin", 1, 0));
    rt.sync_from_host(&host, false).expect("sync visible prompt");
    rt.dispatch_ui_event(&mut host, false, None, "LoginPromptFill", &[])
        .expect("fill event");
    assert!(!host.login_prompt_visible(), "prompt should hide after action");

    // Zero plaintext leakage in vault status or audit logs.
    assert!(!host.vault_status().contains(secret_pw));
    let audit_json = serde_json::to_string(host.autofill_audit()).unwrap();
    assert!(!audit_json.contains(secret_pw));
}

#[test]
fn plan048_remote_embedding_http_and_fallback() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock embedding server");
    let addr = listener.local_addr().unwrap();
    let hit_counter = Arc::new(AtomicUsize::new(0));
    let hits_srv = hit_counter.clone();

    let server = thread::spawn(move || {
        // Serve up to 6 embedding calls cleanly.
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
            hits_srv.fetch_add(1, Ordering::SeqCst);

            let vec_json = if req.contains("quantum") || req.contains("qubit") {
                "[1.0, 0.0, 0.0, 0.0]"
            } else {
                "[0.0, 1.0, 0.0, 0.0]"
            };
            let body = format!(
                r#"{{"object":"list","data":[{{"object":"embedding","index":0,"embedding":{vec_json}}}],"model":"mock-embed-4d"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // First index a legacy 128-dim doc while no remote embedding URL is configured.
    host.page_memory_mut()
        .index_document(
            "https://legacy.example.test/doc",
            "Legacy Local Doc",
            "webview",
            "classic local semantic document",
            false,
        )
        .unwrap();
    assert_eq!(host.page_memory().last_embedding_backend(), "local_semantic_128");

    // Configure remote mock embedding URL via SettingsStore runtime wiring.
    let mut next = host.settings().clone();
    next.ai.embedding_url = format!("http://{addr}");
    next.ai.embedding_model = "mock-embed-4d".into();
    next.ai.api_key = "sk-embed-secret-value-12345".into();
    next.ai.timeout_ms = 2000;
    host.apply_and_save_settings(next).expect("save settings");

    host.page_memory_mut()
        .index_document(
            "https://quantum.example.test/paper",
            "Quantum Computing",
            "webview",
            "quantum annealing and entanglement basics",
            false,
        )
        .unwrap();
    assert_eq!(host.page_memory().last_embedding_backend(), "remote_http");

    host.page_memory_mut()
        .index_document(
            "https://cooking.example.test/pasta",
            "Pasta Recipe",
            "webview",
            "boil salted water and olive oil",
            false,
        )
        .unwrap();

    // Hybrid search mixes 4-dim remote docs and 128-dim legacy doc without crashing or mismatching.
    let results = host
        .page_memory()
        .search_hybrid("qubit", None, 5, false, HybridSearchMode::VectorOnly);
    assert!(
        results.iter().any(|h| h.url.contains("quantum.example.test")),
        "expected remote semantic vector match for qubit -> quantum doc, got: {results:?}"
    );
    assert!(hit_counter.load(Ordering::SeqCst) >= 3);

    // Unreachable endpoint falls back gracefully to local_semantic_128.
    let mut bad = host.settings().clone();
    bad.ai.embedding_url = "http://127.0.0.1:1".into();
    bad.ai.timeout_ms = 300;
    host.apply_and_save_settings(bad).expect("save unreachable settings");
    host.page_memory_mut()
        .index_document(
            "https://fallback.example.test/doc",
            "Fallback Doc",
            "webview",
            "offline graceful fallback test",
            false,
        )
        .unwrap();
    assert_eq!(host.page_memory().last_embedding_backend(), "local_semantic_128");

    drop(server);
}

#[test]
fn plan048_mcp_page_live_action_and_tool_count() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let pool = HeadlessContextPool::new(
        fixture,
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);

    let list_resp = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 51, "expected at least 51 MCP tools, got {}", tools.len());
    assert!(tools.iter().any(|t| t["name"] == "page_live_action"));

    // Configure an API key via settings_manage and confirm embedding_status never leaks it.
    let secret_key = "sk-top-secret-embed-key-987654";
    let _ = sess.handle_mcp_message(&json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"settings_manage","arguments":{
            "action":"update",
            "patch":{"embedding_url":"http://127.0.0.1:19999","embedding_model":"bge-m3","ai_api_key":secret_key}
        }}
    }));

    let emb_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"page_live_action","arguments":{"action":"embedding_status"}}
        }))
        .unwrap();
    let emb_text = emb_resp.to_string();
    assert!(!emb_text.contains(secret_key), "embedding_status leaked API key!");
    assert!(emb_text.contains("bge-m3"));

    let clip_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"page_live_action","arguments":{
                "action":"selection_clip_highlight",
                "selection_text":"Important MCP highlight quote",
                "page_url":"https://mcp.example.test/page",
                "page_title":"MCP Page"
            }}
        }))
        .unwrap();
    assert!(clip_resp["result"]["isError"] != true, "clip_highlight failed: {clip_resp}");

    let lp_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"page_live_action","arguments":{"action":"login_prompt_status"}}
        }))
        .unwrap();
    assert!(lp_resp["result"]["isError"] != true, "login_prompt_status failed: {lp_resp}");
}
