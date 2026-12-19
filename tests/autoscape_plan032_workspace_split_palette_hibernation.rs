#![cfg(windows)]

use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::workspace_ux::{
    build_command_palette, fuzzy_score, PaletteSourceRow, WorkspaceManager,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p032_v01_v02_v03_v04_workspace_split_palette_hibernation() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());

    // V-01: Workspaces CRUD & persistence.
    host.create_workspace("dev", "Engineering", "code", "#2563eb")
        .unwrap();
    host.switch_workspace("dev").unwrap();
    assert_eq!(host.workspaces().active_id(), "dev");
    host.assign_active_tab_to_workspace("dev").unwrap();
    let reloaded = WorkspaceManager::open(cfg.path());
    assert_eq!(reloaded.active_id(), "dev");

    // V-02: Split view requires two distinct tabs, clamps ratio, swaps, closes.
    assert!(host.toggle_split_view().is_err());
    host.new_gallery_tab();
    assert!(host.toggle_split_view().unwrap());
    assert!(host.split_view().active);
    let p0 = host.split_view().primary_tab_id;
    let s0 = host.split_view().secondary_tab_id;
    host.set_split_ratio(0.05);
    assert!((host.split_view().ratio - 0.2).abs() < 1e-6);
    host.swap_split_panes();
    assert_eq!(host.split_view().primary_tab_id, s0);
    assert_eq!(host.split_view().secondary_tab_id, p0);
    assert!(!host.toggle_split_view().unwrap());

    // V-03: Fuzzy command palette.
    assert!(fuzzy_score("splt", "Toggle Split View").is_some());
    let rows = vec![PaletteSourceRow {
        title: "Docs".into(),
        subtitle: "add://docs.example".into(),
        action_id: "tab:0".into(),
    }];
    let hits = build_command_palette("eng", &rows, host.workspaces().list(), &[], &[], &[], 5);
    assert!(hits.iter().any(|h| h.action_id == "workspace:dev"));

    // V-04: Tab hibernation protects active & pinned tabs.
    host.new_gallery_tab(); // tab 2 active; tab 0, 1 inactive
    host.toggle_pin_tab(0).unwrap();
    let count = host.hibernate_idle_tabs(999, 50_000);
    assert_eq!(count, 1);
    assert!(!host.hibernation().is_hibernated(host.tabs()[0].id)); // pinned protected
    assert!(!host.hibernation().is_hibernated(host.tabs()[2].id)); // active protected
    let tid1 = host.tabs()[1].id;
    assert!(host.hibernation().is_hibernated(tid1));
    assert_eq!(host.hibernation().total_estimated_saved_kb(), 50_000);
    assert!(host.wake_tab(tid1).is_some());
    assert!(!host.hibernation().is_hibernated(tid1));
}

#[test]
fn p032_v05_auto_shell_ctrl_k_palette_and_split_sync() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.new_gallery_tab();
    let mut shell = AutoShellRuntime::from_host(&host, false).expect("start auto shell");

    // Open Command Palette via .at message.
    shell
        .dispatch_ui_event(&mut host, false, None, "OpenCommandPalette", &[])
        .expect("open palette");
    assert!(host.palette_open());
    assert!(!host.palette_results().is_empty());

    // Filter to split command and run item 0.
    shell
        .dispatch_ui_event(
            &mut host,
            false,
            None,
            "EditPaletteQuery",
            &[AceStateValue::Str("Toggle Split View".into())],
        )
        .expect("filter palette");
    assert!(host.palette_results()[0].title.contains("Split View"));
    shell
        .dispatch_ui_event(
            &mut host,
            false,
            None,
            "RunPaletteItem",
            &[AceStateValue::Int(0)],
        )
        .expect("run palette item");
    assert!(!host.palette_open());
    assert!(host.split_view().active);

    // Toggle back off with ToggleSplitView.
    shell
        .dispatch_ui_event(&mut host, false, None, "ToggleSplitView", &[])
        .expect("close split");
    assert!(!host.split_view().active);
}
