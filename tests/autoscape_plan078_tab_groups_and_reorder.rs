use ace_av::age_package::WidgetViewItem;
use auto_scape::auto_shell::{
    collect_frame_texts, find_frame_event, project_auto_view, tab_group_styles, AutoShellRuntime,
    ShellAutoMsg,
};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::page_tools::{TabGroup, TAB_GROUP_COLORS};
use auto_scape::session_store::{SavedTab, SessionLoad, SessionSnapshot, SessionStore, SESSION_SCHEMA_VERSION};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use auto_ui_runtime::ui::style::Style;
use auto_ui_runtime::ui::View;
use tempfile::TempDir;

fn test_host(cfg: &TempDir) -> AutoscapeHost {
    let fixture = resolve_fixture_root().expect("fixture root");
    AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf())
}

fn count_close_tab_buttons(items: &[WidgetViewItem]) -> usize {
    let mut count = 0usize;
    for item in items {
        if let WidgetViewItem::Element(el) = item {
            if el.tag == "button"
                && el
                    .events
                    .iter()
                    .any(|e| e.key.eq_ignore_ascii_case("onclick") && e.message == "CloseTab")
            {
                count += 1;
            }
            count += count_close_tab_buttons(&el.children);
        }
    }
    count
}

fn find_mouse_area_with_drag(view: &View<ShellAutoMsg>) -> bool {
    match view {
        View::MouseArea {
            content,
            on_click,
            on_enter,
            on_release,
            on_context_menu,
            ..
        } => {
            if on_click.is_some()
                && on_enter.is_some()
                && on_release.is_some()
                && on_context_menu.is_some()
            {
                return true;
            }
            find_mouse_area_with_drag(content)
        }
        View::Column { children, .. } | View::Row { children, .. } => {
            children.iter().any(find_mouse_area_with_drag)
        }
        View::Scrollable { child, .. } | View::Container { child, .. } => {
            find_mouse_area_with_drag(child)
        }
        View::Overlay { base, content, .. } => {
            find_mouse_area_with_drag(base) || find_mouse_area_with_drag(content)
        }
        _ => false,
    }
}

fn find_button_with_right_click(view: &View<ShellAutoMsg>) -> bool {
    match view {
        View::Button {
            on_right_click: Some(_),
            ..
        } => true,
        View::MouseArea { content, .. } => find_button_with_right_click(content),
        View::Column { children, .. } | View::Row { children, .. } => {
            children.iter().any(find_button_with_right_click)
        }
        View::Scrollable { child, .. } | View::Container { child, .. } => {
            find_button_with_right_click(child)
        }
        View::Overlay { base, content, .. } => {
            find_button_with_right_click(base) || find_button_with_right_click(content)
        }
        _ => false,
    }
}

#[test]
fn plan078_tab_group_lifecycle_contiguous_layout_collapse_and_auto_prune() {
    let cfg = TempDir::new().unwrap();
    let mut host = test_host(&cfg);
    host.new_tab(); // tab 1
    host.new_tab(); // tab 2
    host.new_tab(); // tab 3
    let id0 = host.tabs()[0].id;
    let id1 = host.tabs()[1].id;
    let id3 = host.tabs()[3].id;

    // Create group "研究" (emerald) on tab 3, then add tab 1 -> members stay contiguous.
    let gid = host.create_group_with_tab(3, "研究", "emerald").unwrap();
    assert_eq!(host.tab_group_name(&gid), Some("研究"));
    assert_eq!(host.tab_groups()[0].color, "emerald");
    host.assign_tab_group(1, Some(gid.clone())).unwrap();
    let g_positions: Vec<usize> = host
        .tabs()
        .iter()
        .enumerate()
        .filter(|(_, t)| t.group_id.as_deref() == Some(gid.as_str()))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(g_positions.len(), 2);
    assert_eq!(
        g_positions[0] + 1,
        g_positions[1],
        "grouped tabs must be contiguous: {g_positions:?}"
    );
    assert_eq!(host.tabs()[0].id, id0);
    assert!(host.tabs().iter().any(|t| t.id == id1 && t.group_id.as_deref() == Some(gid.as_str())));
    assert!(host.tabs().iter().any(|t| t.id == id3 && t.group_id.as_deref() == Some(gid.as_str())));

    // Collapse group -> collapsed pill `▸ [研究] · 2` shown, member tabs folded from `.at` view.
    assert!(host.toggle_tab_group_collapsed(&gid).unwrap());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    rt.sync_from_host(&host, false).unwrap();
    let frame = rt.frame().unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(frame.view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("▸ [研究] · 2")),
        "missing collapsed pill: {texts:?}"
    );
    assert_eq!(
        count_close_tab_buttons(frame.view()),
        2,
        "only the 2 ungrouped tabs should render CloseTab when group is collapsed"
    );

    // Selecting a collapsed member tab auto-expands the group.
    let member_idx = host
        .tabs()
        .iter()
        .position(|t| t.id == id1)
        .unwrap();
    host.select_tab(member_idx).unwrap();
    assert!(
        !host.tab_groups()[0].collapsed,
        "selecting a tab in a collapsed group must auto-expand it"
    );

    // Rename, recolor, new tab in group, ungroup, and close group + auto-prune.
    host.rename_tab_group(&gid, "开发").unwrap();
    assert_eq!(host.tab_group_name(&gid), Some("开发"));
    host.set_tab_group_color(&gid, "rose").unwrap();
    assert_eq!(host.tab_groups()[0].color, "rose");
    let new_idx = host.new_tab_in_group(&gid).unwrap();
    assert_eq!(host.tabs()[new_idx].group_id.as_deref(), Some(gid.as_str()));

    let closed_count = host.close_tab_group(&gid).unwrap();
    assert_eq!(closed_count, 3);
    assert!(
        host.tab_groups().is_empty(),
        "empty group must be auto-pruned after closing all members"
    );

    // Create another group and ungroup it -> members preserved, group removed.
    let gid2 = host.create_group_with_tab(0, "临时", "cyan").unwrap();
    let tabs_before = host.tabs().len();
    assert_eq!(host.ungroup_tab_group(&gid2).unwrap(), 1);
    assert_eq!(host.tabs().len(), tabs_before);
    assert!(host.tab_groups().is_empty());

    host.close_all().unwrap();
}

#[test]
fn plan078_tab_drag_reorder_pinned_bounds_group_adoption_and_escape_cancel() {
    let cfg = TempDir::new().unwrap();
    let mut host = test_host(&cfg);
    host.new_tab(); // 1
    host.new_tab(); // 2
    host.new_tab(); // 3
    let id0 = host.tabs()[0].id;
    let id1 = host.tabs()[1].id;
    let id2 = host.tabs()[2].id;
    let id3 = host.tabs()[3].id;

    // Pin tab 0 so unpinned drag cannot cross into pinned partition.
    assert!(host.toggle_pin_tab(0).unwrap());
    // Group tab 2 into "工作" (blue).
    let gid = host.create_group_with_tab(2, "工作", "blue").unwrap();
    assert_eq!(host.tabs()[2].id, id2);

    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    rt.sync_from_host(&host, false).unwrap();

    // Drag ungrouped tab 3 onto pinned slot 0 -> clamped to unpinned start (index 1).
    rt.dispatch_ui_event(&mut host, false, None, "TabDragStart", &[AceStateValue::Int(3)])
        .unwrap();
    assert_eq!(host.dragging_tab_id(), Some(id3));
    rt.dispatch_ui_event(&mut host, false, None, "TabDragOver", &[AceStateValue::Int(0)])
        .unwrap();
    assert_eq!(host.tabs()[0].id, id0, "pinned tab stays at index 0");
    assert_eq!(host.tabs()[1].id, id3, "dragged unpinned tab clamps after pinned");
    rt.dispatch_ui_event(&mut host, false, None, "TabDragEnd", &[])
        .unwrap();
    assert_eq!(host.dragging_tab_id(), None);

    // Drag ungrouped tab 1 (id3) onto grouped tab 2 (id2) -> adopts group `gid`!
    let target_idx = host.tabs().iter().position(|t| t.id == id2).unwrap();
    let from_idx = host.tabs().iter().position(|t| t.id == id3).unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TabDragStart",
        &[AceStateValue::Int(from_idx as i32)],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "TabDragOver",
        &[AceStateValue::Int(target_idx as i32)],
    )
    .unwrap();
    assert_eq!(
        host.tabs().iter().find(|t| t.id == id3).unwrap().group_id.as_deref(),
        Some(gid.as_str()),
        "dragging ungrouped tab onto grouped tab should adopt the target group"
    );

    // Escape during drag cancels and rolls back both order and group_id.
    rt.dispatch_ui_event(&mut host, false, None, "EscapeOverlay", &[])
        .unwrap();
    assert_eq!(host.dragging_tab_id(), None);
    let restored = host.tabs().iter().position(|t| t.id == id3).unwrap();
    assert_eq!(restored, from_idx);
    assert_eq!(host.tabs()[restored].group_id, None);
    assert!(host.tabs().iter().any(|t| t.id == id1));

    host.close_all().unwrap();
}

#[test]
fn plan078_context_menu_group_editor_styles_and_projected_events() {
    // 1. Validate all 8 curated colors produce zero unmapped tokens.
    for color in TAB_GROUP_COLORS {
        for active in [false, true] {
            for grouped in [false, true] {
                for dragging in [false, true] {
                    let (row_s, grip_s, pill_s) =
                        tab_group_styles(color, active, grouped, dragging);
                    for (label, s) in [
                        ("row_style", row_s),
                        ("grip_style", grip_s),
                        ("pill_style", pill_s),
                    ] {
                        let (_, unmapped) = Style::parse_reported(&s);
                        assert!(
                            unmapped.is_empty(),
                            "color={color} {label} has unmapped tokens {unmapped:?}: {s}"
                        );
                    }
                }
            }
        }
    }

    // 2. Verify projected View carries MouseArea drag handlers on tab rows and on_right_click on buttons.
    let cfg = TempDir::new().unwrap();
    let mut host = test_host(&cfg);
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    rt.sync_from_host(&host, false).unwrap();
    let frame = rt.frame().unwrap();
    let projected = project_auto_view(&frame, &View::empty());
    assert!(
        find_mouse_area_with_drag(&projected),
        "expected tab row wrapped in View::MouseArea with drag/context events"
    );
    assert!(
        find_button_with_right_click(&projected),
        "expected tab button with on_right_click"
    );

    // 3. Open Tab Context Menu -> Create group -> Edit name & color -> Escape closes editor.
    rt.dispatch_ui_event(&mut host, false, None, "OpenTabMenu", &[AceStateValue::Int(0)])
        .unwrap();
    assert!(host.tab_menu_open());
    let mut menu_texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut menu_texts);
    assert!(menu_texts.iter().any(|t| t == "新建分组并加入"), "{menu_texts:?}");

    let frame_menu = rt.frame().unwrap();
    assert!(
        find_frame_event(frame_menu.view(), "onclick", "CreateTabGroupForTab", Some("新建分组并加入")).is_some()
    );
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "CreateTabGroupForTab",
        &[AceStateValue::Int(0)],
    )
    .unwrap();
    assert!(!host.tab_menu_open());
    assert!(host.group_editor_open());
    let gid = host.tab_groups()[0].id.clone();

    let mut editor_texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut editor_texts);
    assert!(editor_texts.iter().any(|t| t == "编辑标签分组"), "{editor_texts:?}");

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditTabGroupName",
        &[AceStateValue::Str("灵感".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "SaveTabGroupName", &[])
        .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SetTabGroupColor",
        &[AceStateValue::Str(gid.clone()), AceStateValue::Str("purple".into())],
    )
    .unwrap();
    assert_eq!(host.tab_groups()[0].name, "灵感");
    assert_eq!(host.tab_groups()[0].color, "purple");

    rt.dispatch_ui_event(&mut host, false, None, "EscapeOverlay", &[])
        .unwrap();
    assert!(!host.group_editor_open());

    host.close_all().unwrap();
}

#[test]
fn plan078_tab_groups_session_persistence_and_tab_search_badges() {
    // 1. Roundtrip v1 session.json with pinned tab + grouped tabs.
    let cfg = TempDir::new().unwrap();
    let store = SessionStore::new(cfg.path().to_path_buf());
    store
        .save(&SessionSnapshot {
            version: SESSION_SCHEMA_VERSION,
            clean_shutdown: true,
            active_index: 1,
            tabs: vec![
                SavedTab {
                    address: "app://auto.gallery/".into(),
                    title: "Gallery".into(),
                    route: auto_scape::browser_shell::HistoryRoute::App,
                    pinned: true,
                    group_id: None,
                },
                SavedTab {
                    address: "app://auto.demo.counter/".into(),
                    title: "Counter".into(),
                    route: auto_scape::browser_shell::HistoryRoute::App,
                    pinned: false,
                    group_id: Some("grp-7".into()),
                },
            ],
            tab_groups: vec![TabGroup {
                id: "grp-7".into(),
                name: "工具集".into(),
                color: "amber".into(),
                collapsed: true,
            }],
        })
        .unwrap();

    let mut host = test_host(&cfg);
    host.restore_session().unwrap();
    assert_eq!(host.tabs().len(), 2);
    assert!(host.tabs()[0].pinned);
    assert_eq!(host.tabs()[1].group_id.as_deref(), Some("grp-7"));
    assert_eq!(host.tab_groups().len(), 1);
    assert_eq!(host.tab_groups()[0].name, "工具集");
    assert_eq!(host.tab_groups()[0].color, "amber");

    // Next created group gets ID >= grp-8 (no collision with restored grp-7).
    let next_gid = host.create_tab_group("新组", "slate");
    assert_eq!(next_gid, "grp-8");

    // Tab Search (`Ctrl+Shift+A`) displays `[工具集]` badge and filters by group name.
    host.open_tab_search();
    host.set_tab_search_query("工具集".into());
    let hits = host.tab_search_open_tabs();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].1.contains("[工具集]"), "expected group badge in tab search: {:?}", hits[0]);

    // 2. Legacy v1 session.json (without tab_groups / pinned / group_id) still loads cleanly.
    let legacy_dir = TempDir::new().unwrap();
    let legacy_path = legacy_dir.path().join("session.json");
    std::fs::write(
        &legacy_path,
        r#"{"version":1,"clean_shutdown":true,"active_index":0,"tabs":[{"address":"app://auto.gallery/","title":"Gallery","route":"app"}]}"#,
    )
    .unwrap();
    let legacy_store = SessionStore::new(legacy_dir.path().to_path_buf());
    match legacy_store.load() {
        SessionLoad::Loaded(snap) => {
            assert_eq!(snap.tabs.len(), 1);
            assert!(!snap.tabs[0].pinned);
            assert_eq!(snap.tabs[0].group_id, None);
            assert!(snap.tab_groups.is_empty());
        }
        other => panic!("expected legacy v1 session load, got {other:?}"),
    }

    host.close_all().unwrap();
}
