use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use auto_scape::auto_shell::{
    format_status_line_display, AutoShellRuntime, MAX_STATUS_LINE_UNITS,
};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::proxy_manager::{probe_local_proxy_protocol, ProxyConfig, ProxyScheme};
use auto_scape::webview_probe::WebViewOutcome;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use tempfile::TempDir;

fn visual_units(s: &str) -> usize {
    s.chars().map(|ch| if ch.is_ascii() { 1 } else { 2 }).sum()
}

fn state_str(states: &[(String, AceStateValue)], name: &str) -> String {
    states
        .iter()
        .find_map(|(k, v)| match (k == name, v) {
            (true, AceStateValue::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn spawn_socks5_mock_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback SOCKS5 mock");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut greeting = [0u8; 3];
            let _ = stream.read_exact(&mut greeting);
            if greeting[0] == 0x05 {
                let _ = stream.write_all(&[0x05, 0x00]);
            }
        }
    });
    (port, handle)
}

fn spawn_http_mock_server() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback HTTP mock");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 64];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        }
    });
    (port, handle)
}

#[test]
fn plan053_status_line_display_truncation() {
    let short = "就绪";
    assert_eq!(format_status_line_display(short, false), short);

    let long_err = "错误: WebView2 navigation failed (ERROR_HTTP_INVALID_SERVER_RESPONSE, status 8): https://www.google.com/";
    let truncated = format_status_line_display(long_err, false);
    assert!(
        truncated.ends_with("..."),
        "expected trailing '...', got: {truncated}"
    );
    assert!(
        !truncated.contains('\u{EE03}'),
        "status_line must not contain EE03 tooltip escape: {truncated:?}"
    );
    assert!(
        visual_units(&truncated) <= MAX_STATUS_LINE_UNITS,
        "visual units {} exceeded {MAX_STATUS_LINE_UNITS}: {truncated}",
        visual_units(&truncated)
    );

    let cjk = "加载中: 这是一个非常非常非常长的中文错误消息用来测试截断边界";
    let cjk_trunc = format_status_line_display(cjk, false);
    assert!(cjk_trunc.ends_with("..."));
    assert!(visual_units(&cjk_trunc) <= MAX_STATUS_LINE_UNITS);

    let narrow_trunc = format_status_line_display(long_err, true);
    assert!(narrow_trunc.ends_with("..."));
    assert!(
        visual_units(&narrow_trunc) <= 18,
        "narrow visual units {} exceeded 18: {narrow_trunc}",
        visual_units(&narrow_trunc)
    );
}

#[test]
fn plan053_failed_url_retained_on_blank_tab_display_address() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    host.new_tab();
    assert_eq!(
        host.active_tab().committed_address(),
        Some(auto_scape::browser_shell::SHELL_ADDRESS_START)
    );

    let failed_url = "https://www.google.com/";
    if host.navigate_omnibox(failed_url).is_ok() {
        let tab_id = host.active_tab().id;
        let generation = host
            .active_tab()
            .pending
            .as_ref()
            .expect("pending webview navigation")
            .generation;
        host.apply_webview_outcome(WebViewOutcome::Failed {
            tab_id,
            generation,
            url: failed_url.to_string(),
            message: format!(
                "WebView2 navigation failed (ERROR_HTTP_INVALID_SERVER_RESPONSE, status 8): {failed_url}"
            ),
            web_error_status: 8,
        });
    }

    let tab = host.active_tab();
    assert_eq!(
        tab.committed_address(),
        Some(auto_scape::browser_shell::SHELL_ADDRESS_START),
        "committed_address must remain about:start on failure"
    );
    assert_eq!(
        tab.display_address(),
        Some(failed_url),
        "display_address must retain failed URL on blank tab"
    );
    assert!(
        host.status_line().contains(failed_url),
        "raw host.status_line() must remain untruncated: {}",
        host.status_line()
    );
}

#[test]
fn plan053_loopback_socks5_probe_and_auto_upgrade() {
    // Non-loopback host returns None immediately.
    assert_eq!(probe_local_proxy_protocol("example.com", 10808), None);

    let (socks_port, socks_thread) = spawn_socks5_mock_server();
    assert_eq!(
        probe_local_proxy_protocol("127.0.0.1", socks_port),
        Some(ProxyScheme::Socks5)
    );
    let _ = socks_thread.join();

    // Auto-upgrade in apply_builtin_proxy_mode("http", ...) against loopback SOCKS5.
    let (socks_port2, socks_thread2) = spawn_socks5_mock_server();
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let hp = format!("127.0.0.1:{socks_port2}");
    host.apply_builtin_proxy_mode("http", &hp)
        .expect("apply http mode with auto-upgrade");
    let _ = socks_thread2.join();

    match host.proxy_manager().active_policy() {
        ProxyConfig::Fixed { endpoint, .. } => {
            assert_eq!(endpoint.scheme, ProxyScheme::Socks5);
            assert_eq!(endpoint.host, "127.0.0.1");
            assert_eq!(endpoint.port, socks_port2);
        }
        other => panic!("expected Fixed SOCKS5 policy, got: {other:?}"),
    }
    assert_eq!(host.proxy_configured_host_port(), hp);
    assert!(
        host.proxy_panel_status().contains("SOCKS5"),
        "expected SOCKS5 auto-detect notice in proxy_panel_status: {}",
        host.proxy_panel_status()
    );

    // Non-SOCKS5 listener stays HTTP.
    let (http_port, http_thread) = spawn_http_mock_server();
    let http_hp = format!("127.0.0.1:{http_port}");
    host.apply_builtin_proxy_mode("http", &http_hp)
        .expect("apply http mode against HTTP server");
    let _ = http_thread.join();

    match host.proxy_manager().active_policy() {
        ProxyConfig::Fixed { endpoint, .. } => {
            assert_eq!(endpoint.scheme, ProxyScheme::Http);
            assert_eq!(endpoint.port, http_port);
        }
        other => panic!("expected Fixed HTTP policy, got: {other:?}"),
    }
    assert_eq!(host.proxy_configured_host_port(), http_hp);
}

#[test]
fn plan053_auto_shell_sync_proxy_quick_endpoint_hint_and_dirty_guard() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.apply_builtin_proxy_mode("socks5", "127.0.0.1:10808")
        .expect("configure socks5 endpoint");

    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");
    assert_eq!(state_str(&rt.states(), "proxy_input"), "127.0.0.1:10808");

    // Host endpoint updates before user edits -> proxy_input follows persisted config.
    host.apply_builtin_proxy_mode("socks5", "127.0.0.1:10809")
        .expect("update socks5 endpoint");
    rt.sync_from_host(&host, false).expect("sync updated endpoint");
    assert_eq!(state_str(&rt.states(), "proxy_input"), "127.0.0.1:10809");

    // Once user edits proxy_input, subsequent host syncs must NOT overwrite user's draft.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditProxyInput",
        &[AceStateValue::Str("127.0.0.1:20808".into())],
    )
    .expect("edit proxy_input");
    assert_eq!(state_str(&rt.states(), "proxy_input"), "127.0.0.1:20808");

    host.apply_builtin_proxy_mode("socks5", "127.0.0.1:10810")
        .expect("update endpoint again");
    rt.sync_from_host(&host, false).expect("sync must keep dirty draft");
    assert_eq!(state_str(&rt.states(), "proxy_input"), "127.0.0.1:20808");
}
