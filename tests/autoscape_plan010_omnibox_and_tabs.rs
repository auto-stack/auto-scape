#![cfg(windows)]

use ace_av::age_package::WidgetViewItem;
use auto_scape::auto_shell::{find_frame_event, AutoShellRuntime};
use auto_scape::browser_shell::{
    resolve_address_with_webview, resolve_fixture_root, AutoscapeHost, ShellAppKind,
    SHELL_ADDRESS_BLANK,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::path::PathBuf;
use std::time::Instant;

const ICON_PLUS: &str = "\u{EE01}plus\u{EE02}\u{EE03}新建页签";
const ICON_APP: &str = "\u{EE01}box\u{EE02}\u{EE03}Auto 原生应用";
const ICON_BLANK: &str = "\u{EE01}globe\u{EE02}\u{EE03}空白页 (about:blank)";
const ICON_HTTPS: &str = "\u{EE01}lock\u{EE02}\u{EE03}安全网页 (HTTPS)";
const ICON_HTTP: &str = "\u{EE01}alert-triangle\u{EE02}\u{EE03}不安全连接 (HTTP)";

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p010-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

fn state_str(rt: &AutoShellRuntime, key: &str) -> Option<String> {
    rt.states().into_iter().find_map(|(k, v)| match (k == key, v) {
        (true, AceStateValue::Str(s)) => Some(s),
        _ => None,
    })
}

fn state_bool(rt: &AutoShellRuntime, key: &str) -> Option<bool> {
    rt.states().into_iter().find_map(|(k, v)| match (k == key, v) {
        (true, AceStateValue::Bool(b)) => Some(b),
        _ => None,
    })
}

fn prop_value<'a>(el: &'a ace_av::age_package::WidgetElement, key: &str) -> Option<&'a str> {
    el.properties
        .iter()
        .rev()
        .find_map(|(k, v)| (k == key).then_some(v.as_str()))
}

fn has_element_label(items: &[WidgetViewItem], label: &str) -> bool {
    items.iter().any(|item| match item {
        WidgetViewItem::Element(el) => {
            el.label.as_deref() == Some(label) || has_element_label(&el.children, label)
        }
        _ => false,
    })
}

#[test]
fn p010_v01_startup_gallery_and_blank_new_tab() {
    let started = Instant::now();
    let dir = scratch("v01");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    assert_eq!(
        host.active_tab().committed_address(),
        Some(auto_scape::browser_shell::SHELL_ADDRESS_START)
    );
    assert_eq!(state_str(&rt, "address_scheme").as_deref(), Some("start"));
    assert_eq!(state_bool(&rt, "show_start"), Some(true));
    assert_eq!(state_bool(&rt, "show_gallery"), Some(false));

    let frame = rt.frame().unwrap();
    let plus = find_frame_event(frame.view(), "onclick", "NewTab", Some(ICON_PLUS))
        .expect("NewTab button")
        .clone();
    rt.dispatch_ui_event(&mut host, false, Some(frame.revision), &plus.message, &[])
        .unwrap();

    assert_eq!(host.tabs().len(), 2);
    assert_eq!(host.active_index(), 1);
    assert_eq!(
        host.active_tab().committed_address(),
        Some(auto_scape::browser_shell::SHELL_ADDRESS_START)
    );
    assert_eq!(host.active_tab().title(), "新标签页");
    assert_eq!(host.session_host().metrics.loads, 0);
    assert!(rt.take_focus_pending(), "new tab focuses address bar");
    assert_eq!(state_str(&rt, "address_scheme").as_deref(), Some("start"));
    assert_eq!(state_bool(&rt, "show_start"), Some(true));
    assert_eq!(state_bool(&rt, "show_gallery"), Some(false));
    assert_eq!(state_bool(&rt, "show_outlet"), Some(false));

    let fav_err = host.add_favorite().expect_err("about:start cannot be bookmarked");
    assert!(fav_err.contains("about:start"), "{fav_err}");

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditAddress",
        &[AceStateValue::Str("about:blank".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SubmitAddress", &[])
        .unwrap();
    host.step();
    assert_eq!(
        host.active_tab().committed_address(),
        Some(SHELL_ADDRESS_BLANK)
    );
    assert_eq!(state_str(&rt, "address_scheme").as_deref(), Some("blank"));
    assert!(has_element_label(rt.frame().unwrap().view(), ICON_BLANK));

    // Explicit Gallery navigation still works cleanly.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditAddress",
        &[AceStateValue::Str("app://auto.gallery/".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SubmitAddress", &[])
        .unwrap();
    host.step();
    rt.sync_from_host(&mut host, false).unwrap();
    assert_eq!(state_bool(&rt, "show_gallery"), Some(true));
    assert!(has_element_label(rt.frame().unwrap().view(), ICON_APP));

    host.close_all().unwrap();
    eprintln!(
        "p010_v01_startup_gallery_and_blank_new_tab elapsed: {:?}",
        started.elapsed()
    );
}

#[test]
fn p010_v02_active_tab_equal_height_style() {
    let started = Instant::now();
    let dir = scratch("v02");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf());
    host.new_tab();
    let rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    let frame = rt.frame().unwrap();

    let root = match &frame.view()[0] {
        WidgetViewItem::Element(el) => el,
        _ => panic!("expected root element"),
    };
    let tab_strip = match &root.children[0] {
        WidgetViewItem::Element(el) => el,
        _ => panic!("expected tab strip row"),
    };
    let tab_rows: Vec<_> = tab_strip
        .children
        .iter()
        .filter_map(|item| match item {
            WidgetViewItem::Element(el)
                if el.tag == "row"
                    && prop_value(el, "style").is_some_and(|s| s.contains("rounded-md")) =>
            {
                Some(el)
            }
            _ => None,
        })
        .collect();
    assert_eq!(tab_rows.len(), 2, "expected two tab rows");

    let inactive_style = prop_value(tab_rows[0], "style").expect("inactive style");
    let active_style = prop_value(tab_rows[1], "style").expect("active style");
    assert!(inactive_style.contains("h-8") && inactive_style.contains("rounded-md"));
    assert!(
        active_style.contains("h-8") && active_style.contains("rounded-md"),
        "active tab keeps identical h-8 rounded-md geometry: {active_style}"
    );
    assert!(
        !active_style.contains("border-l-3") && !active_style.contains("rounded-r-md"),
        "active tab must not use tall left border: {active_style}"
    );

    host.close_all().unwrap();
    eprintln!(
        "p010_v02_active_tab_equal_height_style elapsed: {:?}",
        started.elapsed()
    );
}

#[test]
fn p010_v03_bare_domain_completion_and_protocol_badges() {
    let started = Instant::now();
    let dir = scratch("v03");
    let host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf());
    let apps = host.apps();

    let bili = resolve_address_with_webview("bilibili.com", apps, true).expect("bare domain");
    assert!(matches!(bili.kind, ShellAppKind::WebView));
    assert_eq!(bili.canonical, "https://bilibili.com/");

    let gh = resolve_address_with_webview("github.com/readest/readest", apps, true)
        .expect("bare domain with path");
    assert!(matches!(gh.kind, ShellAppKind::WebView));
    assert_eq!(gh.canonical, "https://github.com/readest/readest");

    let local = resolve_address_with_webview("localhost:8080/test", apps, true)
        .expect("localhost with port");
    assert!(matches!(local.kind, ShellAppKind::WebView));
    assert_eq!(local.canonical, "https://localhost:8080/test");

    let ip = resolve_address_with_webview("127.0.0.1:8080", apps, true).expect("ip with port");
    assert!(matches!(ip.kind, ShellAppKind::WebView));
    assert_eq!(ip.canonical, "https://127.0.0.1:8080/");

    let plain_http =
        resolve_address_with_webview("http://example.com", apps, true).expect("explicit http");
    assert!(matches!(plain_http.kind, ShellAppKind::WebView));
    assert_eq!(plain_http.canonical, "http://example.com/");

    let add =
        resolve_address_with_webview("add://example.com/doc", apps, true).expect("explicit add");
    assert!(matches!(add.kind, ShellAppKind::WebDoc));

    let counter = resolve_address_with_webview("Counter", apps, true).expect("registered app");
    assert_eq!(counter.canonical, "app://auto.demo.counter/");

    let by_id =
        resolve_address_with_webview("auto.demo.clock", apps, true).expect("bare app identity");
    assert_eq!(by_id.canonical, "app://auto.demo.clock/");

    let blank = resolve_address_with_webview("about:blank", apps, true).expect("about:blank");
    assert!(matches!(blank.kind, ShellAppKind::Blank));
    assert_eq!(blank.canonical, SHELL_ADDRESS_BLANK);

    // Non-webview mode preserves strict app:// refusal for bare domains.
    assert!(resolve_address_with_webview("bilibili.com", apps, false).is_err());

    // Verify `.at` omnibox badge icons for https / http / app / blank.
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    rt.dispatch_ui_event(
        &mut AutoscapeHost::with_roots(fixture_root(), dir.path().join("cfg2")),
        false,
        None,
        "SyncNav",
        &[
            AceStateValue::Int(0),
            AceStateValue::Str("https://bilibili.com/".into()),
            AceStateValue::Bool(false),
            AceStateValue::Str(String::new()),
            AceStateValue::Str("安全网页 https://bilibili.com/".into()),
            AceStateValue::Bool(true),
            AceStateValue::Bool(false),
            AceStateValue::Bool(false),
            AceStateValue::Str("https".into()),
            AceStateValue::Bool(false),
        ],
    )
    .unwrap();
    assert!(has_element_label(rt.frame().unwrap().view(), ICON_HTTPS));

    rt.dispatch_ui_event(
        &mut AutoscapeHost::with_roots(fixture_root(), dir.path().join("cfg3")),
        false,
        None,
        "SyncNav",
        &[
            AceStateValue::Int(0),
            AceStateValue::Str("http://example.com/".into()),
            AceStateValue::Bool(false),
            AceStateValue::Str(String::new()),
            AceStateValue::Str("不安全 · 网页 http://example.com/".into()),
            AceStateValue::Bool(true),
            AceStateValue::Bool(false),
            AceStateValue::Bool(false),
            AceStateValue::Str("http".into()),
            AceStateValue::Bool(false),
        ],
    )
    .unwrap();
    assert!(has_element_label(rt.frame().unwrap().view(), ICON_HTTP));

    eprintln!(
        "p010_v03_bare_domain_completion_and_protocol_badges elapsed: {:?}",
        started.elapsed()
    );
}
