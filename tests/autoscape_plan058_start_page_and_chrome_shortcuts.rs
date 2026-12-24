use auto_scape::auto_shell::{
    collect_frame_texts, project_auto_view, AutoShellRuntime, ShellAutoMsg,
};
use auto_scape::browser_shell::{
    resolve_address_with_webview, AutoscapeHost, ShellAppKind, SHELL_ADDRESS_BLANK,
    SHELL_ADDRESS_SETTINGS_SHORTCUTS, SHELL_ADDRESS_START,
};
use auto_scape::top_site_visuals;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use auto_ui_runtime::ui::View;

fn has_grid_cols(view: &View<ShellAutoMsg>, expected_cols: usize) -> bool {
    match view {
        View::Grid { cols, cells, .. } => {
            *cols == expected_cols || cells.iter().any(|c| has_grid_cols(c, expected_cols))
        }
        View::Column { children, .. } | View::Row { children, .. } => {
            children.iter().any(|c| has_grid_cols(c, expected_cols))
        }
        View::MouseArea { content, .. } => has_grid_cols(content, expected_cols),
        View::Scrollable { child, .. } | View::Container { child, .. } => {
            has_grid_cols(child, expected_cols)
        }
        View::Overlay { base, content, .. } => {
            has_grid_cols(base, expected_cols) || has_grid_cols(content, expected_cols)
        }
        _ => false,
    }
}

fn has_image_src(view: &View<ShellAutoMsg>, expected_src: &str) -> bool {
    match view {
        View::Image { src, .. } => src == expected_src,
        View::Grid { cells, .. } => cells.iter().any(|c| has_image_src(c, expected_src)),
        View::Column { children, .. } | View::Row { children, .. } => {
            children.iter().any(|c| has_image_src(c, expected_src))
        }
        View::MouseArea { content, .. } => has_image_src(content, expected_src),
        View::Scrollable { child, .. } | View::Container { child, .. } => {
            has_image_src(child, expected_src)
        }
        View::Overlay { base, content, .. } => {
            has_image_src(base, expected_src) || has_image_src(content, expected_src)
        }
        _ => false,
    }
}

fn test_host(dir: &tempfile::TempDir) -> AutoscapeHost {
    let fixture_root = std::path::PathBuf::from(r"D:\autostack\auto-lang\experimental\ase-m0\fixtures");
    AutoscapeHost::with_roots(fixture_root, dir.path().to_path_buf())
}

#[test]
fn plan058_startup_and_new_tab_open_about_start_not_gallery_or_blank() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(&dir);

    assert_eq!(host.tabs().len(), 1);
    assert_eq!(host.active_tab().committed_address(), Some(SHELL_ADDRESS_START));
    assert_eq!(host.active_tab().title(), "新标签页");
    assert!(host.active_tab_is_new_tab());
    assert!(host.status_line().contains("about:start"));
    assert!(AutoscapeHost::tab_is_start(host.active_tab()));

    // New tab also opens about:start.
    host.new_tab();
    assert_eq!(host.tabs().len(), 2);
    assert_eq!(host.active_tab().committed_address(), Some(SHELL_ADDRESS_START));
    assert_eq!(host.active_tab().title(), "新标签页");

    // Bookmarking about:start must be refused.
    let fav_err = host.add_favorite().expect_err("about:start cannot be bookmarked");
    assert!(fav_err.contains("about:start"), "{fav_err}");

    // Closing about:start must NOT enter closed_tabs stack.
    let closed_before = host.closed_tabs_len();
    host.close_tab(1).expect("close start tab");
    assert_eq!(host.closed_tabs_len(), closed_before);

    // about:start must NOT appear in browsing history.
    assert!(!host.history_records().iter().any(|r| r.address == SHELL_ADDRESS_START));

    // Manual about:blank and app://auto.gallery/ remain resolvable and functional.
    let blank = resolve_address_with_webview(SHELL_ADDRESS_BLANK, host.apps(), true).expect("blank");
    assert!(matches!(blank.kind, ShellAppKind::Blank));
    let start = resolve_address_with_webview(SHELL_ADDRESS_START, host.apps(), true).expect("start");
    assert!(matches!(start.kind, ShellAppKind::Start));
    let shortcuts_settings = resolve_address_with_webview(SHELL_ADDRESS_SETTINGS_SHORTCUTS, host.apps(), true)
        .expect("settings shortcuts");
    assert!(matches!(shortcuts_settings.kind, ShellAppKind::Settings));

    host.navigate("app://auto.gallery/").expect("nav gallery");
    for _ in 0..8 {
        host.step();
    }
    assert_eq!(host.active_tab().committed_address(), Some("app://auto.gallery/"));
    assert!(!AutoscapeHost::tab_is_start(host.active_tab()));
}

#[test]
fn plan058_start_page_renders_top_sites_card_grid_and_switches_to_cached_thumbnail() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(&dir);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    host.history_push_record_for_test("知乎", "https://www.zhihu.com/", now_ms);
    host.history_push_record_for_test("知乎", "https://www.zhihu.com/", now_ms - 1000);
    host.history_push_record_for_test("GitHub", "https://github.com/auto-stack/auto-scape", now_ms - 2000);
    // Internal pages must stay excluded.
    host.history_push_record_for_test("新标签页", SHELL_ADDRESS_START, now_ms);

    let top = host.top_sites(8);
    assert_eq!(top.len(), 2);
    assert!(!top.iter().any(|s| s.address == SHELL_ADDRESS_START));

    // Before thumbnail capture, preview_src uses a pastel SVG fallback.
    let vis_before = top_site_visuals::resolve_visuals(dir.path(), "知乎", "https://www.zhihu.com/");
    assert_eq!(vis_before.domain, "zhihu.com");
    assert!(vis_before.preview_src.starts_with("svgdoc:"));
    assert!(vis_before.icon_src.starts_with("svgdoc:"));

    let mut rt = AutoShellRuntime::new().expect("auto shell init");
    rt.sync_from_host(&mut host, false).expect("sync start");
    let frame = rt.frame().expect("frame");
    let mut texts = Vec::new();
    collect_frame_texts(frame.view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("AutoScape")), "missing hero title: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("常用网站")), "missing top sites heading: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("zhihu.com · 2 次")), "missing domain/visits card line: {texts:?}");

    let projected = project_auto_view(&frame, &View::empty());
    assert!(
        has_grid_cols(&projected, 4),
        "expected projected View::Grid {{ cols: 4 }} on about:start"
    );
    assert!(
        has_image_src(&projected, &vis_before.preview_src),
        "expected projected View::Image with fallback preview_src"
    );

    // Save a fake cached screenshot thumbnail and confirm visuals switch to the file path.
    let saved = top_site_visuals::save_thumbnail_bytes(
        dir.path(),
        "https://www.zhihu.com/",
        &vec![0xFFu8; 256],
        "jpg",
    )
    .expect("save thumbnail");
    let vis_after = top_site_visuals::resolve_visuals(dir.path(), "知乎", "https://www.zhihu.com/");
    assert_eq!(vis_after.preview_src, saved.to_string_lossy().to_string());

    // Gallery page must no longer contain the Start Page "常用网站" card section.
    host.navigate("app://auto.gallery/").expect("nav gallery");
    for _ in 0..8 {
        host.step();
    }
    rt.sync_from_host(&mut host, false).expect("sync gallery");
    let gallery_frame = rt.frame().expect("gallery frame");
    let mut gallery_texts = Vec::new();
    collect_frame_texts(gallery_frame.view(), &mut gallery_texts);
    assert!(gallery_texts.iter().any(|t| t == "Gallery"));
    assert!(!gallery_texts.iter().any(|t| t == "常用网站"));
}

#[test]
fn plan058_chrome_shortcuts_and_settings_cheat_sheet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(&dir);
    let mut rt = AutoShellRuntime::new().expect("auto shell init");
    rt.sync_from_host(&mut host, false).expect("sync start");

    // Open 3 tabs so we can test Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1..9.
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+T").expect("Ctrl+T"));
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+T").expect("Ctrl+T 2"));
    assert_eq!(host.tabs().len(), 3);
    assert_eq!(host.active_index(), 2);

    // Ctrl+Tab wraps to tab 0.
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+Tab").expect("Ctrl+Tab"));
    assert_eq!(host.active_index(), 0);

    // Ctrl+Shift+Tab wraps back to tab 2.
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+Shift+Tab").expect("Ctrl+Shift+Tab"));
    assert_eq!(host.active_index(), 2);

    // Ctrl+2 switches to tab index 1; Ctrl+9 switches to last tab (index 2); Ctrl+1 to index 0.
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+2").expect("Ctrl+2"));
    assert_eq!(host.active_index(), 1);
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+9").expect("Ctrl+9"));
    assert_eq!(host.active_index(), 2);
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+1").expect("Ctrl+1"));
    assert_eq!(host.active_index(), 0);

    // Ctrl+F4 closes active tab just like Ctrl+W.
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+F4").expect("Ctrl+F4"));
    assert_eq!(host.tabs().len(), 2);

    // Alt+D and F6 focus address bar.
    assert!(rt.dispatch_shortcut(&mut host, false, "Alt+D").expect("Alt+D"));
    assert!(rt.dispatch_shortcut(&mut host, false, "F6").expect("F6"));

    // Ctrl+J toggles downloads panel.
    host.set_downloads_panel_for_test(Some(auto_scape::downloads::Panel {
        available: true,
        open: false,
        unread: false,
        tasks: Vec::new(),
        error: String::new(),
    }));
    assert!(!host.downloads_panel().open);
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+J").expect("Ctrl+J"));
    assert!(host.downloads_panel().open);
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+J").expect("Ctrl+J close"));
    assert!(!host.downloads_panel().open);

    // Ctrl+Shift+B toggles favorites bar.
    let bar_before = host.favorites_bar_visible();
    assert!(rt.dispatch_shortcut(&mut host, false, "Ctrl+Shift+B").expect("Ctrl+Shift+B"));
    assert_ne!(host.favorites_bar_visible(), bar_before);

    // F11 toggles fullscreen.
    assert!(!host.is_fullscreen());
    assert!(rt.dispatch_shortcut(&mut host, false, "F11").expect("F11"));
    assert!(host.is_fullscreen());
    assert!(rt.dispatch_shortcut(&mut host, false, "F11").expect("F11 exit"));
    assert!(!host.is_fullscreen());

    // Open Settings shortcuts cheat-sheet section and check content.
    rt.dispatch_ui_event(&mut host, false, None, "OpenSettingsShortcuts", &[])
        .expect("open shortcuts settings");
    rt.sync_from_host(&mut host, false).expect("sync settings");
    assert_eq!(host.settings_section(), "shortcuts");
    let frame = rt.frame().expect("settings frame");
    let mut texts = Vec::new();
    collect_frame_texts(frame.view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("快捷键速查（Chrome 默认方案）")));
    assert!(texts.iter().any(|t| t.contains("Ctrl+Tab")));

    // Start page search box navigates via omnibox.
    assert!(rt.dispatch_shortcut(&mut host, false, "Alt+Home").expect("Alt+Home"));
    for _ in 0..8 {
        host.step();
    }
    assert_eq!(host.active_tab().committed_address(), Some(SHELL_ADDRESS_START));
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditStartQuery",
        &[AceStateValue::Str("app://auto.gallery/".into())],
    )
    .expect("edit start query");
    rt.dispatch_ui_event(&mut host, false, None, "SubmitStartQuery", &[])
        .expect("submit start query");
    for _ in 0..8 {
        host.step();
    }
    assert_eq!(host.active_tab().committed_address(), Some("app://auto.gallery/"));
}
