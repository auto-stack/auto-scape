use auto_scape::auto_shell::{render_outlet_content, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::workspace_ux::{PaneRect, SplitViewState};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan042_split_geometry_and_webview_pane_rects() {
    let mut sv = SplitViewState::default();
    let container = PaneRect {
        left: 0,
        top: 88,
        right: 1040,
        bottom: 788,
    };
    assert!(sv.compute_geometry(container, 40).is_none());

    sv.open(1, 2).unwrap();
    sv.set_ratio(0.5);
    let g = sv.compute_geometry(container, 40).unwrap();
    assert_eq!(g.primary.left, 0);
    assert_eq!(g.primary.right, g.divider.left);
    assert_eq!(g.divider.width(), 40);
    assert_eq!(g.divider.right, g.secondary.left);
    assert_eq!(g.secondary.right, 1040);
    assert_eq!(g.primary.width(), 500);
    assert_eq!(g.secondary.width(), 500);

    sv.set_ratio(0.95);
    assert!((sv.ratio - 0.8).abs() < 1e-6);
    sv.set_ratio(0.05);
    assert!((sv.ratio - 0.2).abs() < 1e-6);
    sv.adjust_ratio(0.1);
    assert!((sv.ratio - 0.3).abs() < 1e-6);

    sv.on_tab_closed(2);
    assert!(!sv.active);

    #[cfg(windows)]
    {
        use auto_scape::webview_probe::{compute_webview_pane_rects, WebViewLayout};
        let base = WebViewLayout {
            active_tab_id: 1,
            active_is_webview: true,
            permission_tab: None,
            narrow: false,
            show_favorites_bar: false,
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
        // Single-pane mode unchanged.
        let (popup, rects) = compute_webview_pane_rects([0, 88, 1040, 788], &base, 40);
        assert_eq!(popup, Some([0, 88, 1040, 788]));
        assert_eq!(rects, vec![(1, [0, 0, 1040, 700])]);

        // Dual WebView2 split.
        let dual = WebViewLayout {
            split_active: true,
            split_primary_tab_id: Some(1),
            split_secondary_tab_id: Some(2),
            split_primary_is_webview: true,
            split_secondary_is_webview: true,
            ..base
        };
        let (popup, rects) = compute_webview_pane_rects([0, 88, 1040, 788], &dual, 40);
        assert_eq!(popup, Some([0, 88, 1040, 788]));
        assert_eq!(rects, vec![(1, [0, 0, 500, 700]), (2, [540, 0, 1040, 700])]);

        // Hybrid left WebView2 + right native AutoUI (popup restricted to left pane!).
        let hybrid_l = WebViewLayout {
            split_secondary_is_webview: false,
            ..dual
        };
        let (popup, rects) = compute_webview_pane_rects([0, 88, 1040, 788], &hybrid_l, 40);
        assert_eq!(popup, Some([0, 88, 500, 788]));
        assert_eq!(rects, vec![(1, [0, 0, 500, 700])]);

        // Hybrid left native AutoUI + right WebView2 (popup restricted to right pane!).
        let hybrid_r = WebViewLayout {
            split_primary_is_webview: false,
            split_secondary_is_webview: true,
            ..dual
        };
        let (popup, rects) = compute_webview_pane_rects([0, 88, 1040, 788], &hybrid_r, 40);
        assert_eq!(popup, Some([540, 88, 1040, 788]));
        assert_eq!(rects, vec![(2, [0, 0, 500, 700])]);
    }
}

#[test]
fn plan042_dual_pane_outlet_at_runtime_and_mcp() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    let _ = host.step();

    assert!(host.toggle_split_view().unwrap());
    let (p, s) = host.split_pane_tabs().unwrap();
    let (orig_p, orig_s) = (p.id, s.id);
    assert_ne!(orig_p, orig_s);

    let view = render_outlet_content(&host, 1);
    let rendered = format!("{view:?}");
    assert!(rendered.contains("主栏:"), "missing primary pane header");
    assert!(rendered.contains("副栏:"), "missing secondary pane header");
    assert!(rendered.contains("SplitSwap"));
    assert!(rendered.contains("SplitClose"));

    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SplitSwap", &[])
        .unwrap();
    let (p2, s2) = host.split_pane_tabs().unwrap();
    assert_eq!((p2.id, s2.id), (orig_s, orig_p));

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SplitRatioStep",
        &[AceStateValue::Int(10)],
    )
    .unwrap();
    assert!((host.split_view().ratio - 0.6).abs() < 1e-4);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SplitSetRatio",
        &[AceStateValue::Int(50)],
    )
    .unwrap();
    assert!((host.split_view().ratio - 0.5).abs() < 1e-4);

    // Closing one split tab auto-exits split cleanly.
    host.close_tab(host.active_index()).unwrap();
    assert!(!host.split_view().active);

    // MCP tool `browser_split_view`.
    let pool = HeadlessContextPool::new(
        fixture,
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    sess.handle_mcp_message(&json!({
        "jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"tab_open","arguments":{"url":"app://auto.demo.counter/"}}
    }));
    let open = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"browser_split_view","arguments":{"action":"open"}}
        }))
        .unwrap();
    assert_eq!(open["result"]["structuredContent"]["active"], true);

    let set_r = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"browser_split_view","arguments":{"action":"set_ratio","ratio":0.65}}
        }))
        .unwrap();
    let ratio = set_r["result"]["structuredContent"]["ratio"].as_f64().unwrap();
    assert!((ratio - 0.65).abs() < 1e-3);

    let close = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"browser_split_view","arguments":{"action":"close"}}
        }))
        .unwrap();
    assert_eq!(close["result"]["structuredContent"]["active"], false);
}
