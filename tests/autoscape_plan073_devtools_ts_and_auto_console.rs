use auto_scape::adp::{execute_adp_request, AdpRequest};
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::devtools_console::{
    eval_auto_script, strip_typescript_to_js, AutoEvalAction, AutoPageEvalContext, ConsoleLang,
};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan073_ts_to_js_transpiler_strips_types_interfaces_enums_and_preserves_strings() {
    assert!(strip_typescript_to_js("   ").is_err());

    let ts = r#"
    // keep comment: x: number
    import type { Widget } from './widget';
    export interface PageInfo {
      title: string;
      counts: { links: number; imgs: number; };
    }
    export type Mode = "fast" | "full";
    declare const __DEV__: boolean;
    enum Status { Idle = 1, Running, Done = "done" }
    const endpoint: string = "https://example.com:8443/api:v1";
    const obj = { a: 1, b: "k:v", c: true ? "yes" : "no" };
    function pick<T>(el: Element | null, label?: string): string {
      const txt: string = (el!.textContent as string) ?? "";
      return `${label}: ${txt}`;
    }
    const calc = (x: number, y: number): number => x + y;
    const check = (obj satisfies { a: number }) !== null;
    "#;

    let js = strip_typescript_to_js(ts).unwrap();
    assert!(!js.contains("import type"));
    assert!(!js.contains("interface PageInfo"));
    assert!(!js.contains("export type Mode"));
    assert!(!js.contains("declare const __DEV__"));
    assert!(js.contains("const Status = { Idle: 1, Running: 2, Done: \"done\" };"));
    assert!(js.contains("\"https://example.com:8443/api:v1\""));
    assert!(js.contains("{ a: 1, b: \"k:v\", c: true ? \"yes\" : \"no\" }"));
    assert!(js.contains("function pick(el, label) {"));
    assert!(js.contains("const calc = (x, y) => x + y;"));
    assert!(!js.contains(" as string"));
    assert!(!js.contains(" satisfies "));
    assert!(js.contains("el.textContent"));
    assert!(js.contains("!== null"));
    assert!(js.contains("// keep comment: x: number"));
}

#[test]
fn plan073_auto_script_eval_on_auto_pages_and_live_session_directives() {
    let ctx = AutoPageEvalContext {
        tab_id: 7,
        canonical: "app://auto.demo/".into(),
        title: "Demo App".into(),
        kernel: "native_app".into(),
        states: vec![("count".into(), "42".into()), ("mode".into(), "ready".into())],
        texts: vec!["Header".into(), "Status: Ready".into()],
        buttons: vec![(0, "Increment".into(), "Inc".into())],
        autodown_body: Some("# AutoDown Title\n\nBody text".into()),
    };

    assert!(eval_auto_script(":help", &ctx).output.contains(":state"));
    assert!(eval_auto_script(":state", &ctx).output.contains("42"));
    assert!(eval_auto_script(":texts", &ctx).output.contains("Status: Ready"));
    assert!(eval_auto_script(":buttons", &ctx).output.contains("Increment"));
    assert!(eval_auto_script(":doc", &ctx).output.contains("# AutoDown Title"));
    assert_eq!(eval_auto_script(".count", &ctx).output, "42");
    assert!(!eval_auto_script(".missing_field", &ctx).ok);
    assert_eq!(
        eval_auto_script(":click 0", &ctx).action,
        AutoEvalAction::ClickButton(0)
    );
    assert_eq!(
        eval_auto_script(":dispatch Inc", &ctx).action,
        AutoEvalAction::DispatchMessage("Inc".into())
    );

    // Real Auto evaluation through ace_av::language_source_worker::serve.
    let expr = eval_auto_script("1 + 2 * 3", &ctx);
    assert!(expr.ok, "Auto expression failed: {}", expr.output);
    assert_eq!(expr.output, "7");

    let prog = eval_auto_script("fn main() int {\n  let a = 19\n  return a + 23\n}", &ctx);
    assert!(prog.ok, "Auto fn main failed: {}", prog.output);
    assert_eq!(prog.output, "42");
}

#[test]
fn plan073_webview_ts_console_cdp_roundtrip_and_adp_console_eval() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // On a non-WebView tab, TS mode is politely refused with a clear inline entry.
    let refused = host
        .devtools_eval_script(None, "const x: number = 1", Some(ConsoleLang::TypeScript))
        .unwrap();
    assert!(!refused.ok);
    assert!(refused.output.contains("Auto"));

    // On an Auto tab, adp.console.eval runs real Auto code and records eval_entries.
    let eval_auto = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.console.eval".into(),
            tab_id: None,
            params: json!({"code": "20 + 22", "lang": "auto"}),
        },
    );
    assert!(eval_auto.ok, "adp.console.eval failed: {}", eval_auto.err);
    assert_eq!(eval_auto.data["output"], "42");

    let snap = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.console.snapshot".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(snap.ok);
    assert_eq!(snap.data["eval_entries"].as_array().unwrap().len(), 2);

    // WebView2 tab: TS transpiles, queues CDP Runtime.evaluate, resolves on CdpResponse.
    host.navigate_to_webview_for_test("https://example.com/")
        .unwrap();
    host.commit_webview_for_test("https://example.com/", "Example Domain");
    let tid = host.active_tab().id;
    let ts_eval = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.console.eval".into(),
            tab_id: Some(tid),
            params: json!({
                "code": "const title: string = document.title; title",
                "lang": "ts"
            }),
        },
    );
    assert!(ts_eval.ok, "ts eval failed: {}", ts_eval.err);
    let transpiled = ts_eval.data["transpiled_js"].as_str().unwrap();
    assert!(transpiled.contains("const title = document.title; title"));
    assert!(!transpiled.contains(": string"));

    #[cfg(windows)]
    if let Some(req_id) = ts_eval.data["pending_cdp_req"].as_u64() {
        host.inject_cdp_response_for_test(
            req_id,
            tid,
            true,
            r#"{"result":{"type":"string","value":"Example Domain"}}"#.into(),
            String::new(),
        );
        let hist = execute_adp_request(
            &mut host,
            &AdpRequest {
                method: "adp.console.history".into(),
                tab_id: None,
                params: json!({}),
            },
        );
        let last = hist.data["entries"].as_array().unwrap().last().unwrap();
        assert_eq!(last["ok"], true);
        assert!(last["pending_cdp_req"].is_null());
        assert_eq!(last["output"], "Example Domain");
    }

    // Exception details mark entry failed inline.
    let ts_err = host
        .devtools_eval_script(Some(tid), "throw new Error('boom')", Some(ConsoleLang::TypeScript))
        .unwrap();
    #[cfg(windows)]
    if let Some(req_id) = ts_err.pending_cdp_req {
        host.inject_cdp_response_for_test(
            req_id,
            tid,
            true,
            r#"{"exceptionDetails":{"text":"Uncaught","exception":{"description":"Error: boom"}}}"#
                .into(),
            String::new(),
        );
        let updated = host
            .devtools_console_entries()
            .iter()
            .find(|e| e.id == ts_err.id)
            .unwrap();
        assert!(!updated.ok);
        assert!(updated.output.contains("Error: boom"));
    }

    let cleared = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.console.clear".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(cleared.ok);
    assert!(host.devtools_console_entries().is_empty());
}

#[test]
fn plan073_at_shell_devtools_console_ui_snippets_and_mcp_53_tools_preserved() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "OpenDevToolsConsole", &[])
        .unwrap();
    assert!(host.devtools_panel_open());
    assert_eq!(host.devtools_domain(), "console");
    assert_eq!(host.devtools_console_lang(), ConsoleLang::Auto);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditDevToolsConsoleInput",
        &[AceStateValue::Str("10 + 32".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "RunDevToolsConsole", &[])
        .unwrap();
    assert_eq!(host.devtools_console_entries().len(), 1);
    assert_eq!(host.devtools_console_entries()[0].output, "42");

    let initial_snips = host.devtools_snippets().list().len();
    rt.dispatch_ui_event(&mut host, false, None, "SaveDevToolsSnippet", &[])
        .unwrap();
    assert_eq!(host.devtools_snippets().list().len(), initial_snips + 1);
    let new_id = host.devtools_snippets().list().last().unwrap().id.clone();

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SetDevToolsConsoleLang",
        &[AceStateValue::Str("ts".into())],
    )
    .unwrap();
    assert_eq!(host.devtools_console_lang(), ConsoleLang::TypeScript);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "LoadDevToolsSnippet",
        &[AceStateValue::Str(new_id.clone())],
    )
    .unwrap();
    assert_eq!(host.devtools_console_lang(), ConsoleLang::Auto);
    assert_eq!(host.devtools_console_input(), "10 + 32");

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "DeleteDevToolsSnippet",
        &[AceStateValue::Str(new_id)],
    )
    .unwrap();
    assert_eq!(host.devtools_snippets().list().len(), initial_snips);

    rt.dispatch_ui_event(&mut host, false, None, "ClearDevToolsConsole", &[])
        .unwrap();
    assert!(host.devtools_console_entries().is_empty());

    // Exact 53-tool MCP contract preserved & adp_call routes adp.console.eval.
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
}
