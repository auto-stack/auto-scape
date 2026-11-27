#![cfg(windows)]

use ace_av::age_package::WidgetViewItem;
use auto_scape::auto_shell::{find_frame_event, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::webview_probe::classify_frameless_hit;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::path::PathBuf;
use std::time::Instant;
use windows::Win32::UI::WindowsAndMessaging::{
    HTBOTTOM, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
};

const ICON_MIN: &str = "\u{EE01}minus\u{EE02}\u{EE03}最小化";
const ICON_MAX: &str = "\u{EE01}square\u{EE02}\u{EE03}最大化";
const ICON_RESTORE: &str = "\u{EE01}copy\u{EE02}\u{EE03}还原";
const ICON_CLOSE_WIN: &str = "\u{EE01}x\u{EE02}\u{EE03}关闭窗口";

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p011-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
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
fn p011_v01_custom_titlebar_controls_and_commands() {
    let started = Instant::now();
    let dir = scratch("v01");

    // Default / desktop mode: custom_titlebar == false -> no window controls rendered.
    let mut host_off = AutoscapeHost::with_roots(fixture_root(), dir.path().join("off"))
        .with_custom_titlebar(false);
    let rt_off = AutoShellRuntime::from_host(&host_off, false).expect("init shell off");
    let view_off = rt_off.frame().unwrap();
    assert!(!has_element_label(view_off.view(), ICON_MIN));
    assert!(!has_element_label(view_off.view(), ICON_MAX));
    assert!(!has_element_label(view_off.view(), ICON_CLOSE_WIN));
    host_off.close_all().unwrap();

    // Standalone custom_titlebar == true -> 3 window controls rendered and wired.
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().join("on"))
        .with_custom_titlebar(true);
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init shell on");
    let frame = rt.frame().unwrap();
    assert!(has_element_label(frame.view(), ICON_MIN));
    assert!(has_element_label(frame.view(), ICON_MAX));
    assert!(has_element_label(frame.view(), ICON_CLOSE_WIN));

    let min_ev = find_frame_event(frame.view(), "onclick", "WindowMinimize", Some(ICON_MIN))
        .expect("minimize button")
        .clone();
    rt.dispatch_ui_event(&mut host, false, Some(frame.revision), &min_ev.message, &[])
        .unwrap();

    let frame2 = rt.frame().unwrap();
    let max_ev = find_frame_event(
        frame2.view(),
        "onclick",
        "WindowMaximizeToggle",
        Some(ICON_MAX),
    )
    .expect("maximize button")
    .clone();
    rt.dispatch_ui_event(&mut host, false, Some(frame2.revision), &max_ev.message, &[])
        .unwrap();

    let frame3 = rt.frame().unwrap();
    let close_ev = find_frame_event(frame3.view(), "onclick", "WindowClose", Some(ICON_CLOSE_WIN))
        .expect("close window button")
        .clone();
    rt.dispatch_ui_event(
        &mut host,
        false,
        Some(frame3.revision),
        &close_ev.message,
        &[],
    )
    .unwrap();

    let outcomes: Vec<&str> = host
        .nav_log
        .iter()
        .filter(|e| e.action == "window")
        .map(|e| e.outcome.as_str())
        .collect();
    assert_eq!(outcomes, vec!["minimize", "maximize_toggle", "close"]);

    // SyncChrome with window_maximized=true switches maximize icon to restore (`copy`).
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SyncChrome",
        &[
            AceStateValue::Bool(false),
            AceStateValue::Bool(true),
            AceStateValue::Bool(false),
            AceStateValue::Str(String::new()),
            AceStateValue::Str(String::new()),
            AceStateValue::Str(String::new()),
            AceStateValue::Bool(true),
            AceStateValue::Bool(true),
        ],
    )
    .unwrap();
    let frame_max = rt.frame().unwrap();
    assert!(has_element_label(frame_max.view(), ICON_RESTORE));
    assert!(!has_element_label(frame_max.view(), ICON_MAX));

    host.close_all().unwrap();
    eprintln!(
        "p011_v01_custom_titlebar_controls_and_commands elapsed: {:?}",
        started.elapsed()
    );
}

#[test]
fn p011_v02_frameless_hit_test_and_nc_calc_geometry() {
    let started = Instant::now();
    let dir = scratch("v02");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf());
    let drag_left = host.estimate_tab_strip_drag_left_dip(false);
    assert!(drag_left > 120.0 && drag_left < 320.0, "drag_left={drag_left}");

    // 1200x800 at 100% DPI (scale = 1.0), not maximized.
    assert_eq!(
        classify_frameless_hit(2, 2, 1200, 800, 1.0, false, drag_left),
        Some(HTTOPLEFT as isize)
    );
    assert_eq!(
        classify_frameless_hit(1198, 798, 1200, 800, 1.0, false, drag_left),
        Some(HTBOTTOMRIGHT as isize)
    );
    assert_eq!(
        classify_frameless_hit(2, 400, 1200, 800, 1.0, false, drag_left),
        Some(HTLEFT as isize)
    );
    assert_eq!(
        classify_frameless_hit(1198, 400, 1200, 800, 1.0, false, drag_left),
        Some(HTRIGHT as isize)
    );
    assert_eq!(
        classify_frameless_hit(600, 2, 1200, 800, 1.0, false, drag_left),
        Some(HTTOP as isize)
    );
    assert_eq!(
        classify_frameless_hit(600, 798, 1200, 800, 1.0, false, drag_left),
        Some(HTBOTTOM as isize)
    );

    // Tab area (left of drag_left) -> HTCLIENT (clickable tabs & +).
    assert_eq!(
        classify_frameless_hit(40, 20, 1200, 800, 1.0, false, drag_left),
        Some(HTCLIENT as isize)
    );
    // Empty drag area between + and window controls -> HTCAPTION.
    assert_eq!(
        classify_frameless_hit(600, 20, 1200, 800, 1.0, false, drag_left),
        Some(HTCAPTION as isize)
    );
    // Right window controls (1200 - 118 .. 1200) -> HTCLIENT.
    assert_eq!(
        classify_frameless_hit(1150, 20, 1200, 800, 1.0, false, drag_left),
        Some(HTCLIENT as isize)
    );
    // Below tab strip (ry >= 40) -> None (handled by client/iced).
    assert_eq!(
        classify_frameless_hit(600, 60, 1200, 800, 1.0, false, drag_left),
        None
    );

    // When maximized, top-left edge is no longer a resize border; empty strip stays HTCAPTION.
    assert_eq!(
        classify_frameless_hit(2, 2, 1200, 800, 1.0, true, drag_left),
        Some(HTCLIENT as isize)
    );
    assert_eq!(
        classify_frameless_hit(600, 2, 1200, 800, 1.0, true, drag_left),
        Some(HTCAPTION as isize)
    );

    host.close_all().unwrap();
    eprintln!(
        "p011_v02_frameless_hit_test_and_nc_calc_geometry elapsed: {:?}",
        started.elapsed()
    );
}
