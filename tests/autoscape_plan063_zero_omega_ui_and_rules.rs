use auto_scape::auto_shell::{collect_frame_texts, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::proxy_manager::ProxyConfig;
use auto_scape::webview_probe::{WebViewOutcome, WebViewProbeOptions};
use auto_scape::zero_omega::{build_condition, suggest_domain_pattern};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use base64::Engine as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use tempfile::TempDir;

fn state_str(states: &[(String, AceStateValue)], name: &str) -> String {
    states
        .iter()
        .find_map(|(k, v)| match (k == name, v) {
            (true, AceStateValue::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn state_bool(states: &[(String, AceStateValue)], name: &str) -> bool {
    states
        .iter()
        .find_map(|(k, v)| match (k == name, v) {
            (true, AceStateValue::Bool(b)) => Some(*b),
            _ => None,
        })
        .unwrap_or(false)
}

fn http_get_raw(url: &str) -> String {
    let rest = url.strip_prefix("http://").unwrap();
    let (host_port, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".to_string()));
    let mut stream = TcpStream::connect(host_port).unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    buf
}

fn spawn_mock_rulelist_server(body: String) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock rulelist server");
    let port = listener.local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{port}/gfwlist.txt");
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (url, handle)
}

#[test]
fn plan063_domain_normalization_and_switch_rule_crud() {
    assert_eq!(
        suggest_domain_pattern("https://www.reddit.com/r/rust"),
        "*.reddit.com"
    );
    assert_eq!(suggest_domain_pattern("www.reddit.com"), "*.reddit.com");
    assert_eq!(suggest_domain_pattern("reddit.com"), "*.reddit.com");
    assert_eq!(suggest_domain_pattern("*.redd.it"), "*.redd.it");
    assert_eq!(suggest_domain_pattern("127.0.0.1"), "127.0.0.1");
    assert_eq!(suggest_domain_pattern("www.com"), "*.www.com");

    let cond = build_condition("HostWildcardCondition", "https://www.reddit.com/").unwrap();
    assert_eq!(cond.condition_kind_label(), "通配");
    assert_eq!(cond.condition_pattern(), "*.reddit.com");

    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    host.zero_omega_activate_profile("auto_switch").unwrap();
    let rev1 = host.proxy_manager().revision();
    let pac1 = host.proxy_manager().pac_url().expect("pac url");
    assert!(pac1.contains(&format!("rev={rev1}")));

    // Add rule + deduplicate.
    let count_after_add = host
        .zero_omega_add_switch_rule("HostWildcardCondition", "www.reddit.com", "proxy")
        .unwrap();
    let count_after_dup = host
        .zero_omega_add_switch_rule("HostWildcardCondition", "reddit.com", "direct")
        .unwrap();
    assert_eq!(count_after_add, count_after_dup);
    assert_eq!(
        host.zero_omega().switch_rules("auto_switch")[0].profile_name,
        "direct"
    );

    // Revision bumped & live PAC script updated.
    let rev2 = host.proxy_manager().revision();
    assert!(rev2 > rev1);
    let pac_resp = http_get_raw(&host.proxy_manager().pac_url().unwrap());
    assert!(pac_resp.contains("reddit.com"));

    // Toggle target: direct -> proxy.
    let toggled = host.zero_omega_toggle_switch_rule_target(0).unwrap();
    assert_eq!(toggled, "proxy");
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://www.reddit.com/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );

    // Change default fallback and remove rule.
    host.zero_omega_set_switch_default("proxy").unwrap();
    assert_eq!(
        host.zero_omega().switch_default_profile("auto_switch"),
        "proxy"
    );
    assert!(host.zero_omega_remove_switch_rule(0).unwrap());
    assert_eq!(host.zero_omega().switch_rules("auto_switch").len(), 2);
}

#[test]
fn plan063_large_gfwlist_compact_pac_and_whitelist() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // Build 6,000-domain AutoProxy rule list with whitelist and Base64 encode it.
    let mut raw = String::from("[AutoProxy 0.2.9]\n! synthetic 6k test\n@@||allow.reddit.com\n||reddit.com\n");
    for i in 0..6000 {
        raw.push_str(&format!("||blocked-domain-{i}.example.net\n"));
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(raw.as_bytes());

    let (total, whitelist) = host
        .zero_omega_import_rule_list(&encoded, None, "proxy")
        .expect("import 6k base64 gfwlist");
    assert!(total >= 6002);
    assert_eq!(whitelist, 1);

    host.zero_omega_set_switch_default("gfwlist").unwrap();
    host.zero_omega_activate_profile("auto_switch").unwrap();

    match host.proxy_manager().active_policy() {
        ProxyConfig::PacScript { script, .. } => {
            assert!(
                script.len() < 512 * 1024,
                "expected compact PAC < 512 KB, got {} bytes",
                script.len()
            );
            assert!(script.contains("var _hd=function"));
            assert!(script.contains("var _wd={"));
            assert!(script.contains("var _md={"));
        }
        other => panic!("expected PacScript, got {other:?}"),
    }

    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://allow.reddit.com/")
            .unwrap()
            .proxy_directive,
        "DIRECT"
    );
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://www.reddit.com/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://unlisted.example.org/")
            .unwrap()
            .proxy_directive,
        "DIRECT"
    );

    // Import from local file path.
    let file_path = cfg.path().join("local-list.txt");
    std::fs::write(&file_path, "[AutoProxy 0.2.9]\n||local-only.test\n").unwrap();
    let (local_total, _) = host
        .zero_omega_import_rule_list(file_path.to_str().unwrap(), None, "proxy")
        .unwrap();
    assert_eq!(local_total, 1);
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://a.local-only.test/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );

    // Fetch from loopback mock HTTP server (direct mode so reqwest hits loopback directly).
    host.apply_builtin_proxy_mode("direct", "").unwrap();
    let (mock_url, handle) = spawn_mock_rulelist_server(
        "[AutoProxy 0.2.9]\n@@||free.mock.test\n||mock.test\n".to_string(),
    );
    let (fetched_total, fetched_white) = host
        .zero_omega_fetch_rule_list_url(&mock_url, "proxy")
        .expect("fetch rulelist from mock HTTP");
    let _ = handle.join();
    assert_eq!(fetched_total, 2);
    assert_eq!(fetched_white, 1);
    assert_eq!(
        host.zero_omega().rule_list_summary("gfwlist").unwrap().2,
        mock_url
    );

    // Clearing gfwlist resets auto_switch default fallback cleanly back to direct.
    assert!(host.zero_omega_clear_rule_list().unwrap());
    assert!(!host.zero_omega().has_profile("gfwlist"));
    assert_eq!(
        host.zero_omega().switch_default_profile("auto_switch"),
        "direct"
    );
}

#[test]
fn plan063_bak_file_and_json_roundtrip_live_apply() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg1 = TempDir::new().unwrap();
    let mut host1 = AutoscapeHost::with_roots(fixture.clone(), cfg1.path().to_path_buf());
    host1
        .zero_omega_add_switch_rule("HostWildcardCondition", "reddit.com", "proxy")
        .unwrap();
    host1.zero_omega_activate_profile("auto_switch").unwrap();

    // Default export path.
    let default_path = host1.zero_omega_export_bak(None).expect("export default bak");
    assert!(default_path.is_file());
    let default_json = std::fs::read_to_string(&default_path).unwrap();
    assert!(default_json.contains("\"schemaVersion\": 2"));
    assert!(default_json.contains("*.reddit.com"));

    // Custom export path.
    let custom_path = cfg1.path().join("custom-backup.bak");
    let exported_custom = host1
        .zero_omega_export_bak(Some(custom_path.to_str().unwrap()))
        .expect("export custom bak");
    assert_eq!(exported_custom, custom_path);
    assert!(custom_path.is_file());

    // Re-import via file path into fresh host and verify immediate live apply.
    let cfg2 = TempDir::new().unwrap();
    let mut host2 = AutoscapeHost::with_roots(fixture.clone(), cfg2.path().to_path_buf());
    let imported = host2
        .zero_omega_import_bak(custom_path.to_str().unwrap())
        .expect("import bak file");
    assert!(imported >= 4);
    assert_eq!(host2.zero_omega().active_profile(), "auto_switch");
    assert!(matches!(
        host2.proxy_manager().active_policy(),
        ProxyConfig::PacScript { .. }
    ));
    let pac_resp = http_get_raw(&host2.proxy_manager().pac_url().unwrap());
    assert!(pac_resp.contains("reddit.com"));

    // Re-import via raw JSON string into another fresh host.
    let cfg3 = TempDir::new().unwrap();
    let mut host3 = AutoscapeHost::with_roots(fixture, cfg3.path().to_path_buf());
    let imported_json = host3
        .zero_omega_import_bak(&default_json)
        .expect("import bak raw json");
    assert!(imported_json >= 4);
    assert_eq!(
        host3
            .zero_omega()
            .resolve_url("auto_switch", "https://www.reddit.com/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
}

#[test]
fn plan063_failed_navigation_quick_add_and_retry_without_settings_tab() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            profile_dir: cfg.path().join("wv-profile"),
            ..Default::default()
        });
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    host.zero_omega_activate_profile("auto_switch").unwrap();
    host.new_tab();
    let failed_url = "https://www.reddit.com/";
    let _ = host.navigate_omnibox(failed_url);
    let tab_id = host.active_tab().id;
    let generation = host
        .active_tab()
        .pending
        .as_ref()
        .expect("pending webview nav")
        .generation;
    #[cfg(windows)]
    host.apply_webview_outcome(WebViewOutcome::Failed {
        tab_id,
        generation,
        url: failed_url.to_string(),
        message: "WebView2 navigation failed (CONNECTION_RESET, status 10): https://www.reddit.com/".to_string(),
        web_error_status: 10,
    });
    assert_eq!(
        host.active_tab_failed_web_host().as_deref(),
        Some("*.reddit.com")
    );

    rt.sync_from_host(&host, false).unwrap();
    assert_eq!(state_str(&rt.states(), "failure_web_host"), "*.reddit.com");
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("*.reddit.com 加入代理并重试")),
        "missing quick-add-and-retry button in failure banner: {texts:?}"
    );

    // Click failure-banner quick-add-and-retry button without leaving the active tab.
    let active_before = host.active_index();
    rt.dispatch_ui_event(&mut host, false, None, "OmegaQuickAddAndRetry", &[])
        .expect("quick add and retry");
    assert_eq!(host.active_index(), active_before);
    assert!(!AutoscapeHost::tab_is_settings(host.active_tab()));
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", failed_url)
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
    let pac_resp = http_get_raw(&host.proxy_manager().pac_url().unwrap());
    assert!(pac_resp.contains("reddit.com"));
    assert!(
        host.active_tab().pending.is_some(),
        "expected retry_failed to re-stage navigation to reddit"
    );
}

#[test]
fn plan063_quick_popup_layout_and_full_settings_ui_flow() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    let base_rect = host.desktop_webview_content_rect(false);
    let active_before = host.active_index();

    // Open quick popup without switching tabs; verify right-edge WebView avoidance & Esc close.
    rt.dispatch_ui_event(&mut host, false, None, "ToggleOmegaPopup", &[])
        .unwrap();
    assert!(host.omega_popup_open());
    assert!(state_bool(&rt.states(), "omega_popup_open"));
    assert_eq!(host.active_index(), active_before);
    let popup_rect = host.desktop_webview_content_rect(false);
    assert!(
        (base_rect[2] - popup_rect[2] - 368.0).abs() < 1.0,
        "expected 368 DIP right avoidance: base={base_rect:?} popup={popup_rect:?}"
    );
    rt.dispatch_ui_event(&mut host, false, None, "EscapeOverlay", &[])
        .unwrap();
    assert!(!host.omega_popup_open());

    // Open Settings -> proxy and verify full ZeroOmega management sections render.
    rt.dispatch_ui_event(&mut host, false, None, "OpenProxyPanel", &[])
        .unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    for expected in [
        "AutoSwitch 域名规则",
        "URL 路由测试器",
        "规则集 / GFWList 管理",
        "ZeroOmega .bak 备份导入 / 导出",
    ] {
        assert!(
            texts.iter().any(|t| t.contains(expected)),
            "missing section `{expected}` in proxy settings: {texts:?}"
        );
    }

    // Add -> toggle -> remove switch rule through UI messages.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditOmegaRulePattern",
        &[AceStateValue::Str("reddit.com".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaAddRule",
        &[AceStateValue::Str("proxy".into())],
    )
    .unwrap();
    assert_eq!(
        host.zero_omega().switch_rules("auto_switch")[0]
            .condition
            .condition_pattern(),
        "*.reddit.com"
    );
    assert_eq!(
        host.zero_omega().switch_rules("auto_switch")[0].profile_name,
        "proxy"
    );

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaToggleRuleTarget",
        &[AceStateValue::Int(0)],
    )
    .unwrap();
    assert_eq!(
        host.zero_omega().switch_rules("auto_switch")[0].profile_name,
        "direct"
    );

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaRemoveRule",
        &[AceStateValue::Int(0)],
    )
    .unwrap();
    assert_eq!(host.zero_omega().switch_rules("auto_switch").len(), 2);

    // URL tester through UI messages.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaSelectProfile",
        &[AceStateValue::Str("auto_switch".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditOmegaTestUrl",
        &[AceStateValue::Str("https://www.github.com/".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "OmegaRunTestUrl", &[])
        .unwrap();
    let result = state_str(&rt.states(), "omega_test_result");
    assert!(
        result.contains("SOCKS5"),
        "expected SOCKS5 in omega_test_result, got: {result}"
    );
}
