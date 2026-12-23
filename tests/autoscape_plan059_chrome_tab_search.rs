use auto_scape::auto_shell::{collect_frame_texts, find_frame_event, AutoShellRuntime};
use auto_scape::browser_shell::{AutoscapeHost, SHELL_ADDRESS_START};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;

fn test_host(dir: &tempfile::TempDir) -> AutoscapeHost {
    let fixture_root =
        std::path::PathBuf::from(r"D:\autostack\auto-lang\experimental\ase-m0\fixtures");
    AutoscapeHost::with_roots(fixture_root, dir.path().to_path_buf())
}

#[test]
fn plan059_top_left_button_toggles_tab_search_without_replacing_tab() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(&dir);

    host.navigate("app://auto.demo.counter/").expect("nav counter");
    for _ in 0..8 {
        host.step();
    }
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );

    let mut rt = AutoShellRuntime::new().expect("auto shell init");
    rt.sync_from_host(&mut host, false).expect("sync");
    let frame = rt.frame().expect("frame");
    let ev = find_frame_event(frame.view(), "onclick", "ToggleTabSearch", None)
        .expect("top-left ToggleTabSearch button")
        .clone();

    rt.dispatch_ui_event(&mut host, false, Some(frame.revision), &ev.message, &[])
        .expect("click top-left button");
    assert!(host.tab_search_open());
    // Must NOT navigate or replace the active tab.
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.demo.counter/")
    );

    // Popover shows open tabs section.
    rt.sync_from_host(&mut host, false).expect("sync open popover");
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().expect("frame").view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("已打开的标签页")));
    assert!(texts.iter().any(|t| t.contains("Counter")));

    // Escape closes tab search cleanly.
    assert!(host.escape_overlay());
    assert!(!host.tab_search_open());
}

#[test]
fn plan059_tab_search_filter_switch_close_reopen_and_shortcut() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(&dir);
    let mut rt = AutoShellRuntime::new().expect("auto shell init");

    // Tab 0: Counter, Tab 1: Clock, Tab 2: Gallery (closed -> recently closed)
    host.navigate("app://auto.demo.counter/").expect("nav counter");
    for _ in 0..8 {
        host.step();
    }
    host.new_tab();
    host.navigate("app://auto.demo.clock/").expect("nav clock");
    for _ in 0..8 {
        host.step();
    }
    host.new_tab();
    host.navigate("app://auto.gallery/").expect("nav gallery");
    for _ in 0..8 {
        host.step();
    }
    host.close_tab(2).expect("close gallery tab");
    assert_eq!(host.tabs().len(), 2);
    assert_eq!(host.closed_tabs_len(), 1);

    // Ctrl+Shift+A opens Tab Search.
    assert!(rt
        .dispatch_shortcut(&mut host, false, "Ctrl+Shift+A")
        .expect("Ctrl+Shift+A open"));
    assert!(host.tab_search_open());

    // Empty query shows 2 open tabs and 1 recently closed tab.
    assert_eq!(host.tab_search_open_tabs().len(), 2);
    assert_eq!(host.tab_search_closed_tabs(8).len(), 1);

    // Filter by title "counter" matches Tab 0 only; Enter switches to it and closes popover.
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditTabSearchQuery",
        &[AceStateValue::Str("counter".into())],
    )
    .expect("edit query");
    assert_eq!(host.tab_search_open_tabs().len(), 1);
    assert_eq!(host.tab_search_open_tabs()[0].0, 0);

    rt.dispatch_ui_event(&mut host, false, None, "TabSearchSelectFirst", &[])
        .expect("select first");
    assert_eq!(host.active_index(), 0);
    assert!(!host.tab_search_open());
    assert_eq!(host.tab_search_query(), "");

    // Reopen popover, inline close Tab 1 (Clock) keeps popover open.
    assert!(rt
        .dispatch_shortcut(&mut host, false, "Ctrl+Shift+A")
        .expect("reopen"));
    assert!(host.tab_search_open());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TabSearchCloseTab",
        &[AceStateValue::Int(1)],
    )
    .expect("inline close tab 1");
    assert!(host.tab_search_open());
    assert_eq!(host.tabs().len(), 1);

    // Reopen closed Gallery tab by recent_index (1 because Clock is now 0).
    let closed = host.tab_search_closed_tabs(8);
    assert_eq!(closed.len(), 2);
    let gallery_recent_idx = closed
        .iter()
        .find(|(_, _, addr)| addr == "app://auto.gallery/")
        .expect("gallery in recently closed")
        .0;
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TabSearchPick",
        &[AceStateValue::Int(gallery_recent_idx as i32), AceStateValue::Bool(true)],
    )
    .expect("reopen gallery");
    for _ in 0..8 {
        host.step();
    }
    assert!(!host.tab_search_open());
    assert_eq!(host.active_tab().committed_address(), Some("app://auto.gallery/"));

    // Closing about:start must not appear in recently closed tabs.
    host.new_tab();
    assert_eq!(host.active_tab().committed_address(), Some(SHELL_ADDRESS_START));
    let closed_before = host.closed_tabs_len();
    host.close_tab(host.active_index()).expect("close start");
    assert_eq!(host.closed_tabs_len(), closed_before);
}
