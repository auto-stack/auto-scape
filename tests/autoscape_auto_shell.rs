#![cfg(windows)]

use ace_av::age_package::{WidgetElement, WidgetViewItem};
use ase_m0::autoweb::sha256_hex;
use auto_scape::auto_shell::{
    collect_frame_texts, find_frame_event, install_auto_shell, project_auto_view,
    render_outlet_content, AutoShellRuntime, AutoscapeAutoWindow, AUTO_SHELL_SOURCE_PATH,
};
use auto_scape::browser_shell::{
    address_input_id, install_shell_host, resolve_fixture_root, with_shell_host, AutoscapeHost,
    SHELL_ADDRESS_START,
};
use auto_ui_runtime::ui::ace_node_desktop::{current_session, StepOutcome};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions;
use auto_ui_runtime::ui::desktop_protocol::message::DisplayOp;
use auto_ui_runtime::ui::desktop_protocol::rqhost::{
    adopt_one, composed_v2, pump_client, RqIds, RqServe,
};
use auto_ui_runtime::ui::{Component, View};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p001-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

fn todo_project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../auto-ui/examples/ui/013-todo")
}

fn active_session(host: &AutoscapeHost) -> Option<usize> {
    host.active_tab().committed.as_ref().and_then(|p| p.session)
}

fn engine_int(host: &AutoscapeHost, session: usize, field: &str) -> Option<i32> {
    host.session_host()
        .engine_states(session)?
        .into_iter()
        .find_map(|(k, v)| match (k == field, v) {
            (true, AceStateValue::Int(i)) => Some(i),
            _ => None,
        })
}

fn step_ok(host: &mut AutoscapeHost) {
    match host.step() {
        StepOutcome::DispatchRefused(e) | StepOutcome::LaneError(e) => panic!("{e}"),
        _ => {}
    }
}

fn wait_until(
    host: &mut AutoscapeHost,
    rt: &mut AutoShellRuntime,
    narrow: bool,
    what: &str,
    mut done: impl FnMut(&AutoscapeHost) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !done(host) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        step_ok(host);
        rt.sync_from_host(host, narrow).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn frame_texts(rt: &AutoShellRuntime) -> Vec<String> {
    let frame = rt.frame().expect("published shell frame");
    let mut out = Vec::new();
    collect_frame_texts(frame.view(), &mut out);
    out
}

fn browser_rows(items: &[WidgetViewItem]) -> (&WidgetElement, &WidgetElement) {
    let [WidgetViewItem::Element(root)] = items else {
        panic!("expected one browser layout root");
    };
    let [WidgetViewItem::Element(tabs), WidgetViewItem::Element(toolbar), ..] =
        root.children.as_slice()
    else {
        panic!("expected tab and toolbar rows at the top");
    };
    assert_eq!(tabs.tag, "row");
    assert_eq!(toolbar.tag, "row");
    (tabs, toolbar)
}

fn fire_button(
    rt: &mut AutoShellRuntime,
    host: &mut AutoscapeHost,
    narrow: bool,
    label: &str,
    expected_msg: &str,
) {
    let frame = rt.frame().expect("frame");
    let ev = find_frame_event(frame.view(), "onclick", expected_msg, Some(label))
        .unwrap_or_else(|| panic!("missing .at button `{label}` -> {expected_msg}"));
    let args: Vec<AceStateValue> = ev.args.iter().map(AceStateValue::from).collect();
    rt.dispatch_ui_event(host, narrow, Some(frame.revision), &ev.message, &args)
        .expect("dispatch button event");
}

fn submit_via_at_address_bar(
    rt: &mut AutoShellRuntime,
    host: &mut AutoscapeHost,
    narrow: bool,
    text: &str,
) -> Result<(), String> {
    let frame = rt.frame().expect("frame");
    let input_ev = find_frame_event(frame.view(), "oninput", "EditAddress", Some("地址"))
        .expect("address input oninput in .at view")
        .clone();
    rt.dispatch_ui_event(
        host,
        narrow,
        Some(frame.revision),
        &input_ev.message,
        &[AceStateValue::Str(text.to_string())],
    )?;

    let frame2 = rt.frame().expect("frame after edit");
    let enter_ev = find_frame_event(frame2.view(), "onenter", "SubmitAddress", Some("地址"))
        .expect("address input onenter in .at view")
        .clone();
    rt.dispatch_ui_event(host, narrow, Some(frame2.revision), &enter_ev.message, &[])
}

fn view_contains_text<M: Clone + std::fmt::Debug>(view: &View<M>, needle: &str) -> bool {
    format!("{view:?}").contains(needle)
}

// `.at` button labels embed the AutoUI icon/tooltip protocol:
// U+EE01 <lucide-name> U+EE02 <visible-text> U+EE03 <tooltip>.
const ICON_BACK: &str = "\u{ee01}arrow-left\u{ee02}\u{ee03}后退";
const ICON_BACK_OFF: &str = "\u{ee01}arrow-left\u{ee02}\u{ee03}后退（不可用）";
const ICON_FORWARD_OFF: &str = "\u{ee01}arrow-right\u{ee02}\u{ee03}前进（不可用）";
const ICON_RELOAD: &str = "\u{ee01}rotate-cw\u{ee02}\u{ee03}刷新";
const ICON_STOP: &str = "\u{ee01}x\u{ee02}\u{ee03}停止";
const ICON_STAR: &str = "\u{ee01}star\u{ee02}\u{ee03}收藏当前页";
const ICON_BOOKMARK: &str = "\u{ee01}bookmark\u{ee02}\u{ee03}收藏面板";
const ICON_MENU: &str = "\u{ee01}more-vertical\u{ee02}\u{ee03}菜单";
const ICON_DOWNLOAD: &str = "\u{ee01}download\u{ee02}\u{ee03}下载";
const ICON_PLUS: &str = "\u{ee01}plus\u{ee02}\u{ee03}新建页签";
const ICON_CLOSE: &str = "\u{ee01}x\u{ee02}\u{ee03}关闭页签";

fn element_by_label<'a>(
    items: &'a [WidgetViewItem],
    label: &str,
) -> Option<&'a WidgetElement> {
    for item in items {
        let WidgetViewItem::Element(el) = item else {
            continue;
        };
        if el.label.as_deref() == Some(label) {
            return Some(el);
        }
        if let Some(found) = element_by_label(&el.children, label) {
            return Some(found);
        }
    }
    None
}

fn element_by_style_contains<'a>(
    items: &'a [WidgetViewItem],
    needle: &str,
) -> Option<&'a WidgetElement> {
    for item in items {
        let WidgetViewItem::Element(el) = item else {
            continue;
        };
        let style = el
            .properties
            .iter()
            .find_map(|(k, v)| (k == "style" || k == "class").then_some(v.as_str()))
            .unwrap_or_default();
        if style.contains(needle) {
            return Some(el);
        }
        if let Some(found) = element_by_style_contains(&el.children, needle) {
            return Some(found);
        }
    }
    None
}

fn prop_value<'a>(el: &'a WidgetElement, key: &str) -> Option<&'a str> {
    el.properties
        .iter()
        .find_map(|(k, v)| (k == key).then_some(v.as_str()))
}

/// V-01: Real `.at` address input -> ACE/AV -> AutoscapeHost Counter + `+` ->
/// New tab via `.at` `＋` -> Clock -> Tab switch back to Counter retains count=1
/// and stops Clock dispatching until resumed.
#[test]
fn p001_v01_auto_shell_address_tabs_and_real_outlet() {
    let started = Instant::now();
    let guard = scratch("v01");
    let mut host = AutoscapeHost::with_roots(fixture_root(), guard.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    let texts0 = frame_texts(&rt);
    assert!(
        texts0.iter().any(|t| t == "新标签页"),
        "initial tab starts on about:start: {texts0:?}"
    );
    assert!(
        texts0.iter().any(|t| t == "Gallery 本地应用"),
        "start page links to Gallery: {texts0:?}"
    );

    submit_via_at_address_bar(&mut rt, &mut host, false, "Counter").expect("submit Counter");
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();

    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );
    let counter_sid = active_session(&host).expect("counter session");

    host.click(2).expect("click Counter +");
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();
    assert_eq!(engine_int(&host, counter_sid, "count"), Some(1));

    // Outlet renders real guest session controls
    let frame_counter = rt.frame().unwrap();
    let outlet = render_outlet_content(&host, frame_counter.revision);
    assert!(
        current_session(|s| !s.buttons.is_empty()).unwrap_or(false),
        "guest session mounted in outlet"
    );
    let projected = project_auto_view(&frame_counter, &outlet);
    assert!(view_contains_text(&projected, "+"));

    // New tab via `.at` ＋ button -> open Clock
    fire_button(&mut rt, &mut host, false, ICON_PLUS, "NewTab");
    assert_eq!(host.tabs().len(), 2);
    assert_eq!(host.active_index(), 1);
    submit_via_at_address_bar(&mut rt, &mut host, false, "app://auto.demo.clock/")
        .expect("submit Clock");
    step_ok(&mut host);
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();
    let clock_sid = active_session(&host).expect("clock session");
    let delivered_before_hide = host.session_host().evidence()["clock"]["delivered"]
        .as_u64()
        .unwrap();
    assert_eq!(delivered_before_hide, 1);

    // Switch back to Counter tab via `.at` tab button
    fire_button(&mut rt, &mut host, false, "Counter", "SelectTab");
    assert_eq!(host.active_index(), 0);
    assert_eq!(active_session(&host), Some(counter_sid));
    assert_eq!(engine_int(&host, counter_sid, "count"), Some(1));

    // Clock hidden -> zero dispatches over 3 steps
    let hidden_dispatches = host.session_host().dispatches_of(clock_sid).unwrap();
    for _ in 0..3 {
        step_ok(&mut host);
    }
    assert_eq!(
        host.session_host().dispatches_of(clock_sid),
        Some(hidden_dispatches)
    );

    // Switch back to Clock tab -> exactly 1 new calibration
    fire_button(&mut rt, &mut host, false, "Clock", "SelectTab");
    step_ok(&mut host);
    assert_eq!(
        host.session_host().evidence()["clock"]["delivered"].as_u64(),
        Some(delivered_before_hide + 1)
    );

    let ev = rt.evidence();
    assert_eq!(ev["shell_source"], "auto");
    assert_eq!(ev["source_path"], AUTO_SHELL_SOURCE_PATH);
    assert!(ev["ace_dispatches"].as_u64().unwrap() >= 5);
    assert!(ev["host_commands"].as_u64().unwrap() >= 4);
    host.close_all().unwrap();
    eprintln!(
        "p001_v01_auto_shell_address_tabs_and_real_outlet elapsed: {:?}",
        started.elapsed()
    );
}

/// V-02: Unregistered address refusal keeps committed page & history; `.at`
/// stop and close-tab invalidate pending navigation and prevent late overwrite.
#[test]
fn p001_v02_auto_shell_refusal_stop_and_close_tab() {
    let started = Instant::now();
    let guard = scratch("v02");
    let mut host = AutoscapeHost::with_roots(fixture_root(), guard.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    submit_via_at_address_bar(&mut rt, &mut host, false, "Counter").unwrap();
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();
    let counter_sid = active_session(&host).unwrap();

    // Navigation history passed to `.at`: back is available, forward is at its edge.
    let frame = rt.frame().unwrap();
    assert!(
        element_by_label(frame.view(), ICON_BACK).is_some(),
        "history data enables the back control"
    );
    assert!(
        element_by_label(frame.view(), ICON_FORWARD_OFF).is_some(),
        "forward stays dimmed at the history edge"
    );

    // Typing a draft in `.at` does not alter committed page
    let frame = rt.frame().unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        Some(frame.revision),
        "EditAddress",
        &[AceStateValue::Str("app://auto.unknown/".into())],
    )
    .unwrap();
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );

    // Submitting unregistered address refuses cleanly and shows retry in `.at`
    let err = submit_via_at_address_bar(&mut rt, &mut host, false, "app://auto.unknown/")
        .expect_err("unregistered address must be refused");
    assert!(err.contains("not registered"), "{err}");
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );
    assert_eq!(host.active_tab().history.len(), 2);
    let texts = frame_texts(&rt);
    assert!(texts.iter().any(|t| t.contains("导航失败:")), "{texts:?}");
    assert!(texts.iter().any(|t| t == "重试"), "{texts:?}");

    // Pending Clock -> stop via `.at` ✕ button -> Clock never mounts
    submit_via_at_address_bar(&mut rt, &mut host, false, "Clock").unwrap();
    assert!(host.active_tab().pending.is_some());
    fire_button(&mut rt, &mut host, false, ICON_STOP, "RefreshOrStop");
    assert!(host.active_tab().pending.is_none());
    step_ok(&mut host);
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );
    assert_eq!(active_session(&host), Some(counter_sid));

    // Pending Clock in new tab -> close its `.at` tab -> zero leak + focus requested.
    fire_button(&mut rt, &mut host, false, ICON_PLUS, "NewTab");
    submit_via_at_address_bar(&mut rt, &mut host, false, "Clock").unwrap();
    assert!(host.active_tab().pending.is_some());
    let frame = rt.frame().unwrap();
    let (strip, _) = browser_rows(frame.view());
    let clock_tab = strip
        .children
        .iter()
        .filter_map(|item| match item {
            WidgetViewItem::Element(el) if el.tag == "row" => Some(el),
            _ => None,
        })
        .nth(1)
        .expect("Clock tab group");
    let close = find_frame_event(&clock_tab.children, "onclick", "CloseTab", Some(ICON_CLOSE))
        .expect("Clock tab close action");
    let args: Vec<AceStateValue> = close.args.iter().map(AceStateValue::from).collect();
    assert_eq!(args, vec![AceStateValue::Int(1)]);
    rt.dispatch_ui_event(
        &mut host,
        false,
        Some(frame.revision),
        &close.message,
        &args,
    )
    .unwrap();
    step_ok(&mut host);
    assert_eq!(host.tabs().len(), 1);
    assert_eq!(host.session_host().live_ids().len(), 1);
    assert!(rt.take_focus_pending(), "close tab requests address focus");

    host.close_all().unwrap();
    eprintln!(
        "p001_v02_auto_shell_refusal_stop_and_close_tab elapsed: {:?}",
        started.elapsed()
    );
}

/// V-03: Seven regions in normal & narrow widths, menu toggles, right toolbar,
/// hover hints via `.at` `mouse-area`, and `bind` shortcuts + `Ctrl+L` focus.
#[test]
fn p001_v03_seven_regions_narrow_shortcuts_and_focus() {
    let started = Instant::now();
    let guard = scratch("v03");
    let mut host = AutoscapeHost::with_roots(fixture_root(), guard.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    // Normal width: all 7 regions visible with the visual contract labels
    let normal_texts = frame_texts(&rt);
    for expected in [
        ICON_BACK_OFF,
        ICON_FORWARD_OFF,
        ICON_RELOAD,
        ICON_STAR,
        ICON_BOOKMARK,
        ICON_MENU,
        ICON_PLUS,
        ICON_CLOSE,
        "收藏栏（空）",
        "新标签页",
        "Gallery 本地应用",
        "就绪",
    ] {
        assert!(
            normal_texts.iter().any(|t| t == expected),
            "missing `{expected}` in normal .at view: {normal_texts:?}"
        );
    }
    let frame = rt.frame().unwrap();
    let (tabs, toolbar) = browser_rows(frame.view());
    assert!(find_frame_event(&tabs.children, "onclick", "NewTab", Some(ICON_PLUS)).is_some());
    let controls: Vec<_> = toolbar
        .children
        .iter()
        .filter_map(|item| match item {
            WidgetViewItem::Element(el) => Some(el),
            _ => None,
        })
        .collect();
    assert_eq!(
        controls[3].tag, "row",
        "three nav controls precede the omnibox row"
    );
    let omnibox_has_input = controls[3]
        .children
        .iter()
        .any(|item| matches!(item, WidgetViewItem::Element(el) if el.tag == "input"));
    assert!(omnibox_has_input, "omnibox row contains the address input");
    assert_eq!(controls.last().unwrap().label.as_deref(), Some(ICON_MENU));

    // History boundaries are visibly disabled and a click cannot move the committed address.
    let back_el = element_by_label(frame.view(), ICON_BACK_OFF).expect("disabled back control");
    assert_eq!(prop_value(back_el, "disabled"), Some("true"), "{back_el:?}");
    let forward_el =
        element_by_label(frame.view(), ICON_FORWARD_OFF).expect("disabled forward control");
    assert_eq!(
        prop_value(forward_el, "disabled"),
        Some("true"),
        "{forward_el:?}"
    );
    let committed_before = host.active_tab().committed_address().map(str::to_string);
    rt.dispatch_ui_event(&mut host, false, None, "Back", &[])
        .unwrap();
    assert_eq!(
        host.active_tab().committed_address(),
        committed_before.as_deref(),
        "back at the history edge keeps the committed page"
    );

    // Navigate to Gallery so catalog cards render for hover enter/exit checks
    submit_via_at_address_bar(&mut rt, &mut host, false, "app://auto.gallery/").unwrap();
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();
    assert!(frame_texts(&rt).iter().any(|t| t == "Gallery"));

    // Hover enter/exit via `.at` mouse-area
    let f = rt.frame().unwrap();
    let enter_ev = find_frame_event(f.view(), "onmouseenter", "HoverIn", None)
        .expect("Gallery card onmouseenter in .at")
        .clone();
    let enter_args: Vec<AceStateValue> = enter_ev.args.iter().map(AceStateValue::from).collect();
    rt.dispatch_ui_event(&mut host, false, Some(f.revision), "HoverIn", &enter_args)
        .unwrap();
    assert!(frame_texts(&rt).iter().any(|t| t.starts_with("目标: ")));
    rt.dispatch_ui_event(&mut host, false, None, "HoverOut", &[])
        .unwrap();
    assert!(frame_texts(&rt)
        .iter()
        .any(|t| t.contains("本地目录 app://auto.gallery/")));

    // Navigate to Counter and toggle menu/toolbar/favorites in `.at`
    submit_via_at_address_bar(&mut rt, &mut host, false, "Counter").unwrap();
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();

    fire_button(&mut rt, &mut host, false, ICON_STAR, "FavoriteAdd");
    assert_eq!(host.bookmarks().len(), 1);
    fire_button(&mut rt, &mut host, false, ICON_BOOKMARK, "ToggleFavoritesPanel");
    assert!(host.favorites_panel_open());
    let panel_texts = frame_texts(&rt);
    assert!(panel_texts.iter().any(|t| t == "收藏"), "{panel_texts:?}");
    assert!(panel_texts.iter().any(|t| t == "删除"), "{panel_texts:?}");

    // Narrow width: favorites bar folds, tab title truncates and `⋮` keeps tools reachable.
    rt.sync_from_host(&host, true).unwrap();
    let narrow_texts = frame_texts(&rt);
    assert!(
        !narrow_texts.iter().any(|t| t == "收藏栏（空）"),
        "favorites bar folds in narrow width"
    );
    assert!(
        narrow_texts.iter().any(|t| t == "Counte…"),
        "tab title truncates in narrow width: {narrow_texts:?}"
    );
    fire_button(&mut rt, &mut host, true, ICON_MENU, "MenuToggle");
    let menu_texts = frame_texts(&rt);
    for tool in ["新建页签", "关闭页签", "收藏栏", "添加收藏", "收藏面板"] {
        assert!(
            menu_texts.iter().any(|t| t == tool),
            "narrow window menu missing `{tool}`: {menu_texts:?}"
        );
    }
    let frame = rt.frame().unwrap();
    let menu = element_by_style_contains(frame.view(), "absolute top-[89px]")
        .expect("floating menu anchored under the navigation row");
    let buttons = menu
        .children
        .iter()
        .filter(|item| matches!(item, WidgetViewItem::Element(el) if el.tag == "button"))
        .count();
    let dividers = menu
        .children
        .iter()
        .filter(|item| matches!(item, WidgetViewItem::Element(el) if el.tag == "row"))
        .count();
    // The menu's always-present actions without WebView-only entries
    // (site-permissions and browsing-data).
    assert!(
        buttons >= 20,
        "grouped action sections (got {buttons}): {menu:?}"
    );
    assert!(
        dividers >= 5,
        "thin group dividers (got {dividers}): {menu:?}"
    );
    fire_button(&mut rt, &mut host, true, "收藏栏", "ToggleFavoritesBar");
    assert!(!host.favorites_bar_visible());
    assert!(
        host.open_menu().is_none(),
        "selecting a menu item closes the menu"
    );

    // `bind` shortcuts & Ctrl+L focus via AutoscapeAutoWindow
    install_auto_shell(rt);
    install_shell_host(host);
    let mut win = AutoscapeAutoWindow;
    let bindings = win.key_bindings();
    for key in ["Ctrl+T", "Ctrl+W", "Ctrl+D", "Ctrl+L"] {
        assert!(bindings.contains_key(key), "missing .at bind `{key}`");
        assert!(win.key_message(key).is_some(), "key_message `{key}`");
    }
    let focus_msg = win.key_message("Ctrl+L").unwrap();
    win.on(focus_msg);
    let focus = win
        .take_focus_request()
        .expect("Ctrl+L produces FocusRequest");
    let debug = format!("{focus:?}");
    assert!(
        debug.contains(&address_input_id()),
        "FocusRequest targets `.at` address input id {}: {debug}",
        address_input_id()
    );
    assert!(
        win.take_focus_request().is_none(),
        "focus request consumed once"
    );

    let new_tab_msg = win.key_message("Ctrl+T").unwrap();
    win.on(new_tab_msg);
    assert_eq!(with_shell_host(|h| h.tabs().len()), Some(2));
    with_shell_host(|h| h.close_all().unwrap());
    eprintln!(
        "p001_v03_seven_regions_narrow_shortcuts_and_focus elapsed: {:?}",
        started.elapsed()
    );
}

/// V-04a: Gallery filter & Todo tutorial/source previews via `.at` controls
/// (zero guest load, zero Todo closure preparation, revision-checked previews).
#[test]
fn p001_v04_auto_shell_gallery_filter_and_previews() {
    let started = Instant::now();
    let dir = scratch("v04a");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().join("config"))
        .with_todo_project(todo_project(), dir.path().join("code"), None)
        .expect("register todo");
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    submit_via_at_address_bar(&mut rt, &mut host, false, "app://auto.gallery/").unwrap();
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();

    // Every registered Todo source has a preview entry in the shell frame.
    let catalog_texts = frame_texts(&rt);
    for label in [
        "源码·前端 app.at",
        "源码·共享 Store todo_store.at",
        "源码·后端 db.at",
        "源码·后端 api.at",
    ] {
        assert!(
            catalog_texts.iter().any(|t| t == label),
            "Todo source entry `{label}` missing: {catalog_texts:?}"
        );
    }

    // Filter catalog via `.at` input -> zero loads, zero reads
    let f = rt.frame().unwrap();
    let filter_ev = find_frame_event(f.view(), "oninput", "FilterCatalog", Some("筛选目录"))
        .expect("catalog filter input in .at")
        .clone();
    rt.dispatch_ui_event(
        &mut host,
        false,
        Some(f.revision),
        &filter_ev.message,
        &[AceStateValue::Str("todo".into())],
    )
    .unwrap();
    assert_eq!(host.filtered_catalog().len(), 1);
    assert_eq!(host.session_host().metrics.loads, 0);
    assert!(!host.session_host().todo_prepared());

    // Preview tutorial & store source via `.at` buttons -> zero guest load
    fire_button(&mut rt, &mut host, false, "教程", "PreviewTutorial");
    let prev_tut = host.active_preview().expect("tutorial preview");
    assert!(prev_tut.body.contains("TodoMVC"));
    assert_eq!(host.session_host().metrics.loads, 0);
    let f_tut = rt.frame().unwrap();
    let outlet = render_outlet_content(&host, f_tut.revision);
    assert!(view_contains_text(&outlet, "返回目录"));

    // Close preview via outlet `返回目录` button (routes to `.at` ClosePreview)
    rt.dispatch_ui_event(&mut host, false, Some(f_tut.revision), "ClosePreview", &[])
        .unwrap();
    assert!(host.active_preview().is_none());

    fire_button(
        &mut rt,
        &mut host,
        false,
        "源码·共享 Store todo_store.at",
        "PreviewSource",
    );
    assert_eq!(
        host.active_preview().expect("source preview").path,
        "src/front/todo_store.at"
    );
    assert_eq!(host.session_host().metrics.loads, 0);
    rt.dispatch_ui_event(&mut host, false, None, "ClosePreview", &[])
        .unwrap();
    host.close_all().unwrap();
    eprintln!(
        "p001_v04_auto_shell_gallery_filter_and_previews elapsed: {:?}",
        started.elapsed()
    );
}

/// V-04b: Open real Todo via `.at` `打开` -> add Unicode todo -> bookmark via
/// `.at` `☆` -> close_all releases leases/workers/owners & commits snapshots.
#[test]
fn p001_v04_auto_shell_todo_input_bookmark_and_close() {
    if std::env::var_os("ACE_NODE_DESKTOP_PREPARED_RUSTC").is_none() {
        eprintln!(
            "p001_v04_auto_shell_todo_input_bookmark_and_close: skipped \
             (prepare ui980 with auto-scape --prep-only and set ACE_NODE_DESKTOP_PREPARED_RUSTC)"
        );
        return;
    }
    let started = Instant::now();
    let dir = scratch("v04b");
    let config = dir.path().join("config");
    let code = dir.path().join("code");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();

    let mut host = AutoscapeHost::with_roots(fixture_root(), config.clone())
        .with_todo_project(todo_project(), code, Some(data.clone()))
        .expect("register todo");
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    submit_via_at_address_bar(&mut rt, &mut host, false, "app://auto.gallery/").unwrap();
    step_ok(&mut host);
    rt.sync_from_host(&host, false).unwrap();

    let f = rt.frame().unwrap();
    let filter_ev = find_frame_event(f.view(), "oninput", "FilterCatalog", Some("筛选目录"))
        .expect("catalog filter input in .at")
        .clone();
    rt.dispatch_ui_event(
        &mut host,
        false,
        Some(f.revision),
        &filter_ev.message,
        &[AceStateValue::Str("todo".into())],
    )
    .unwrap();

    fire_button(&mut rt, &mut host, false, "打开", "OpenAddress");
    wait_until(&mut host, &mut rt, false, "Todo seeded rows", |h| {
        active_session(h).is_some()
            && current_session(|s| {
                s.package_frame(0)
                    .is_some_and(|f| format!("{:?}", f.view).contains("Learn Auto Language"))
            })
            .unwrap_or(false)
    });

    let todo_sid = active_session(&host).unwrap();
    host.package_input("SetInput", 0, Some("PLAN-001 Auto外壳 ✓".into()))
        .unwrap();
    step_ok(&mut host);
    host.package_input("AddTodo", 0, None).unwrap();
    wait_until(&mut host, &mut rt, false, "Todo Unicode item", |h| {
        engine_int(h, todo_sid, "st_active_count") == Some(4)
    });

    // Bookmark via `.at` ☆
    fire_button(&mut rt, &mut host, false, ICON_STAR, "FavoriteAdd");
    assert_eq!(host.bookmarks().len(), 1);
    assert_eq!(host.bookmarks()[0].address, "app://auto.demo.todo/");
    assert!(config.join("bookmarks.json").is_file());

    host.close_all().unwrap();
    let inv = host.session_host().todo_inventory().unwrap();
    assert_eq!((inv.leases, inv.workers, inv.owners), (0, 0, 0));
    let persisted = std::fs::read_to_string(data.join("todo.json")).expect("todo.json committed");
    assert!(persisted.contains("PLAN-001 Auto外壳 ✓"));
    eprintln!(
        "p001_v04_auto_shell_todo_input_bookmark_and_close elapsed: {:?}",
        started.elapsed()
    );
}

/// V-04c: Restart host + `.at` shell against persisted bookmarks & Todo data
/// root -> reopen via `.at` favorites bar -> Unicode todo renders in `<outlet>`.
#[test]
fn p001_v04_auto_shell_todo_restart_reopen_from_favorite() {
    if std::env::var_os("ACE_NODE_DESKTOP_PREPARED_RUSTC").is_none() {
        eprintln!(
            "p001_v04_auto_shell_todo_restart_reopen_from_favorite: skipped \
             (prepare ui980 with auto-scape --prep-only and set ACE_NODE_DESKTOP_PREPARED_RUSTC)"
        );
        return;
    }
    let started = Instant::now();
    let dir = scratch("v04c");
    let config = dir.path().join("config");
    let code = dir.path().join("code");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        config.join("bookmarks.json"),
        serde_json::json!([{
            "title": "Todo",
            "address": "app://auto.demo.todo/",
            "open_as": "tab"
        }])
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        data.join("todo.json"),
        serde_json::json!({
            "version": 1,
            "next_id": 5,
            "todos": [
                {"id": 0, "text": "PLAN-001 Auto外壳 ✓", "done": false}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let mut host = AutoscapeHost::with_roots(fixture_root(), config)
        .with_todo_project(todo_project(), code, Some(data))
        .expect("re-register todo");
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("restart auto shell");
    assert!(frame_texts(&rt).iter().any(|t| t == "Todo"));
    fire_button(&mut rt, &mut host, false, "Todo", "FavoriteOpen");
    wait_until(&mut host, &mut rt, false, "reopened Unicode todo", |_| {
        current_session(|s| {
            s.package_frame(0)
                .is_some_and(|f| format!("{:?}", f.view).contains("PLAN-001 Auto外壳 ✓"))
        })
        .unwrap_or(false)
    });
    host.close_all().unwrap();
    let inv = host.session_host().todo_inventory().unwrap();
    assert_eq!((inv.leases, inv.workers, inv.owners), (0, 0, 0));
    eprintln!(
        "p001_v04_auto_shell_todo_restart_reopen_from_favorite elapsed: {:?}",
        started.elapsed()
    );
}

fn spawn_loopback_tls(
    body_doc: &'static str,
    trickle_ms: Option<u64>,
) -> (u16, Vec<u8>, Arc<Mutex<Vec<Option<String>>>>) {
    let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "PLAN-001 Test CA");
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let mut server_params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    server_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "localhost");
    let server_key = rcgen::KeyPair::generate().unwrap();
    let server_cert = server_params
        .signed_by(&server_key, &ca_cert, &ca_key)
        .unwrap();

    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(
                    server_cert.der().to_vec(),
                )],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(server_key.serialize_der()),
                ),
            )
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let if_none_matches = Arc::new(Mutex::new(Vec::new()));
    let inm_log = Arc::clone(&if_none_matches);

    let sha = sha256_hex(body_doc.as_bytes());
    let desc = format!(
        r#"{{"protocolVersion":1,"appId":"auto.demo.guide","release":"1.0.0","title":"AutoShell 指南","entry":{{"kind":"autodown","href":"./guide.ad","sha256":"{sha}"}},"assets":[],"services":[]}}"#
    );

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let config = Arc::clone(&config);
            let desc = desc.clone();
            let inm_log = Arc::clone(&inm_log);
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let Ok(conn) = rustls::ServerConnection::new(config) else {
                    return;
                };
                let mut tls = rustls::StreamOwned::new(conn, stream);
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                loop {
                    match tls.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            head.extend_from_slice(&buf[..n]);
                            if head.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let head_str = String::from_utf8_lossy(&head);
                let path = head_str
                    .lines()
                    .next()
                    .and_then(|l| l.split(' ').nth(1))
                    .unwrap_or("/");
                let inm = head_str.lines().skip(1).find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("If-None-Match")
                        .then(|| v.trim().to_string())
                });
                if path == "/guide/" {
                    inm_log.lock().unwrap().push(inm.clone());
                    if inm.as_deref() == Some("\"d1\"") {
                        let _ = tls.write_all(
                            b"HTTP/1.1 304 Not Modified\r\nETag: \"d1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        return;
                    }
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.autoweb.deployment+json\r\nETag: \"d1\"\r\nVary: Accept\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        desc.len(),
                        desc
                    );
                    let _ = tls.write_all(resp.as_bytes());
                } else if path == "/guide/guide.ad" {
                    if let Some(delay) = trickle_ms {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/vnd.autodown\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body_doc.len()
                        );
                        let _ = tls.write_all(header.as_bytes());
                        for ch in body_doc.as_bytes().chunks(8) {
                            std::thread::sleep(Duration::from_millis(delay));
                            if tls.write_all(ch).is_err() {
                                return;
                            }
                        }
                    } else if inm.as_deref() == Some("\"b1\"") {
                        let _ = tls.write_all(
                            b"HTTP/1.1 304 Not Modified\r\nETag: \"b1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    } else {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/vnd.autodown\r\nETag: \"b1\"\r\nVary: Accept\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body_doc.len(),
                            body_doc
                        );
                        let _ = tls.write_all(resp.as_bytes());
                    }
                }
            });
        }
    });
    (port, ca_cert.pem().into_bytes(), if_none_matches)
}

/// V-05: Navigate via `.at` address bar to isolated loopback TLS site,
/// mount verified AutoDown document in `<outlet>`, verify 304 cache reuse,
/// untrusted cert refusal, and `.at` ✕ cancel semantics.
#[test]
fn p001_v05_auto_shell_autoweb_https_and_cancel() {
    let started = Instant::now();
    let doc = "# AutoShell 文档\n\n只读 HTTPS 正文。\n";
    let (port, ca_pem, inm_log) = spawn_loopback_tls(doc, None);
    let (untrusted_port, _rogue_ca, _) = spawn_loopback_tls(doc, None);
    let (slow_port, slow_ca, _) = spawn_loopback_tls(doc, Some(60));

    let dir = scratch("v05");
    let mut opts = AutowebNavOptions::default();
    opts.extra_root_pem = Some(ca_pem);
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf())
        .with_autoweb_options(opts);
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    let url = format!("https://localhost:{port}/guide/");
    submit_via_at_address_bar(&mut rt, &mut host, false, &url).unwrap();
    wait_until(&mut host, &mut rt, false, "web doc commit", |h| {
        h.active_tab().committed.as_ref().is_some_and(|p| p.web.is_some())
    });
    let f = rt.frame().unwrap();
    let outlet = render_outlet_content(&host, f.revision);
    assert!(view_contains_text(&outlet, "AutoShell 文档"));
    assert!(frame_texts(&rt).iter().any(|t| t.contains("网络文档")));

    // Second navigation via `.at` Refresh -> sends If-None-Match 304
    fire_button(&mut rt, &mut host, false, ICON_RELOAD, "RefreshOrStop");
    wait_until(&mut host, &mut rt, false, "304 revalidation", |h| {
        h.active_tab().pending.is_none()
    });
    assert_eq!(
        inm_log.lock().unwrap().as_slice(),
        &[None, Some("\"d1\"".to_string())]
    );

    // Untrusted TLS site -> refused without altering committed AutoShell doc
    let bad_url = format!("https://localhost:{untrusted_port}/guide/");
    submit_via_at_address_bar(&mut rt, &mut host, false, &bad_url).unwrap();
    wait_until(&mut host, &mut rt, false, "untrusted cert refusal", |h| {
        h.active_tab().pending.is_none()
    });
    assert!(host.active_tab().failure.is_some());
    assert_eq!(host.active_tab().committed_address(), Some(url.as_str()));

    // Slow site -> cancel via `.at` ✕
    let dir2 = scratch("v05-slow");
    let mut opts2 = AutowebNavOptions::default();
    opts2.extra_root_pem = Some(slow_ca);
    let mut host2 = AutoscapeHost::with_roots(fixture_root(), dir2.path().to_path_buf())
        .with_autoweb_options(opts2);
    let mut rt2 = AutoShellRuntime::from_host(&host2, false).expect("init auto shell 2");
    submit_via_at_address_bar(
        &mut rt2,
        &mut host2,
        false,
        &format!("https://localhost:{slow_port}/guide/"),
    )
    .unwrap();
    fire_button(&mut rt2, &mut host2, false, ICON_STOP, "RefreshOrStop");
    assert!(host2.active_tab().pending.is_none());
    assert_eq!(
        host2.active_tab().committed_address(),
        Some(SHELL_ADDRESS_START)
    );

    host.close_all().unwrap();
    host2.close_all().unwrap();
    eprintln!(
        "p001_v05_auto_shell_autoweb_https_and_cancel elapsed: {:?}",
        started.elapsed()
    );
}

fn run_window_e2e(tag: &str, window_env: Option<(&str, &str)>) {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let temp = scratch(tag);
    let tmp = temp.path();
    let ev_path = tmp.join("evidence.json");
    let script = "2:open:Counter,5:click:2,9:open:Clock,14:back,18:forward,22:favadd,26:hoverin:app://auto.demo.clock/,30:hoverout";
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--exit-on-script")
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg("8000")
        .arg("--min-frames")
        .arg("16")
        .current_dir(tmp);
    if let Some((k, v)) = window_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run auto-scape");
    assert!(
        out.status.success(),
        "{tag}: exe failed ({:?}): {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    assert_eq!(report["shell_kind"], "auto");
    assert_eq!(report["auto_shell"]["shell_source"], "auto");
    assert!(report["auto_shell"]["ace_dispatches"].as_u64().unwrap() >= 8);
    assert!(report["frames_rendered"].as_u64().unwrap() >= 16);
    assert_eq!(report["shutdown"]["done"], true);
    let ev = &report["before_window_close"];
    assert!(ev["errors"].as_array().unwrap().is_empty());
    assert_eq!(
        ev["tabs"][0]["committed_address"].as_str(),
        Some("app://auto.demo.clock/")
    );
    assert_eq!(ev["bookmarks"].as_array().unwrap().len(), 1);
}

/// V-01/V-03 Windows standalone window e2e (default `.at` shell, normal 1280x800).
#[test]
fn p001_v01_window_e2e_auto_shell_normal() {
    if std::env::var("AUTO_UI_ASE_M0_E2E").ok().as_deref() != Some("1") {
        eprintln!("p001_v01_window_e2e_auto_shell_normal: skipped (set AUTO_UI_ASE_M0_E2E=1)");
        return;
    }
    let started = Instant::now();
    run_window_e2e("win-normal", None);
    eprintln!(
        "p001_v01_window_e2e_auto_shell_normal elapsed: {:?}",
        started.elapsed()
    );
}

/// V-03 Windows standalone window e2e (default `.at` shell, narrow 520x700).
#[test]
fn p001_v03_window_e2e_auto_shell_narrow() {
    if std::env::var("AUTO_UI_ASE_M0_E2E").ok().as_deref() != Some("1") {
        eprintln!("p001_v03_window_e2e_auto_shell_narrow: skipped (set AUTO_UI_ASE_M0_E2E=1)");
        return;
    }
    let started = Instant::now();
    run_window_e2e("win-narrow", Some(("AUTO_VM_WINDOW", "520x700")));
    eprintln!(
        "p001_v03_window_e2e_auto_shell_narrow elapsed: {:?}",
        started.elapsed()
    );
}

/// V-06: AutoOS native desktop protocol launch (`--render-mode=desktop`) with
/// default `.at` shell -> broker adopts, receives DisplayList v2 frame, sends
/// host Close -> child exits 0 with zero live sessions and `auto` shell evidence.
#[test]
fn p001_v06_auto_os_desktop_protocol_launch() {
    let started = Instant::now();
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let temp = scratch("v06-desktop");
    let tmp = temp.path();
    let ev_path = tmp.join("desktop-evidence.json");
    let pipe = format!(
        r"\\.\pipe\autoscape-plan001-v06-{}-{}",
        std::process::id(),
        started.elapsed().as_nanos()
    );
    let (serve, _claim) = RqServe::start(&pipe).expect("start desktop broker pipe");

    let mut child = std::process::Command::new(&exe)
        .arg("--render-mode=desktop")
        .arg("--desktop-endpoint")
        .arg(&pipe)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .current_dir(tmp)
        .spawn()
        .expect("spawn desktop auto-scape");

    let deadline = Instant::now() + Duration::from_secs(15);
    let end = loop {
        if let Some(item) = serve.pending.lock().unwrap().pop() {
            break item.1;
        }
        assert!(Instant::now() < deadline, "timed out waiting for adopt");
        std::thread::sleep(Duration::from_millis(10));
    };

    let mut ids = RqIds::default();
    let (mut client, _) =
        adopt_one("auto-scape".into(), end, &mut ids, 4000).expect("adopt auto-scape");

    let frame_deadline = Instant::now() + Duration::from_secs(12);
    let mut got_shell_frame = false;
    while Instant::now() < frame_deadline {
        let (_ev, alive) = pump_client(&mut client, &mut ids);
        assert!(alive, "desktop client stayed alive before close");
        if let Some(dl) = composed_v2(&client) {
            let has_autoscape = dl.ops.iter().any(|op| match op {
                DisplayOp::TextStyled { text, .. } => {
                    text.contains("AutoScape")
                        || text.contains("about:start")
                        || text.contains("Gallery")
                        || text.contains("app://auto.gallery/")
                }
                other => format!("{other:?}").contains("GlyphRun"),
            });
            if has_autoscape && !dl.ops.is_empty() {
                got_shell_frame = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got_shell_frame, "received DisplayList v2 frame from .at shell");

    let close = client.inner.endpoint.close().expect("host close msg");
    client.inner.end.send(&close).expect("send host close");
    let close_deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let _ = pump_client(&mut client, &mut ids);
        if let Some(st) = child.try_wait().expect("try_wait") {
            break st;
        }
        assert!(Instant::now() < close_deadline, "child exited after close");
        std::thread::sleep(Duration::from_millis(15));
    };
    serve.stop(&pipe);
    assert!(status.success(), "desktop child exited 0: {:?}", status);

    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    assert_eq!(report["shell_kind"], "auto");
    assert_eq!(report["auto_shell"]["shell_source"], "auto");
    assert!(report["frames_rendered"].as_u64().unwrap() >= 1);
    assert!(report["cleanup_error"].is_null());
    assert!(report["session_host"]["live"].as_array().unwrap().is_empty());
    eprintln!(
        "p001_v06_auto_os_desktop_protocol_launch elapsed: {:?}",
        started.elapsed()
    );
}

fn element_style(el: &WidgetElement) -> &str {
    el.properties
        .iter()
        .find_map(|(k, v)| (k == "style" || k == "class").then_some(v.as_str()))
        .unwrap_or_default()
}

/// PLAN-017 V-03 (`.at` shell): toolbar download icon visibility, active color,
/// unread dot lifecycle, inline quick panel rows/actions/limit and narrow layout.
#[test]
fn p017_v03_toolbar_download_button_states_and_inline_panel() {
    use auto_scape::downloads::{Panel, Task};

    let test_started = Instant::now();
    let tmp = scratch("p017-v03-shell");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("mount .at shell");

    // 1. No tasks, closed, no error -> toolbar download button is hidden.
    let frame = rt.frame().expect("frame");
    assert!(
        element_by_label(frame.view(), ICON_DOWNLOAD).is_none(),
        "toolbar download button must be hidden with no tasks"
    );

    // 2. Active task -> button appears left of menu in active color (`text-primary`).
    let running = Task {
        task_id: "tsk_run".to_owned(),
        state: "running".to_owned(),
        bytes_written: 256_000,
        total_bytes: Some(1_024_000),
        managed_target: r"C:\Users\u\Downloads\AutoScape\archive.bin".to_owned(),
        updated_at: 20,
    };
    host.set_downloads_panel_for_test(Some(Panel {
        available: true,
        open: false,
        unread: false,
        tasks: vec![running.clone()],
        error: String::new(),
    }));
    rt.sync_from_host(&host, false).unwrap();
    let frame = rt.frame().expect("frame");
    let (_, toolbar) = browser_rows(frame.view());
    let dl_pos = toolbar
        .children
        .iter()
        .position(|item| matches!(item, WidgetViewItem::Element(el) if el.label.as_deref() == Some(ICON_DOWNLOAD)))
        .expect("download button present in toolbar");
    let menu_pos = toolbar
        .children
        .iter()
        .position(|item| matches!(item, WidgetViewItem::Element(el) if el.label.as_deref() == Some(ICON_MENU)))
        .expect("menu button present in toolbar");
    assert_eq!(dl_pos + 1, menu_pos, "download button sits directly left of menu");
    let dl_btn = element_by_label(frame.view(), ICON_DOWNLOAD).unwrap();
    assert!(
        element_style(dl_btn).contains("text-primary"),
        "running download colours button with text-primary: {}",
        element_style(dl_btn)
    );

    // 3. Click toolbar button -> opens inline panel showing filename, state+progress,
    //    pause/cancel (not resume) and "在 AutoGet 中查看".
    fire_button(&mut rt, &mut host, false, ICON_DOWNLOAD, "ToggleDownloadsPanel");
    let texts = frame_texts(&rt);
    assert!(texts.iter().any(|t| t == "下载"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "archive.bin"), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.contains("下载中") && t.contains("25%")),
        "row carries state word and progress: {texts:?}"
    );
    let frame = rt.frame().expect("frame");
    assert!(find_frame_event(frame.view(), "onclick", "DownloadControl", Some("暂停")).is_some());
    assert!(find_frame_event(frame.view(), "onclick", "DownloadControl", Some("取消")).is_some());
    assert!(find_frame_event(frame.view(), "onclick", "DownloadControl", Some("继续")).is_none());
    assert!(
        find_frame_event(
            frame.view(),
            "onclick",
            "OpenDownloadCenter",
            Some("在 AutoGet 中查看"),
        )
        .is_some()
    );
    // Wide mode places panel below the toolbar button and renders a progress bar per row.
    let wide_panel = element_by_style_contains(frame.view(), "right-[52px] w-80")
        .expect("wide inline download panel");
    assert_eq!(wide_panel.tag, "col");
    assert!(
        element_by_style_contains(frame.view(), "w-[70px]").is_some(),
        "inline panel renders 25% progress bar fill (70px of 280px)"
    );

    // 4. Narrow mode stretches the inline panel across the window width.
    rt.sync_from_host(&host, true).unwrap();
    let narrow_frame = rt.frame().expect("narrow frame");
    assert!(
        element_by_style_contains(narrow_frame.view(), "left-0 w-full").is_some(),
        "narrow inline panel fills width"
    );

    // 5. More than 5 tasks -> panel caps visible rows at 5.
    let six_tasks: Vec<Task> = (0..6)
        .map(|i| Task {
            task_id: format!("tsk_{i}"),
            state: "completed".to_owned(),
            bytes_written: 100,
            total_bytes: Some(100),
            managed_target: format!(r"C:\Downloads\item-{i}.bin"),
            updated_at: 100 - i as i64,
        })
        .collect();
    host.set_downloads_panel_for_test(Some(Panel {
        available: true,
        open: true,
        unread: false,
        tasks: six_tasks,
        error: String::new(),
    }));
    rt.sync_from_host(&host, false).unwrap();
    let texts = frame_texts(&rt);
    assert!(texts.iter().any(|t| t == "item-0.bin"));
    assert!(texts.iter().any(|t| t == "item-4.bin"));
    assert!(
        !texts.iter().any(|t| t == "item-5.bin"),
        "at most 5 rows in the quick panel: {texts:?}"
    );

    // 6. Finished task while panel is closed + unread -> normal color button + unread dot.
    let done = Task {
        state: "completed".to_owned(),
        bytes_written: 1_024_000,
        ..running
    };
    host.set_downloads_panel_for_test(Some(Panel {
        available: true,
        open: false,
        unread: true,
        tasks: vec![done],
        error: String::new(),
    }));
    rt.sync_from_host(&host, false).unwrap();
    let frame = rt.frame().expect("unread frame");
    let dl_btn = element_by_label(frame.view(), ICON_DOWNLOAD).expect("button stays visible");
    assert!(
        element_style(dl_btn).contains("text-foreground")
            && !element_style(dl_btn).contains("text-primary"),
        "finished download uses normal button colour: {}",
        element_style(dl_btn)
    );
    assert!(
        element_by_label(frame.view(), "•").is_some(),
        "unread dot shown for finished download"
    );

    // 7. Opening the panel clears the unread dot; closing leaves plain normal color.
    fire_button(&mut rt, &mut host, false, ICON_DOWNLOAD, "ToggleDownloadsPanel");
    assert!(!host.downloads_panel().unread);
    fire_button(&mut rt, &mut host, false, ICON_DOWNLOAD, "ToggleDownloadsPanel");
    let frame = rt.frame().expect("read frame");
    assert!(
        element_by_label(frame.view(), "•").is_none(),
        "unread dot cleared after opening the panel"
    );
    let dl_btn = element_by_label(frame.view(), ICON_DOWNLOAD).unwrap();
    assert!(element_style(dl_btn).contains("text-foreground"));

    // 8. Service unavailable -> panel shows "下载服务不可用".
    host.set_downloads_panel_for_test(Some(Panel {
        available: false,
        open: true,
        unread: false,
        tasks: Vec::new(),
        error: "下载服务不可用".to_owned(),
    }));
    rt.sync_from_host(&host, false).unwrap();
    let texts = frame_texts(&rt);
    assert!(texts.iter().any(|t| t == "下载服务不可用"), "{texts:?}");
    let total = test_started.elapsed();
    eprintln!(
        "p017_v03_toolbar_download_button_states_and_inline_panel total wall elapsed: {:.2}s",
        total.as_secs_f64()
    );
    assert!(
        total <= Duration::from_secs(10),
        "p017_v03 inline shell test exceeded 10s budget: {:.2}s",
        total.as_secs_f64()
    );
}

// Unused import guard check
#[allow(dead_code)]
fn _keep_hashmap(_: HashMap<String, String>, _: &Path) {}
