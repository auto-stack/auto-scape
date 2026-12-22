#![cfg(windows)]



mod common;
use ace_av::age_package::WidgetViewItem;
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::ResourceBlockPolicy;
use auto_scape::net_request::{default_ad_blocker_rules, NetRequestEngine, CAP_BROWSER_NET_REQUEST};
use auto_scape::webview_probe::{
    compute_web_resource_filters, theme_default_bg_color, WebViewOutcome, WebViewProbeOptions,
};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
};

fn collect_texts(items: &[WidgetViewItem], out: &mut Vec<String>) {
    for item in items {
        match item {
            WidgetViewItem::Element(el) => {
                if let Some(l) = el.label.as_deref() {
                    out.push(l.to_string());
                }
                for (k, v) in &el.properties {
                    if k == "text" || k == "label" {
                        out.push(v.clone());
                    }
                }
                collect_texts(&el.children, out);
            }
            WidgetViewItem::Text(t) => out.push(t.clone()),
            _ => {}
        }
    }
}

#[test]
fn p056_v01_content_loading_makes_webview_visible_before_navigation_completed() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            profile_dir: cfg.path().join("wv-profile"),
            ..Default::default()
        });
    host.new_tab();
    let tab_id = host.active_tab().id;
    let url = "https://stream.example.test/article";
    host.navigate(url).expect("navigate webview url");
    let generation = host.active_tab().nav_generation;

    // Stage 1: Before ContentLoading -> loading view shown, WebView2 still hidden.
    assert!(!host.tab_is_webview_visible(host.active_tab()));
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    let mut texts = Vec::new();
    collect_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("正在加载页面")),
        "expected loading view before ContentLoading, got: {texts:?}"
    );

    // Stage 2: ContentLoading arrives -> WebView2 becomes visible immediately while still pending!
    host.apply_webview_outcome(WebViewOutcome::ContentLoading {
        tab_id,
        generation,
        url: url.to_string(),
    });
    assert!(
        host.tab_is_webview_visible(host.active_tab()),
        "WebView2 must be visible immediately on ContentLoading"
    );
    assert!(
        host.active_tab().pending.is_some(),
        "tab remains pending until NavigationCompleted"
    );

    // Streaming title update from <head> immediately updates the tab title.
    host.apply_webview_outcome(WebViewOutcome::StateUpdated {
        tab_id,
        url: None,
        title: Some("Streaming Article Title".to_string()),
        can_go_back: None,
        can_go_forward: None,
    });
    assert_eq!(host.active_tab().title(), "Streaming Article Title");

    rt.sync_from_host(&host, false).unwrap();
    let mut streaming_texts = Vec::new();
    collect_texts(rt.frame().unwrap().view(), &mut streaming_texts);
    assert!(
        !streaming_texts.iter().any(|t| t.contains("正在加载页面")),
        "pre-TTFB loading view must hide on ContentLoading: {streaming_texts:?}"
    );
    assert!(
        !streaming_texts.iter().any(|t| t == "加载中…"),
        "32px pending banner must stay suppressed while WebView2 streams: {streaming_texts:?}"
    );

    // Stage 3: Final Committed clears pending while keeping WebView2 visible.
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation,
        url: url.to_string(),
        title: "Streaming Article Title".to_string(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert!(host.active_tab().pending.is_none());
    assert!(host.tab_is_webview_visible(host.active_tab()));
}

#[test]
fn p056_v02_streaming_failure_and_stop_revert_visibility() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            profile_dir: cfg.path().join("wv-profile"),
            ..Default::default()
        });

    // Failure after ContentLoading hides WebView2 and displays failure banner.
    host.new_tab();
    let tab_id = host.active_tab().id;
    let url = "https://fail.example.test/";
    host.navigate(url).unwrap();
    let gen = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::ContentLoading {
        tab_id,
        generation: gen,
        url: url.to_string(),
    });
    assert!(host.tab_is_webview_visible(host.active_tab()));

    host.apply_webview_outcome(WebViewOutcome::Failed {
        tab_id,
        generation: gen,
        url: url.to_string(),
        message: "connection reset".to_string(),
        web_error_status: 10,
    });
    assert!(!host.tab_is_webview_visible(host.active_tab()));
    assert!(host.active_tab().failure.is_some());

    // Stop during ContentLoading hides WebView2 cleanly.
    host.new_tab();
    let tab_id2 = host.active_tab().id;
    host.navigate("https://stop.example.test/").unwrap();
    let gen2 = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::ContentLoading {
        tab_id: tab_id2,
        generation: gen2,
        url: "https://stop.example.test/".to_string(),
    });
    assert!(host.tab_is_webview_visible(host.active_tab()));
    let _ = host.stop();
    assert!(!host.tab_is_webview_visible(host.active_tab()));
}

#[test]
fn p056_v03_resource_filter_planner_avoids_wildcard_in_default_mode() {
    let mut eng = NetRequestEngine::new();
    let mut perms = BTreeSet::new();
    perms.insert(CAP_BROWSER_NET_REQUEST.to_string());
    eng.install_plugin_rules("auto.autoscape.adblock", &perms, default_ad_blocker_rules())
        .unwrap();
    let adblock_patterns = eng.active_block_url_filters();
    assert!(!adblock_patterns.is_empty());

    let all_ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL.0;

    // Default privacy shield enabled: exact host filters only, NO ("*", ALL).
    let default_filters =
        compute_web_resource_filters(&ResourceBlockPolicy::default(), true, &adblock_patterns);
    assert!(!default_filters.is_empty());
    assert!(
        !default_filters.iter().any(|(u, c)| u == "*" && *c == all_ctx),
        "default mode must not intercept all URLs: {default_filters:?}"
    );
    assert!(default_filters
        .iter()
        .any(|(u, c)| u == "*://doubleclick.net/*" && *c == all_ctx));
    assert!(default_filters
        .iter()
        .any(|(u, c)| u == "*://*.doubleclick.net/*" && *c == all_ctx));

    // Shield disabled + default policy: zero filters registered.
    let empty_filters =
        compute_web_resource_filters(&ResourceBlockPolicy::default(), false, &adblock_patterns);
    assert!(empty_filters.is_empty());

    // AI fast mode: typed wildcard filters + tracker hosts, still NO ("*", ALL).
    let fast_filters =
        compute_web_resource_filters(&ResourceBlockPolicy::ai_fast(), true, &adblock_patterns);
    assert!(!fast_filters.iter().any(|(u, c)| u == "*" && *c == all_ctx));
    assert!(fast_filters
        .iter()
        .any(|(u, c)| u == "*" && *c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE.0));
    assert!(fast_filters
        .iter()
        .any(|(u, c)| u == "*" && *c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA.0));
    assert!(fast_filters
        .iter()
        .any(|(u, c)| u == "*" && *c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT.0));

    // Custom blocked_patterns falls back to ("*", ALL) to preserve full pattern matching.
    let mut custom = ResourceBlockPolicy::default();
    custom.blocked_patterns.push("/track.php".to_string());
    let fallback = compute_web_resource_filters(&custom, true, &adblock_patterns);
    assert_eq!(fallback, vec![("*".to_string(), all_ctx)]);
}

#[test]
fn p056_v04_theme_default_background_color_matches_dark_light() {
    let dark = theme_default_bg_color(true);
    assert_eq!((dark.A, dark.R, dark.G, dark.B), (255, 0x1c, 0x1f, 0x25));

    let light = theme_default_bg_color(false);
    assert_eq!((light.A, light.R, light.G, light.B), (255, 0xff, 0xff, 0xff));
}

#[test]
fn p056_v05_live_slow_subresource_streams_on_content_loading() {
    let _win_guard = common::real_window_lock();
    // 1x1 transparent PNG.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind slow server");
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);

    std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    std::thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split(' ').nth(1))
                            .unwrap_or("/");
                        if path == "/slow-img" {
                            std::thread::sleep(Duration::from_millis(1200));
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                PNG_1X1.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(PNG_1X1);
                        } else {
                            let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Stream OK</title></head><body><h1>Fast HTML</h1><img src=\"/slow-img\" alt=\"slow\" /></body></html>";
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                        let _ = stream.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let temp = tempfile::Builder::new()
        .prefix("p056-stream-")
        .tempdir()
        .expect("scratch dir");
    let tmp = temp.path();
    let ev_path = tmp.join("evidence.json");
    let url = format!("http://127.0.0.1:{port}/");
    let script = format!("1:open:{url},2:wvwait:Stream OK");
    let out = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--webview-profile")
        .arg(tmp.join("webview2-profile"))
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("12000")
        .arg("--min-frames")
        .arg("6")
        .arg("--exit-on-script")
        .current_dir(tmp)
        .output()
        .expect("run auto-scape p056 probe");

    stop.store(true, Ordering::Relaxed);

    let ev_body = std::fs::read_to_string(&ev_path).unwrap_or_default();
    assert!(
        out.status.success(),
        "p056 probe exited {:?}\nstdout: {}\nstderr: {}\nevidence: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        ev_body
    );
    let ev: serde_json::Value = serde_json::from_str(&ev_body).unwrap();
    let before = &ev["before_window_close"];
    let errors = before["errors"].as_array().unwrap();
    assert!(errors.is_empty(), "unexpected host errors: {errors:?}");

    let probe = &before["webview_probe"];
    let callbacks = probe["callbacks"].as_array().unwrap();
    let cl_idx = callbacks
        .iter()
        .position(|e| e["event"] == "ContentLoading")
        .unwrap_or_else(|| panic!("missing ContentLoading callback: {callbacks:?}"));
    let nc_idx = callbacks
        .iter()
        .position(|e| e["event"] == "NavigationCompleted")
        .unwrap_or_else(|| panic!("missing NavigationCompleted callback: {callbacks:?}"));
    assert!(
        cl_idx < nc_idx,
        "ContentLoading ({cl_idx}) must precede NavigationCompleted ({nc_idx}): {callbacks:?}"
    );

    let bounds = probe["bounds_history"].as_array().unwrap();
    assert!(
        bounds.iter().any(|b| b["active_is_webview"] == true),
        "bounds_history must record active_is_webview: true during streaming: {bounds:?}"
    );

    // Subresource /slow-img should be short-circuited out of response_metadata.
    let meta = probe["response_metadata"].as_array().unwrap();
    assert!(
        !meta
            .iter()
            .any(|m| m["url"].as_str().is_some_and(|u| u.ends_with("/slow-img"))),
        "subresource /slow-img should not bloat response_metadata: {meta:?}"
    );

    assert_eq!(ev["webview_probe"]["closed_cleanly"], true);
    assert_eq!(ev["webview_probe"]["live_controllers"], 0);
}
