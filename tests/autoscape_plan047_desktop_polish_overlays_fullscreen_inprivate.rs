use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, HistoryRoute};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan047_webview_overlay_avoidance_and_fullscreen_geometry() {
    #[cfg(windows)]
    {
        use auto_scape::webview_probe::{
            compute_bounds_from_client, compute_webview_pane_rects, WebViewLayout,
        };
        let base = WebViewLayout {
            active_tab_id: 1,
            active_is_webview: true,
            permission_tab: None,
            narrow: false,
            show_favorites_bar: true,
            favorites_panel_open: false,
            open_menu: false,
            find_open: false,
            has_failure_banner: false,
            has_pending_banner: false,
            has_vault_banner: false,
            tab_strip_drag_left_dip: 0.0,
            split_active: false,
            split_primary_tab_id: None,
            split_secondary_tab_id: None,
            split_primary_is_webview: false,
            split_secondary_is_webview: false,
            split_ratio: 0.5,
            fullscreen_active: false,
            right_sidebar_dip: 0.0,
            modal_overlay_open: false,
        };
        let normal = compute_bounds_from_client(1280, 800, 1.0, &base);
        assert_eq!(normal, [0, 117, 1280, 774]);

        // Right-sidebar avoidance (Copilot 328 / Vault 368 / Clipper 388).
        let with_clipper = WebViewLayout {
            right_sidebar_dip: 388.0,
            ..base
        };
        assert_eq!(compute_bounds_from_client(1280, 800, 1.0, &with_clipper)[2], 892);

        // HTML5 Fullscreen takes entire client rect.
        let fs = WebViewLayout {
            fullscreen_active: true,
            right_sidebar_dip: 388.0,
            ..base
        };
        assert_eq!(compute_bounds_from_client(1280, 800, 1.0, &fs), [0, 0, 1280, 800]);

        // Centered modal overlay hides WebView2 HWND to prevent Z-order occlusion.
        let modal = WebViewLayout {
            modal_overlay_open: true,
            ..base
        };
        let (popup, rects) = compute_webview_pane_rects(normal, &modal, 40);
        assert_eq!(popup, None);
        assert!(rects.is_empty());
    }
}

#[test]
fn plan047_inprivate_tabs_fullscreen_at_and_50_mcp_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf())
        .with_in_private(true);
    assert!(host.is_in_private());

    // InPrivate MUST NOT record history or index memory.
    host.record_visit(HistoryRoute::WebView, "webview", "Secret", "https://secret.example/");
    assert!(host.history_records().is_empty());
    let _ = host.clip_active_page(vec!["private".into()]).unwrap();
    assert_eq!(host.page_memory().doc_count(), 0);

    // Tab reorder, cycle, duplicate & fullscreen/escape.
    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    let _ = host.step();
    assert_eq!(host.tabs().len(), 2);
    host.cycle_tab(-1);
    assert_eq!(host.active_index(), 0);
    host.cycle_tab(1);
    assert_eq!(host.active_index(), 1);
    host.move_active_tab_by(-1).unwrap();
    assert_eq!(host.active_index(), 0);
    let _dup_idx = host.duplicate_active_tab().unwrap();
    assert_eq!(host.tabs().len(), 3);

    assert!(host.toggle_fullscreen());
    assert!(host.is_fullscreen());
    assert!(host.escape_overlay());
    assert!(!host.is_fullscreen());

    let args = AutoscapeHost::build_new_window_args(true, Some("https://example.com/"));
    assert_eq!(args, vec!["--new-window", "--inprivate", "--startup-url", "https://example.com/"]);

    // .at runtime dispatches new window/tab/fullscreen messages cleanly.
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "ToggleFullscreen", &[])
        .unwrap();
    assert!(host.is_fullscreen());
    rt.dispatch_ui_event(&mut host, false, None, "ToggleFullscreen", &[])
        .unwrap();
    assert!(!host.is_fullscreen());
    rt.dispatch_ui_event(&mut host, false, None, "NextTab", &[])
        .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "MoveTabLeft", &[])
        .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "DuplicateActiveTab", &[])
        .unwrap();
    assert_eq!(host.tabs().len(), 4);

    // MCP: 50 tools + window_manage.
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
    assert!(list.len() >= 50, "expected at least 50 MCP tools, got {}", list.len());

    let fs_res = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"window_manage","arguments":{"action":"toggle_fullscreen"}}
        }))
        .unwrap();
    assert_eq!(fs_res["result"]["structuredContent"]["fullscreen"], true);

    let nw = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"window_manage","arguments":{"action":"new_window_args","in_private":true,"url":"https://example.org/"}}
        }))
        .unwrap();
    assert_eq!(
        nw["result"]["structuredContent"]["launch_args"],
        json!(["--new-window", "--inprivate", "--startup-url", "https://example.org/"])
    );
}
