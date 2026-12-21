use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, SHELL_ADDRESS_SETTINGS};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::settings_store::ThemeMode;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use tempfile::TempDir;

fn spawn_mock_openai_server(max_requests: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().take(max_requests).flatten() {
            let mut s = stream;
            let mut buf = vec![0u8; 16_384];
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
            let v: Value = serde_json::from_str(body).unwrap_or(json!({}));
            let sys = v["messages"][0]["content"].as_str().unwrap_or("");
            let content = if sys.contains("Translate") {
                "实时模型译文：你好世界"
            } else {
                "实时 Copilot 回复：已基于页面上下文完成总结。"
            };
            let out = json!({
                "choices": [{
                    "message": { "content": content }
                }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                out.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[test]
fn plan046_settings_persistence_live_ai_and_zero_leak() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mock_url = spawn_mock_openai_server(2);

    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.open_settings();
    assert_eq!(host.active_tab().committed_address(), Some(SHELL_ADDRESS_SETTINGS));

    // Configure settings including a mock OpenAI endpoint + secret key.
    let secret_key = "sk-TOP-SECRET-KEY-987654";
    let mut next = host.settings().clone();
    next.theme = ThemeMode::Dark;
    next.default_search_engine = "bing".into();
    next.https_only = false;
    next.vault_auto_lock_secs = 90;
    next.bilingual_target_lang = "ja".into();
    next.ai.base_url = mock_url;
    next.ai.model = "mock-gpt".into();
    next.ai.api_key = secret_key.into();
    host.apply_and_save_settings(next).unwrap();

    // Runtime subsystems updated immediately.
    assert!(host.privacy_shield().https_only == auto_scape::privacy_shield::HttpsOnlyMode::Off);
    assert_eq!(host.vault().auto_lock_timeout_secs(), 90);

    // Live mock LLM drives Copilot sidebar.
    host.edit_copilot_prompt("总结当前页面".into());
    host.submit_copilot_prompt();
    assert!(host.copilot_status().contains("LLM 在线"));
    assert!(host.copilot_response().contains("实时 Copilot 回复"));
    assert!(!host.copilot_status().contains(secret_key));
    assert!(!host.copilot_response().contains(secret_key));

    // Live mock LLM drives bilingual selection lookup.
    let tr = host.translate_selection_and_save("Hello world", false).unwrap();
    assert_eq!(tr.translated_text, "实时模型译文：你好世界");

    // Persistence across restart + redacted settings never leak key.
    host.close_all().unwrap();
    let host2 = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    assert_eq!(host2.settings().theme, ThemeMode::Dark);
    assert!(host2.privacy_shield().https_only == auto_scape::privacy_shield::HttpsOnlyMode::Off);
    let red = host2.redacted_settings();
    assert!(red.ai_api_key_configured);
    assert_eq!(red.ai_api_key_hint, "sk***");
    assert!(!format!("{red:?}").contains(secret_key));
}

#[test]
fn plan046_at_shell_settings_dispatch_and_49_mcp_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "OpenSettings", &[])
        .unwrap();
    assert!(AutoscapeHost::tab_is_settings(host.active_tab()));

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SetSettingTheme",
        &[AceStateValue::Str("dark".into())],
    )
    .unwrap();
    assert_eq!(host.settings().theme, ThemeMode::Dark);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditSettingAiUrl",
        &[AceStateValue::Str("http://127.0.0.1:18080".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditSettingAiModel",
        &[AceStateValue::Str("local-qwen".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditSettingAiKey",
        &[AceStateValue::Str("sk-shell-secret-55".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SaveSettings", &[])
        .unwrap();
    assert_eq!(host.settings().ai.base_url, "http://127.0.0.1:18080");
    assert_eq!(host.settings().ai.model, "local-qwen");
    assert!(host.redacted_settings().ai_api_key_configured);

    rt.dispatch_ui_event(&mut host, false, None, "ResetSettings", &[])
        .unwrap();
    assert_eq!(host.settings().theme, ThemeMode::System);
    assert!(!host.redacted_settings().ai_api_key_configured);

    // MCP: 49 tools + settings_manage never leaks api_key.
    let pool = HeadlessContextPool::new(
        fixture,
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let list = tools["result"]["tools"].as_array().unwrap();
    assert!(list.len() >= 49, "expected >= 49 MCP tools");

    let upd = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"settings_manage","arguments":{"action":"update","patch":{"theme":"light","ai_api_key":"sk-mcp-hidden-999"}}}
        }))
        .unwrap();
    assert_eq!(upd["result"]["isError"], false);
    let sc = &upd["result"]["structuredContent"];
    assert_eq!(sc["theme"], "light");
    assert_eq!(sc["ai_api_key_configured"], true);
    assert!(!sc.to_string().contains("mcp-hidden-999"));
}
