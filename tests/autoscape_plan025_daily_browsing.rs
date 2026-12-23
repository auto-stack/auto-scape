#![cfg(windows)]

use auto_ape::av::compile_text_str_abc;
use auto_ape::store::pack_apepkg;
use auto_scape::adp::DualKernelDevToolsOutcome;
use auto_scape::auto_shell::{
    collect_frame_texts, render_outlet_content, AutoShellRuntime,
};
use auto_scape::browser_shell::{
    resolve_address_with_search, resolve_address_with_webview, resolve_fixture_root,
    AutoscapeHost, ShellAppKind, SHELL_ADDRESS_BLANK,
};
use auto_scape::daily_browsing::{OmniboxSuggestionKind, SearchEngine};
use auto_scape::webview_probe::WebViewProbeOptions;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

fn enable_dummy_webview(host: AutoscapeHost, cfg: &std::path::Path) -> AutoscapeHost {
    host.with_webview_probe(WebViewProbeOptions {
        enabled: true,
        desktop_mode: false,
        probe_mode: true,
        profile_dir: cfg.join("wv-profile"),
        runtime_dir: None,
        spki_pin: None,
        proxy_args: Vec::new(),
    })
}

fn tool_at_source() -> &'static [u8] {
    br#"fn main(input str) str {
    return "{\"title\":\"Mini Tool\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"hello from ape outlet\"},{\"kind\":\"button\",\"label\":\"Ping\",\"action\":\"ping\"}]}}"
}"#
}

fn tool_pac_abc() -> &'static str {
    r#"{
  schema: "ape.plugin/v2"
  id: "acme.minitool"
  version: "1.0.0"
  host: "autoscape"
  permissions: ["ui.render", "code.abc"]
  contributes: [
    { id: "mini-tab", point: "ui.editor_tab/v1", payload: "abc", file: "mini.abc" }
  ]
}"#
}

fn step_until_committed(host: &mut AutoscapeHost, expected: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if host.active_tab().committed_address() == Some(expected) && host.active_tab().pending.is_none() {
            return;
        }
        host.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(
        host.active_tab().committed_address(),
        Some(expected),
        "errors={:?} failure={:?} pending={}",
        host.errors,
        host.active_tab().failure,
        host.active_tab().pending.is_some()
    );
    assert!(host.active_tab().pending.is_none(), "navigation still pending for {expected}");
}

#[test]
fn p025_v01_undo_close_tab_and_tab_cycling() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());

    // Tab 0 = Gallery
    host.new_tab(); // Tab 1 = about:blank
    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    step_until_committed(&mut host, "app://auto.demo.counter/");
    host.new_tab();
    host.navigate("app://auto.demo.clock/").unwrap();
    step_until_committed(&mut host, "app://auto.demo.clock/");
    assert_eq!(host.tabs().len(), 4);

    // Tab cycling wraps cleanly both ways.
    assert_eq!(host.active_index(), 3);
    host.select_next_tab();
    assert_eq!(host.active_index(), 0);
    host.select_prev_tab();
    assert_eq!(host.active_index(), 3);

    // Closing about:blank must NOT enter closed_tabs stack.
    host.close_tab(1).unwrap();
    assert_eq!(host.closed_tabs_len(), 0);

    // Close Counter then Clock -> LIFO reopen restores Clock first, then Counter.
    host.close_tab(1).unwrap(); // Counter
    host.close_tab(1).unwrap(); // Clock
    assert_eq!(host.closed_tabs_len(), 2);

    host.reopen_closed_tab().unwrap();
    step_until_committed(&mut host, "app://auto.demo.clock/");
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.clock/")
    );

    host.reopen_closed_tab().unwrap();
    step_until_committed(&mut host, "app://auto.demo.counter/");
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );
    assert_eq!(host.closed_tabs_len(), 0);
    assert!(host.reopen_closed_tab().is_err());

    host.close_all().unwrap();
}

#[test]
fn p025_v02_search_engine_persistence_and_omnibox_suggestions() {
    let cfg = TempDir::new().unwrap();
    let mut host = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );
    let apps = host.apps();

    // Strict resolver contract remains unchanged.
    assert!(resolve_address_with_webview("rust webview2", apps, true).is_err());
    assert!(resolve_address_with_search("http://", apps, true, Some(&SearchEngine::Bing)).is_err());
    assert!(resolve_address_with_search(
        "javascript:alert(1)",
        apps,
        true,
        Some(&SearchEngine::Bing)
    )
    .is_err());
    assert!(resolve_address_with_search(
        "app://unregistered.app/",
        apps,
        true,
        Some(&SearchEngine::Bing)
    )
    .is_err());

    // Plain queries route to the configured search engine.
    let target = resolve_address_with_search(
        "rust 中文",
        apps,
        true,
        Some(&SearchEngine::Google),
    )
    .expect("plain query should route to search");
    assert!(matches!(target.kind, ShellAppKind::WebView));
    assert!(target
        .canonical
        .starts_with("https://www.google.com/search?q=rust%20"));

    // Persistence across restart.
    host.set_search_engine(SearchEngine::Bing);
    assert_eq!(host.search_engine().key(), "bing");
    host.close_all().unwrap();

    let mut host2 = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );
    assert_eq!(host2.search_engine().key(), "bing");

    // Autocomplete combines catalog + search fallback.
    host2.update_omnibox_query("counter");
    let suggs = host2.omnibox_suggestions();
    assert!(suggs.iter().any(|s| s.target == "app://auto.demo.counter/"));
    assert!(suggs.iter().any(|s| s.kind == OmniboxSuggestionKind::Search));

    let counter_idx = suggs
        .iter()
        .position(|s| s.target == "app://auto.demo.counter/")
        .unwrap();
    host2.pick_omnibox_suggestion(counter_idx).unwrap();
    step_until_committed(&mut host2, "app://auto.demo.counter/");
    assert_eq!(
        host2.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );
    assert!(host2.omnibox_suggestions().is_empty());

    host2.close_all().unwrap();
}

#[test]
fn p025_v03_per_origin_zoom_isolation_and_persistence() {
    let cfg = TempDir::new().unwrap();
    let mut host = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );

    assert_eq!(host.current_zoom_percent(), 100);
    assert_eq!(host.zoom_in(), 110);
    assert_eq!(host.zoom_in(), 125);
    assert_eq!(host.current_zoom_percent(), 125);

    // Switching to another app origin keeps its own default zoom (100%).
    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    step_until_committed(&mut host, "app://auto.demo.counter/");
    assert_eq!(host.current_zoom_percent(), 100);
    assert_eq!(host.zoom_out(), 90);
    host.close_all().unwrap();

    // Persistence verified across restart.
    let mut host2 = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    assert_eq!(host2.current_zoom_percent(), 125); // Gallery tab
    assert_eq!(host2.zoom_reset(), 100);
    host2.new_tab();
    host2.navigate("app://auto.demo.counter/").unwrap();
    step_until_committed(&mut host2, "app://auto.demo.counter/");
    assert_eq!(host2.current_zoom_percent(), 90);
    host2.close_all().unwrap();
}

#[test]
fn p025_v04_find_in_page_and_escape_dismissal() {
    let cfg = TempDir::new().unwrap();
    let mut host = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );

    // Navigate explicitly to Gallery catalog (which contains Counter and Clock).
    host.navigate("app://auto.gallery/").unwrap();
    step_until_committed(&mut host, "app://auto.gallery/");
    host.open_find();
    assert!(host.find_state().open);
    host.set_find_query("Counter");
    let total = host.find_state().total_matches;
    assert!(total >= 1, "expected Counter match in Gallery");
    assert_eq!(host.find_state().active_match, 1);
    host.find_next();
    if total > 1 {
        assert_eq!(host.find_state().active_match, 2);
    } else {
        assert_eq!(host.find_state().active_match, 1);
    }
    host.find_prev();
    assert_eq!(host.find_state().active_match, 1);

    // Escape closes find bar cleanly.
    assert!(host.escape_overlay());
    assert!(!host.find_state().open);

    // Native app:// tab also finds in rendered session texts.
    host.navigate("app://auto.demo.counter/").unwrap();
    step_until_committed(&mut host, "app://auto.demo.counter/");
    let find_start = Instant::now();
    loop {
        host.set_find_query("Counter");
        if host.find_state().total_matches >= 1 {
            break;
        }
        assert!(find_start.elapsed() < Duration::from_secs(10), "Counter find texts not ready: errors={:?}", host.errors);
        host.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(host.find_state().total_matches >= 1);

    // WebView tab handles FindResult callback cleanly.
    let tid = host.active_tab().id;
    host.apply_find_result_for_test(tid, "Counter".to_string(), 3, true);
    assert_eq!(host.find_state().total_matches, 3);
    assert_eq!(host.find_state().summary(), "2 / 3");

    host.close_all().unwrap();
}

#[test]
fn p025_v05_shell_ui_wiring_proxy_extensions_and_devtools() {
    let pkg_dir = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect(".at shell must compile");

    // Verify new region/menu labels exist in compiled `.at` shell.
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("Gallery")));

    // Proxy panel + builtin mode switching via `.at` messages.
    rt.dispatch_ui_event(&mut host, false, None, "OpenProxyPanel", &[])
        .unwrap();
    assert!(host.proxy_panel_open());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "ApplyProxyMode",
        &[AceStateValue::Str("system".into())],
    )
    .unwrap();
    assert!(host.proxy_panel_status().contains("system"));
    rt.dispatch_ui_event(&mut host, false, None, "EscapeOverlay", &[])
        .unwrap();
    assert!(!host.proxy_panel_open());

    // Install APE plugin, open Extensions panel, launch tool tab, and verify `<outlet>` renders it.
    let abc = compile_text_str_abc(tool_at_source()).unwrap();
    let dec = pkg_dir.path().join("mini.pac.at");
    let pay = pkg_dir.path().join("mini_pay");
    fs::create_dir_all(&pay).unwrap();
    fs::write(&dec, tool_pac_abc()).unwrap();
    fs::write(pay.join("mini.abc"), &abc).unwrap();
    let apkg = pkg_dir.path().join("mini.apepkg");
    pack_apepkg(&dec, &pay, &apkg).unwrap();
    host.ape_host_mut().install_package(&apkg).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "OpenExtensionsPanel", &[])
        .unwrap();
    assert!(host.extensions_panel_open());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OpenExtensionTab",
        &[AceStateValue::Str("acme.minitool".into())],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        host.poll_ape_updates();
        if let Some(ShellAppKind::ApeToolTab { ape_tab_id, .. }) =
            host.active_tab().committed.as_ref().map(|p| &p.target.kind)
        {
            if host
                .ape_host()
                .tab_snapshot(ape_tab_id)
                .is_some_and(|s| s.view.is_some())
            {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let outlet_view = render_outlet_content(&host, rt.revision());
    let rendered = format!("{outlet_view:?}");
    assert!(
        rendered.contains("hello from ape outlet"),
        "expected APE tool tab inside <outlet>, got: {rendered}"
    );

    // Dual-kernel DevTools opens built-in 6-domain ADP panel when no DevTools plugin installed.
    let outcome = host.open_devtools_entry().unwrap();
    assert!(matches!(
        outcome,
        DualKernelDevToolsOutcome::NativeAdp {
            ape_tab_id: None,
            ..
        }
    ));
    assert!(host.devtools_panel_open());
    for dom in ["elements", "console", "state", "network", "profiler", "application"] {
        host.select_devtools_domain(dom);
        assert_eq!(host.devtools_domain(), dom);
        assert!(!host.devtools_snapshot_json().is_empty());
    }
    assert!(host.escape_overlay());
    assert!(!host.devtools_panel_open());

    // Start page address preserved on NewTab.
    host.new_tab();
    assert_eq!(
        host.active_tab().committed_address(),
        Some(auto_scape::browser_shell::SHELL_ADDRESS_START)
    );

    host.close_all().unwrap();
}
