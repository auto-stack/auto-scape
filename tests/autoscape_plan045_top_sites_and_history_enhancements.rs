use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::history_store::HistoryClearRange;
use auto_scape::mcp_server::McpSession;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use tempfile::TempDir;

const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;

#[test]
fn plan045_top_sites_frecency_persistence_and_history_ranges() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let now = 40 * DAY_MS + 10 * HOUR_MS;

    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.history_push_record_for_test("Gallery", "app://auto.gallery/", now);
    host.history_push_record_for_test("History", "app://auto.history/", now);
    host.history_push_record_for_test("Old Docs", "https://old.example.com/", now - 14 * DAY_MS);
    host.history_push_record_for_test("Old Docs", "https://old.example.com/", now - 14 * DAY_MS);
    host.history_push_record_for_test("Today Rust", "https://rust.example.com/", now - 30 * 60_000);
    host.history_push_record_for_test("Today Rust", "https://rust.example.com/", now - 5 * 60_000);
    host.history_push_record_for_test("Yesterday News", "https://news.example.com/", now - DAY_MS);
    host.history_push_record_for_test("Hidden Site", "https://hidden.example.com/", now - 10 * 60_000);

    // Pin a custom shortcut and dismiss one frequent site.
    host.pin_top_site("AutoStack Docs", "https://autostack.example.com/")
        .unwrap();
    assert!(host.dismiss_top_site("https://hidden.example.com/"));
    assert_eq!(host.dismissed_top_sites_count(), 1);

    let top = host.top_sites_at(now, 8);
    assert_eq!(top[0].address, "https://autostack.example.com/");
    assert!(top[0].pinned);
    assert_eq!(top[1].address, "https://rust.example.com/");
    assert_eq!(top[1].visit_count, 2);
    assert!(!top.iter().any(|s| s.address == "https://hidden.example.com/"));
    assert!(!top.iter().any(|s| s.address == "app://auto.gallery/"));

    // Persistence across restart.
    host.close_all().unwrap();
    let mut host2 = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    assert_eq!(host2.dismissed_top_sites_count(), 1);
    let top2 = host2.top_sites_at(now, 8);
    assert_eq!(top2[0].address, "https://autostack.example.com/");
    assert!(top2[0].pinned);
    assert_eq!(host2.restore_dismissed_top_sites(), 1);
    assert_eq!(host2.dismissed_top_sites_count(), 0);

    // Grouped date buckets.
    let buckets = host2.history_grouped_buckets("", 50, now);
    let labels: Vec<&str> = buckets.iter().map(|(l, _)| l.as_str()).collect();
    assert!(labels.contains(&"今天"));
    assert!(labels.contains(&"昨天"));
    assert!(labels.contains(&"更早"));

    // Time-range clearing.
    host2.open_history();
    let removed_hr = host2.history_clear_range_at(HistoryClearRange::LastHour, now);
    assert!(removed_hr >= 3); // Gallery, History, 2x Today Rust, Hidden Site
    assert!(host2
        .history_view_records()
        .iter()
        .all(|r| r.visited_ms < now - HOUR_MS));
    let removed_day = host2.history_clear_range_at(HistoryClearRange::Last24Hours, now);
    assert_eq!(removed_day, 1); // Yesterday News
    let removed_all = host2.history_clear_range_at(HistoryClearRange::AllTime, now);
    assert_eq!(removed_all, 2); // 2x Old Docs
    assert!(host2.history_view_records().is_empty());
}

#[test]
fn plan045_at_shell_dispatch_and_48_mcp_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    host.history_push_record_for_test("Example", "https://example.com/", now_ms - 10_000);

    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TopSitePin",
        &[
            AceStateValue::Str("My Site".into()),
            AceStateValue::Str("https://pin.example.com/".into()),
        ],
    )
    .unwrap();
    assert!(host
        .top_sites(8)
        .iter()
        .any(|s| s.address == "https://pin.example.com/" && s.pinned));

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TopSiteDismiss",
        &[AceStateValue::Str("https://example.com/".into())],
    )
    .unwrap();
    assert_eq!(host.dismissed_top_sites_count(), 1);

    rt.dispatch_ui_event(&mut host, false, None, "TopSiteRestoreHidden", &[])
        .unwrap();
    assert_eq!(host.dismissed_top_sites_count(), 0);

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "HistoryClearRange",
        &[AceStateValue::Str("hour".into())],
    )
    .unwrap();
    assert!(host.history_records().is_empty());

    // MCP: 48 tools + history_query + top_sites_manage.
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
    assert!(list.len() >= 48, "expected >= 48 MCP tools");

    let pin_res = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"top_sites_manage","arguments":{"action":"pin","title":"MCP Pin","address":"https://mcp.example.com/"}}
        }))
        .unwrap();
    assert_eq!(pin_res["result"]["isError"], false);
    let sites = pin_res["result"]["structuredContent"]["sites"]
        .as_array()
        .unwrap();
    assert!(sites
        .iter()
        .any(|s| s["address"] == "https://mcp.example.com/" && s["pinned"] == true));

    let hq = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"history_query","arguments":{"grouped":true}}
        }))
        .unwrap();
    assert_eq!(hq["result"]["isError"], false);
}
