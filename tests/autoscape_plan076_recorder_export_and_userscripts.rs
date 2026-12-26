use auto_scape::action_recorder::ActionRecorder;
use auto_scape::adp::{execute_adp_request, AdpRequest};
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::devtools_console::{
    build_userscript_wrapper_js, eval_auto_script, snippet_matches_url, strip_typescript_to_js,
    AutoPageEvalContext, ConsoleLang, ConsoleSnippetStore,
};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan076_recorder_exports_valid_typescript_and_auto_scripts_with_params() {
    let mut rec = ActionRecorder::new();
    rec.start("Docs Search");
    rec.record(
        "browser_navigate",
        "https://docs.example.com/",
        &json!({"url": "https://docs.example.com/search?q={{term}}"}),
    );
    rec.record(
        "browser_type",
        "https://docs.example.com/search",
        &json!({"selector": "input[name=q]", "text": "placeholder"}),
    );
    rec.record(
        "browser_click",
        "https://docs.example.com/search",
        &json!({"selector": "button.go"}),
    );
    rec.record("clip_save_page", "https://docs.example.com/result", &json!({}));
    rec.parameterize_field(2, "text", "term", "autodown", "Search query")
        .unwrap();

    let ts = rec.export_typescript().unwrap();
    assert!(ts.contains("interface FlowParams"));
    assert!(ts.contains("term: \"autodown\""));
    assert!(ts.contains("params.term"));
    let js = strip_typescript_to_js(&ts).unwrap();
    assert!(!js.contains("interface FlowParams"));
    assert!(!js.contains(": HTMLElement"));
    assert!(!js.contains(": HTMLInputElement"));
    assert!(js.contains("params.term"));

    let auto_src = rec.export_auto_script().unwrap();
    assert!(auto_src.contains("let p_term = \"autodown\""));
    let ctx = AutoPageEvalContext::default();
    let res = eval_auto_script(&auto_src, &ctx);
    assert!(res.ok, "auto script failed: {}", res.output);
    assert_eq!(res.output, "4");
}

#[test]
fn plan076_userscript_match_patterns_persistence_and_webview_injection() {
    assert!(snippet_matches_url("*", "https://example.com/page"));
    assert!(!snippet_matches_url("*", "app://auto.gallery/"));
    assert!(!snippet_matches_url("*", "about:blank"));
    assert!(snippet_matches_url("*.example.com", "https://example.com/"));
    assert!(snippet_matches_url("*.example.com", "https://docs.example.com/a"));
    assert!(!snippet_matches_url("*.example.com", "https://evil-example.com/a"));
    assert!(snippet_matches_url("docs.rust-lang.org", "https://DOCS.rust-lang.org/book/"));
    assert!(snippet_matches_url(
        "https://github.com/*/issues",
        "https://github.com/org/repo/issues"
    ));

    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.devtools_set_console_lang(ConsoleLang::TypeScript);
    host.devtools_set_console_input("const banner: string = 'hi'; console.log(banner);");
    host.devtools_set_snippet_match_input("*.example.com");
    let snip = host.devtools_save_snippet("Hide Banner").unwrap();
    assert!(snip.auto_run);
    assert_eq!(snip.match_pattern, "*.example.com");

    // Persistence across store reopen.
    let reopened = ConsoleSnippetStore::open(cfg.path());
    let loaded = reopened.get(&snip.id).unwrap();
    assert!(loaded.auto_run);
    assert_eq!(loaded.match_pattern, "*.example.com");
    assert_eq!(reopened.matching_userscripts("https://blog.example.com/p").len(), 1);
    assert!(reopened.matching_userscripts("https://other.org/").is_empty());

    // Host injection picks up matching userscript & skips non-matching URL.
    let tid = host.active_tab().id;
    let hit = host.inject_matching_userscripts_for_tab(tid, "https://docs.example.com/guide");
    assert_eq!(hit, vec![snip.id.clone()]);
    assert_eq!(host.last_injected_userscripts(), &[snip.id.clone()]);
    let miss = host.inject_matching_userscripts_for_tab(tid, "https://other.org/");
    assert!(miss.is_empty());

    let wrapped = build_userscript_wrapper_js(&snip.id, "console.log('hi');");
    assert!(wrapped.contains("__autoscapeUserscriptsRan"));
    assert!(wrapped.contains("try {"));
}

#[test]
fn plan076_adp_userscripts_and_mcp_recorder_export_53_tools_preserved() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let snip = host
        .devtools_save_recorded_snippet(
            "Auto Helper",
            ConsoleLang::TypeScript,
            "const v: number = 1; console.log(v);",
            "",
        )
        .unwrap();
    assert!(!snip.auto_run);

    let set_resp = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.userscripts.set_rule".into(),
            tab_id: None,
            params: json!({
                "id": snip.id,
                "match_pattern": "*.notes.example",
                "auto_run": true
            }),
        },
    );
    assert!(set_resp.ok, "set_rule failed: {}", set_resp.err);
    assert_eq!(set_resp.data["auto_run"], true);

    let for_url = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.userscripts.for_url".into(),
            tab_id: None,
            params: json!({ "url": "https://app.notes.example/home" }),
        },
    );
    assert!(for_url.ok);
    assert_eq!(for_url.data["count"], 1);

    let list_resp = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.userscripts.list".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(list_resp.ok);
    assert!(!list_resp.data["snippets"].as_array().unwrap().is_empty());

    // Exact 53-tool MCP contract preserved + recorder_control export_ts / export_auto.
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
    assert_eq!(list.len(), 53);

    sess.handle_mcp_message(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "recorder_control", "arguments": { "action": "start", "name": "McpFlow" } }
    }))
    .unwrap();
    sess.recorder.record(
        "browser_click",
        "https://mcp.example.com/",
        &json!({"selector": "#submit"}),
    );
    let ts_out = sess
        .handle_mcp_message(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {
                "name": "recorder_control",
                "arguments": {
                    "action": "export_ts",
                    "save_snippet": true,
                    "match_pattern": "*.mcp.example.com"
                }
            }
        }))
        .unwrap();
    let ts_text = ts_out["result"]["content"][0]["text"].as_str().unwrap();
    assert!(ts_text.contains("\"lang\":\"ts\"") || ts_text.contains("\"lang\": \"ts\""));
    assert!(ts_text.contains("snip-"));

    let auto_out = sess
        .handle_mcp_message(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "recorder_control", "arguments": { "action": "export_auto", "save_snippet": true } }
        }))
        .unwrap();
    let auto_text = auto_out["result"]["content"][0]["text"].as_str().unwrap();
    assert!(auto_text.contains("\"lang\":\"auto\"") || auto_text.contains("\"lang\": \"auto\""));
}

#[test]
fn plan076_at_shell_devtools_userscript_match_and_toggle_ui() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "OpenDevToolsConsole", &[])
        .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SetDevToolsConsoleLang",
        &[AceStateValue::Str("ts".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditDevToolsConsoleInput",
        &[AceStateValue::Str("console.log('userscript')".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditDevToolsSnippetMatch",
        &[AceStateValue::Str("*.demo.dev".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SaveDevToolsSnippet", &[])
        .unwrap();
    let sid = host.devtools_snippets().list().last().unwrap().id.clone();
    assert!(host.devtools_snippets().get(&sid).unwrap().auto_run);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "ToggleDevToolsSnippetAutoRun",
        &[AceStateValue::Str(sid.clone())],
    )
    .unwrap();
    assert!(!host.devtools_snippets().get(&sid).unwrap().auto_run);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "ToggleDevToolsSnippetAutoRun",
        &[AceStateValue::Str(sid.clone())],
    )
    .unwrap();
    assert!(host.devtools_snippets().get(&sid).unwrap().auto_run);
}
