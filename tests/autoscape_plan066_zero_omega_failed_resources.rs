#[cfg(windows)]
mod common;

use auto_scape::auto_shell::{collect_frame_texts, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
#[cfg(windows)]
use auto_scape::webview_probe::{should_track_failed_network_error, WebViewOutcome};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::io::{Read, Write};
use std::net::TcpStream;
use tempfile::TempDir;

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

#[cfg(windows)]
#[test]
fn plan066_network_error_filter_ignores_canceled_and_client_blocks() {
    assert!(!should_track_failed_network_error(
        true,
        None,
        "net::ERR_CONNECTION_TIMED_OUT"
    ));
    assert!(!should_track_failed_network_error(
        false,
        Some("csp"),
        "net::ERR_BLOCKED_BY_CLIENT"
    ));
    assert!(!should_track_failed_network_error(
        false,
        Some("other"),
        "net::ERR_FAILED"
    ));
    assert!(!should_track_failed_network_error(
        false,
        None,
        "net::ERR_ABORTED"
    ));
    assert!(!should_track_failed_network_error(
        false,
        None,
        "net::ERR_BLOCKED_BY_CLIENT"
    ));
    assert!(!should_track_failed_network_error(
        false,
        None,
        "net::ERR_CACHE_MISS"
    ));
    assert!(!should_track_failed_network_error(false, None, ""));

    assert!(should_track_failed_network_error(
        false,
        None,
        "net::ERR_CONNECTION_TIMED_OUT"
    ));
    assert!(should_track_failed_network_error(
        false,
        None,
        "net::ERR_CONNECTION_RESET"
    ));
    assert!(should_track_failed_network_error(
        false,
        None,
        "net::ERR_NAME_NOT_RESOLVED"
    ));
    assert!(should_track_failed_network_error(
        false,
        None,
        "net::ERR_SSL_PROTOCOL_ERROR"
    ));
}

#[cfg(windows)]
#[test]
fn plan066_host_aggregates_toggles_and_batch_adds_failed_domains() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.zero_omega_activate_profile("auto_switch").unwrap();
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    let tab_id = host.active_tab().id;
    let gen = host.active_tab().nav_generation;

    let mut emit = |host_name: &str, err: &str, times: usize| {
        for _ in 0..times {
            host.apply_webview_outcome(WebViewOutcome::ResourceLoadFailed {
                tab_id,
                generation: gen,
                url: format!("https://{host_name}/asset.png"),
                host: host_name.to_string(),
                error_text: err.to_string(),
            });
        }
    };
    emit("i.redd.it", "net::ERR_CONNECTION_TIMED_OUT", 3);
    emit("styles.redditmedia.com", "net::ERR_CONNECTION_RESET", 2);
    emit("a.redditspace.com", "net::ERR_NAME_NOT_RESOLVED", 5);
    // Already proxied in default auto_switch rules -> default selected=false.
    emit("www.google.com", "net::ERR_CONNECTION_CLOSED", 1);

    let items = host.active_tab_failed_resources();
    assert_eq!(items.len(), 4);
    assert_eq!(host.active_tab_failed_resource_total(), 11);
    assert_eq!(items[0].pattern, "*.redditspace.com");
    assert_eq!(items[0].count, 5);
    assert!(items[0].selected);
    assert_eq!(items[1].pattern, "*.redd.it");
    assert_eq!(items[1].count, 3);
    assert!(items[1].selected);
    assert_eq!(items[2].pattern, "*.redditmedia.com");
    assert_eq!(items[2].count, 2);
    assert!(items[2].selected);
    assert_eq!(items[3].pattern, "*.google.com");
    assert_eq!(items[3].count, 1);
    assert!(!items[3].selected);

    // Sync into AutoUI and open failed-domains checklist view.
    rt.sync_from_host(&host, false).unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("⚠ 11")),
        "expected status-bar warning badge ⚠ 11: {texts:?}"
    );

    rt.dispatch_ui_event(&mut host, false, None, "OpenOmegaFailedView", &[])
        .unwrap();
    assert!(host.omega_popup_open());
    assert!(host.omega_popup_failed_view());
    let mut popup_texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut popup_texts);
    for expected in ["*.redditspace.com", "*.redd.it", "*.redditmedia.com"] {
        assert!(
            popup_texts.iter().any(|t| t.contains(expected)),
            "missing `{expected}` in failed popup view: {popup_texts:?}"
        );
    }

    // Uncheck *.redditmedia.com, then batch add remaining selected domains to proxy.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaToggleFailedDomain",
        &[AceStateValue::Str("*.redditmedia.com".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaAddSelectedFailed",
        &[AceStateValue::Str("proxy".into())],
    )
    .unwrap();

    assert!(!host.omega_popup_open());
    assert_eq!(host.active_tab_failed_domain_count(), 0);
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://a.redditspace.com/x")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://i.redd.it/y.gif")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
    assert_eq!(
        host.zero_omega()
            .resolve_url("auto_switch", "https://styles.redditmedia.com/z.css")
            .unwrap()
            .proxy_directive,
        "DIRECT"
    );
    let pac_resp = http_get_raw(&host.proxy_manager().pac_url().unwrap());
    assert!(pac_resp.contains("redditspace.com"));
    assert!(pac_resp.contains("redd.it"));
    assert!(!pac_resp.contains("redditmedia.com"));
}

#[cfg(windows)]
#[test]
fn plan066_e2e_webview2_captures_failed_subresource_via_cdp() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();

    let server_thread = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Broken Img Page</title></head>
<body>
  <img src="https://broken-cdn.fail.invalid/pic.png" alt="broken">
</body></html>"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let _win_guard = common::real_window_lock();
    let tmp = tempfile::tempdir().unwrap();
    let cfg_dir = tmp.path().join("config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    // Use Direct mode so the test never depends on a local SOCKS5 proxy at 10808.
    std::fs::write(
        cfg_dir.join("proxy.json"),
        r#"{"version":1,"revision":1,"enabled":false,"last_builtin_policy":{"mode":"direct"},"active_policy":{"mode":"direct"},"owner":{"owner":"builtin"}}"#,
    )
    .unwrap();
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let page_url = format!("http://127.0.0.1:{port}/page");
    let script = format!("1:open:{page_url},3:wvwait:Broken Img Page");
    let status = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(&cfg_dir)
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("15000")
        .arg("--min-frames")
        .arg("20")
        .arg("--exit-on-script")
        .current_dir(tmp.path())
        .status()
        .expect("run auto-scape");
    stop.store(true, Ordering::Relaxed);
    let _ = server_thread.join();

    assert!(status.success(), "auto-scape exit {status}");
    let raw = std::fs::read_to_string(&ev_path).unwrap();
    let ev: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let cbs = ev["before_window_close"]["webview_probe"]["callbacks"]
        .as_array()
        .unwrap();
    assert!(
        cbs.iter().any(|c| {
            c["event"] == "ResourceLoadFailed" && c["host"] == "broken-cdn.fail.invalid"
        }),
        "expected ResourceLoadFailed callback for broken-cdn.fail.invalid: {cbs:?}"
    );
}
