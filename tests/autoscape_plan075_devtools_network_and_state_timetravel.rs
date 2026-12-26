use auto_scape::adp::{execute_adp_request, AdpRequest};
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::devtools_console::{
    compute_state_diff, DevToolsNetworkEntry, DevToolsStateTimeline, StateDiffKind,
};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use std::collections::BTreeMap;
use tempfile::TempDir;

#[test]
fn plan075_network_log_merge_filter_and_zero_omega_one_click_proxy() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let tid = host.active_tab().id;

    // responseReceived followed by loadingFinished merges in place by (tab_id, request_id).
    host.devtools_record_network_entry(DevToolsNetworkEntry {
        request_id: "req-1".into(),
        tab_id: tid,
        method: "GET".into(),
        url: "https://cdn.blocked.example/app.js".into(),
        host: "cdn.blocked.example".into(),
        resource_type: "Script".into(),
        status: 503,
        failed: true,
        error_text: "net::ERR_CONNECTION_TIMED_OUT".into(),
        mime_type: "application/javascript".into(),
        bytes: 0,
        duration_ms: 120,
        timestamp_ms: 1000,
    });
    host.devtools_record_network_entry(DevToolsNetworkEntry {
        request_id: "req-1".into(),
        tab_id: tid,
        method: String::new(),
        url: String::new(),
        host: String::new(),
        resource_type: String::new(),
        status: 0,
        failed: false,
        error_text: String::new(),
        mime_type: String::new(),
        bytes: 4096,
        duration_ms: 250,
        timestamp_ms: 1130,
    });
    host.devtools_record_network_entry(DevToolsNetworkEntry {
        request_id: "req-2".into(),
        tab_id: tid,
        method: "GET".into(),
        url: "https://static.ok.example/logo.png".into(),
        host: "static.ok.example".into(),
        resource_type: "Image".into(),
        status: 200,
        failed: false,
        error_text: String::new(),
        mime_type: "image/png".into(),
        bytes: 1024,
        duration_ms: 18,
        timestamp_ms: 1200,
    });

    assert_eq!(host.devtools_network_log_len(), 2);
    let all = host.devtools_network_entries();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].bytes, 4096);
    assert_eq!(all[0].duration_ms, 250);
    assert!(all[0].failed);

    host.devtools_toggle_network_failed_only();
    let failed_only = host.devtools_network_entries();
    assert_eq!(failed_only.len(), 1);
    assert_eq!(failed_only[0].host, "cdn.blocked.example");

    host.devtools_toggle_network_failed_only();
    host.devtools_set_network_filter("static.ok");
    let filtered = host.devtools_network_entries();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].status, 200);
    host.devtools_set_network_filter("");

    // Loopback hosts rejected by one-click ZeroOmega proxy action.
    assert!(host.devtools_proxy_domain_via_zero_omega("127.0.0.1").is_err());
    assert!(host.devtools_proxy_domain_via_zero_omega("localhost").is_err());

    // Valid failing domain added to ZeroOmega auto_switch -> proxy.
    let count = host
        .devtools_proxy_domain_via_zero_omega("cdn.blocked.example")
        .unwrap();
    assert!(count >= 1);
    let rules = host.zero_omega().switch_rules("auto_switch");
    assert!(rules
        .iter()
        .any(|r| r.profile_name == "proxy" && r.condition.describe().contains("cdn.blocked.example")));
}

#[test]
fn plan075_autoui_state_timetravel_diff_added_changed_removed_and_adp() {
    let mut prev = BTreeMap::new();
    prev.insert("alpha".into(), "1".into());
    prev.insert("beta".into(), "old".into());
    let mut next = BTreeMap::new();
    next.insert("alpha".into(), "1".into());
    next.insert("beta".into(), "new".into());
    next.insert("gamma".into(), "added".into());

    let diffs = compute_state_diff(&prev, &next);
    assert_eq!(diffs.len(), 2);
    assert_eq!(diffs[0].key, "beta");
    assert_eq!(diffs[0].kind, StateDiffKind::Changed);
    assert_eq!(diffs[0].before.as_deref(), Some("old"));
    assert_eq!(diffs[0].after.as_deref(), Some("new"));
    assert_eq!(diffs[1].key, "gamma");
    assert_eq!(diffs[1].kind, StateDiffKind::Added);

    let mut tl = DevToolsStateTimeline::default();
    let e1 = tl.record(1, "init", prev);
    assert_eq!(e1.diff_summary(), "+2 / ~0 / -0");
    let e2 = tl.record(1, "click#0", next);
    assert_eq!(e2.diff_summary(), "+1 / ~1 / -0");
    let mut empty = BTreeMap::new();
    empty.insert("gamma".into(), "added".into());
    let e3 = tl.record(1, "reset", empty);
    assert_eq!(e3.diff_summary(), "+0 / ~0 / -2");

    // Host ADP capture & timeline retrieval.
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let cap = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.state.snapshot_capture".into(),
            tab_id: None,
            params: json!({ "trigger": "manual-test" }),
        },
    );
    assert!(cap.ok, "snapshot_capture failed: {}", cap.err);
    assert_eq!(cap.data["trigger"], "manual-test");

    let tl_resp = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.state.timeline".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(tl_resp.ok);
    assert_eq!(tl_resp.data["timeline"].as_array().unwrap().len(), 1);
}

#[test]
fn plan075_adp_network_and_state_endpoints_preserve_legacy_fields_and_53_mcp_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let tid = host.active_tab().id;
    host.devtools_record_network_entry(DevToolsNetworkEntry {
        request_id: "r-9".into(),
        tab_id: tid,
        method: "POST".into(),
        url: "https://api.notes.example/sync".into(),
        host: "api.notes.example".into(),
        resource_type: "Fetch".into(),
        status: 500,
        failed: true,
        error_text: "HTTP 500".into(),
        mime_type: "application/json".into(),
        bytes: 64,
        duration_ms: 88,
        timestamp_ms: 2000,
    });

    let net = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.network.snapshot".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(net.ok);
    for key in [
        "proxy_status",
        "proxy_audit_count",
        "web_in_flight",
        "downloads_task_count",
        "downloads_available",
        "entries",
        "total_logged",
    ] {
        assert!(net.data.get(key).is_some(), "missing key `{key}`");
    }
    assert_eq!(net.data["total_logged"], 1);

    let proxied = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.network.proxy_domain".into(),
            tab_id: None,
            params: json!({ "host": "api.notes.example" }),
        },
    );
    assert!(proxied.ok);
    assert_eq!(proxied.data["target"], "proxy");

    let cleared = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.network.clear".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(cleared.ok);
    assert_eq!(host.devtools_network_log_len(), 0);

    let st = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "adp.state.snapshot".into(),
            tab_id: None,
            params: json!({}),
        },
    );
    assert!(st.ok);
    for key in ["source_path", "current_session", "session_metrics", "timeline"] {
        assert!(st.data.get(key).is_some(), "missing state key `{key}`");
    }

    // Exact 53-tool MCP contract preserved.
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

#[test]
fn plan075_at_shell_devtools_network_and_state_timeline_ui() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "OpenDevTools", &[])
        .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SelectDevToolsDomain",
        &[AceStateValue::Str("network".into())],
    )
    .unwrap();
    assert_eq!(host.devtools_domain(), "network");

    let tid = host.active_tab().id;
    host.devtools_record_network_entry(DevToolsNetworkEntry {
        request_id: "ui-1".into(),
        tab_id: tid,
        method: "GET".into(),
        url: "https://slow.example.org/data.json".into(),
        host: "slow.example.org".into(),
        resource_type: "XHR".into(),
        status: 504,
        failed: true,
        error_text: "timeout".into(),
        mime_type: "application/json".into(),
        bytes: 0,
        duration_ms: 5000,
        timestamp_ms: 1,
    });
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditDevToolsNetworkFilter",
        &[AceStateValue::Str("slow.example".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "ToggleDevToolsNetworkFailedOnly", &[])
        .unwrap();
    assert!(host.devtools_network_failed_only());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "ProxyDevToolsDomain",
        &[AceStateValue::Str("slow.example.org".into())],
    )
    .unwrap();
    assert!(host
        .zero_omega()
        .switch_rules("auto_switch")
        .iter()
        .any(|r| r.condition.describe().contains("slow.example.org")));
    rt.dispatch_ui_event(&mut host, false, None, "ClearDevToolsNetwork", &[])
        .unwrap();
    assert_eq!(host.devtools_network_log_len(), 0);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SelectDevToolsDomain",
        &[AceStateValue::Str("state".into())],
    )
    .unwrap();
    assert!(!host.devtools_state_timeline_entries().is_empty());
    rt.dispatch_ui_event(&mut host, false, None, "CaptureDevToolsStateSnapshot", &[])
        .unwrap();
    assert!(host.devtools_state_timeline_entries().len() >= 2);
    rt.dispatch_ui_event(&mut host, false, None, "ClearDevToolsStateTimeline", &[])
        .unwrap();
    assert!(host.devtools_state_timeline_entries().is_empty());
}
