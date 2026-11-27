#![cfg(windows)]

use ace_av::age_package::{WidgetElement, WidgetViewItem};
use auto_scape::auto_shell::{install_auto_shell, AutoShellRuntime, AutoscapeAutoWindow};
use auto_scape::browser_shell::{address_input_id, install_shell_host, resolve_fixture_root, with_shell_host, AutoscapeHost};
use auto_ui_runtime::ui::Component;
use std::path::PathBuf;
use std::time::Instant;

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p012-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

fn prop_value<'a>(el: &'a WidgetElement, key: &str) -> Option<&'a str> {
    el.properties
        .iter()
        .rev()
        .find_map(|(k, v)| (k == key).then_some(v.as_str()))
}

fn omnibox_row(items: &[WidgetViewItem]) -> Option<&WidgetElement> {
    let WidgetViewItem::Element(root) = items.first()? else {
        return None;
    };
    let WidgetViewItem::Element(toolbar) = root.children.get(1)? else {
        return None;
    };
    toolbar.children.iter().find_map(|item| match item {
        WidgetViewItem::Element(el)
            if el.tag == "row"
                && el
                    .children
                    .iter()
                    .any(|c| matches!(c, WidgetViewItem::Element(i) if i.tag == "input")) =>
        {
            Some(el)
        }
        _ => None,
    })
}

#[test]
fn p012_v01_ctrl_l_focus_requests_select_all() {
    let started = Instant::now();
    let dir = scratch("v01");
    let host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf());
    let rt = AutoShellRuntime::from_host(&host, false).expect("init shell");
    install_auto_shell(rt);
    install_shell_host(host);

    let mut win = AutoscapeAutoWindow;
    let msg = win.key_message("Ctrl+L").expect("Ctrl+L binding");
    win.on(msg);
    let req = win.take_focus_request().expect("FocusRequest");
    assert!(req.select_all(), "Ctrl+L focus request must enable select_all");
    let dbg = format!("{req:?}");
    assert!(dbg.contains(&address_input_id()), "{dbg}");

    with_shell_host(|h| h.close_all().unwrap());
    eprintln!(
        "p012_v01_ctrl_l_focus_requests_select_all elapsed: {:?}",
        started.elapsed()
    );
}

#[test]
fn p012_v02_omnibox_outer_focus_ring_and_borderless_input() {
    let started = Instant::now();
    let dir = scratch("v02");
    let mut host =
        AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf()).with_address_focused(false);
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init shell");

    let frame0 = rt.frame().unwrap();
    let row0 = omnibox_row(frame0.view()).expect("omnibox row");
    let style0 = prop_value(row0, "style").unwrap();
    assert!(style0.contains("border bg-muted") && style0.contains("pr-0"), "{style0}");
    let input0 = row0
        .children
        .iter()
        .find_map(|c| match c {
            WidgetViewItem::Element(el) if el.tag == "input" => Some(el),
            _ => None,
        })
        .expect("inner input");
    assert!(prop_value(input0, "style").unwrap().contains("border-0"));

    host = host.with_address_focused(true);
    rt.sync_from_host(&host, false).unwrap();
    let frame1 = rt.frame().unwrap();
    let row1 = omnibox_row(frame1.view()).expect("omnibox row focused");
    let style1 = prop_value(row1, "style").unwrap();
    assert!(
        style1.contains("border-2 border-primary bg-background") && style1.contains("pr-0"),
        "{style1}"
    );

    host.close_all().unwrap();
    eprintln!(
        "p012_v02_omnibox_outer_focus_ring_and_borderless_input elapsed: {:?}",
        started.elapsed()
    );
}
