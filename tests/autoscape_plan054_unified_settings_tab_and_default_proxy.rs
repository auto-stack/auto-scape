use auto_scape::auto_shell::{collect_frame_texts, AutoShellRuntime};
use auto_scape::browser_shell::{
    resolve_fixture_root, AutoscapeHost, SHELL_ADDRESS_SETTINGS, SHELL_ADDRESS_SETTINGS_PROXY,
};
use auto_scape::proxy_manager::{default_proxy_config, ProxyConfig, ProxyScheme};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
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

#[test]
fn plan054_default_socks5_10808_proxy_and_restore_button() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    assert!(host.proxy_enabled());
    assert_eq!(host.proxy_manager().active_policy(), &default_proxy_config());
    assert_eq!(host.proxy_badge(), "代理: SOCKS5");
    assert_eq!(host.proxy_configured_host_port(), "127.0.0.1:10808");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec![
            "--proxy-server=socks5://127.0.0.1:10808",
            "--proxy-bypass-list=localhost;127.0.0.1",
        ]
    );
    let omega_resolved = host
        .zero_omega()
        .resolve_url("proxy", "https://www.google.com/")
        .expect("default zero_omega proxy profile resolves");
    assert_eq!(omega_resolved.proxy_directive, "SOCKS5 127.0.0.1:10808");

    // Switching away and applying "default" restores SOCKS5 127.0.0.1:10808.
    host.apply_builtin_proxy_mode("direct", "")
        .expect("switch to direct");
    assert_eq!(host.proxy_manager().active_policy(), &ProxyConfig::Direct);

    host.apply_builtin_proxy_mode("default", "")
        .expect("restore default proxy");
    match host.proxy_manager().active_policy() {
        ProxyConfig::Fixed { endpoint, bypass_list } => {
            assert_eq!(endpoint.scheme, ProxyScheme::Socks5);
            assert_eq!(endpoint.host, "127.0.0.1");
            assert_eq!(endpoint.port, 10808);
            assert!(bypass_list.contains(&"localhost".to_string()));
            assert!(bypass_list.contains(&"127.0.0.1".to_string()));
        }
        other => panic!("expected default Fixed SOCKS5 policy, got: {other:?}"),
    }
}

#[test]
fn plan054_proxy_and_extensions_open_and_reuse_settings_tab() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    assert_eq!(host.tabs().len(), 1);

    host.open_proxy_panel();
    assert_eq!(host.tabs().len(), 2, "must open a dedicated Settings tab");
    assert_eq!(
        host.active_tab().committed_address(),
        Some(SHELL_ADDRESS_SETTINGS)
    );
    assert_eq!(host.settings_section(), "proxy");
    assert!(host.proxy_panel_open());
    assert!(!host.extensions_panel_open());

    host.open_extensions_panel();
    assert_eq!(host.tabs().len(), 2, "must reuse the existing Settings tab");
    assert_eq!(host.settings_section(), "extensions");
    assert!(!host.proxy_panel_open());
    assert!(host.extensions_panel_open());

    // Navigating via settings section alias switches section inside the tab.
    host.navigate(SHELL_ADDRESS_SETTINGS_PROXY)
        .expect("navigate to settings proxy alias");
    host.step();
    assert_eq!(host.settings_section(), "proxy");
    assert!(host.proxy_panel_open());
}

#[test]
fn plan054_navigation_from_proxy_settings_tab_replaces_it_without_overlay() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile unified app.at");

    host.open_proxy_panel();
    rt.sync_from_host(&host, false).unwrap();
    assert!(state_bool(&rt.states(), "show_settings"));
    assert_eq!(state_str(&rt.states(), "settings_section"), "proxy");

    // Navigating to an app page immediately leaves Settings.
    host.navigate("app://auto.demo.counter/")
        .expect("navigate away from settings");
    host.step();
    rt.sync_from_host(&host, false).unwrap();
    assert!(!host.proxy_panel_open());
    assert!(!state_bool(&rt.states(), "show_settings"));
    assert_eq!(
        host.active_tab().display_address(),
        Some("app://auto.demo.counter/")
    );

    // Re-open Proxy settings and navigate to an external URL (e.g. google.com).
    host.open_proxy_panel();
    assert!(host.proxy_panel_open());
    let _ = host.navigate_omnibox("https://www.google.com/");
    rt.sync_from_host(&host, false).unwrap();
    assert_eq!(
        host.active_tab().display_address(),
        Some("https://www.google.com/")
    );
    if host.active_tab().pending.is_some() {
        assert!(!host.proxy_panel_open());
        assert!(!state_bool(&rt.states(), "show_settings"));
    }
}

#[test]
fn plan054_unified_settings_tab_ui_sections_and_escape_close() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    rt.dispatch_ui_event(&mut host, false, None, "OpenProxyPanel", &[])
        .unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    for section_label in ["常规与 AI", "网络与代理", "扩展与工具", "隐私与数据", "站点权限"]
    {
        assert!(
            texts.iter().any(|t| t == section_label),
            "missing section tab `{section_label}` in Settings tab: {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|t| t.contains("127.0.0.1:10808")),
        "expected default SOCKS5 127.0.0.1:10808 preset button: {texts:?}"
    );

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SelectSettingsSection",
        &[AceStateValue::Str("general".into())],
    )
    .unwrap();
    assert_eq!(host.settings_section(), "general");
    assert_eq!(state_str(&rt.states(), "settings_section"), "general");

    // Back to proxy and verify EscapeOverlay closes the dedicated Settings tab.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SelectSettingsSection",
        &[AceStateValue::Str("proxy".into())],
    )
    .unwrap();
    assert!(host.proxy_panel_open());
    rt.dispatch_ui_event(&mut host, false, None, "EscapeOverlay", &[])
        .unwrap();
    assert!(!host.proxy_panel_open());
    assert_eq!(host.tabs().len(), 1, "closing Settings tab returns to Gallery");
}
