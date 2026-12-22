use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::proxy_manager::ProxyManager;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn plan050_https_socks5_master_toggle_and_persistence() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // Default state: enabled, default global SOCKS5 127.0.0.1:10808.
    assert!(host.proxy_enabled());
    assert_eq!(host.proxy_badge(), "代理: SOCKS5");
    assert_eq!(
        host.proxy_configured_host_port(),
        "127.0.0.1:10808"
    );

    // Configure HTTPS -> SOCKS5.
    host.apply_builtin_proxy_mode("https_socks5", "127.0.0.1:1080")
        .expect("apply https_socks5");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec![
            "--proxy-server=https=socks5://127.0.0.1:1080",
            "--proxy-bypass-list=localhost;127.0.0.1",
        ]
    );
    assert_eq!(
        host.proxy_manager().reqwest_proxy_url().as_deref(),
        Some("socks5://127.0.0.1:1080")
    );
    assert_eq!(host.proxy_badge(), "代理: HTTPS→SOCKS5");

    // Master switch OFF keeps policy intact and switches runtime args to --no-proxy-server.
    assert!(!host.toggle_proxy_enabled().expect("toggle off"));
    assert!(!host.proxy_enabled());
    assert_eq!(host.proxy_badge(), "代理: 关");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec!["--no-proxy-server"]
    );
    assert_eq!(host.proxy_manager().reqwest_proxy_url(), None);

    // Master switch persists across restart.
    let reopened = ProxyManager::open(cfg.path().to_path_buf());
    assert!(!reopened.is_enabled());
    assert_eq!(reopened.webview2_proxy_args(), vec!["--no-proxy-server"]);

    // Toggle back ON restores HTTPS->SOCKS5 immediately.
    assert!(host.toggle_proxy_enabled().expect("toggle on"));
    assert_eq!(host.proxy_badge(), "代理: HTTPS→SOCKS5");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec![
            "--proxy-server=https=socks5://127.0.0.1:1080",
            "--proxy-bypass-list=localhost;127.0.0.1",
        ]
    );
}

#[test]
fn plan050_at_ui_proxy_toggle_and_mcp_proxy_manage() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    // Dispatch .at ToggleProxyEnabled event.
    rt.dispatch_ui_event(&mut host, false, None, "ToggleProxyEnabled", &[])
        .expect("toggle proxy ui event");
    assert!(!host.proxy_enabled());
    rt.sync_from_host(&host, false).unwrap();

    // MCP: 52 tools including proxy_manage.
    let mcp_cfg = TempDir::new().unwrap();
    let pool = HeadlessContextPool::new(
        fixture,
        mcp_cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let list = tools["result"]["tools"].as_array().unwrap();
    assert!(list.len() >= 52, "expected at least 52 MCP tools, got {}", list.len());
    assert!(list.iter().any(|t| t["name"] == "proxy_manage"));

    let set_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"proxy_manage","arguments":{"action":"set_https_socks5","host_port":"127.0.0.1:1081"}}
        }))
        .unwrap();
    assert!(set_resp.to_string().contains("https=socks5://127.0.0.1:1081"));

    let toggle_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"proxy_manage","arguments":{"action":"toggle"}}
        }))
        .unwrap();
    assert!(toggle_resp.to_string().contains("--no-proxy-server"));
}
