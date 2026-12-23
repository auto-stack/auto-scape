use auto_scape::auto_shell::{project_auto_view, AutoShellRuntime, ShellAutoMsg};
use auto_scape::browser_shell::AutoscapeHost;
use auto_scape::top_site_visuals;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use auto_ui_runtime::ui::View;

fn test_host(config_dir: &std::path::Path) -> AutoscapeHost {
    let fixture_root =
        std::path::PathBuf::from(r"D:\autostack\auto-lang\experimental\ase-m0\fixtures");
    AutoscapeHost::with_roots(fixture_root, config_dir.to_path_buf())
}

fn has_image_src(view: &View<ShellAutoMsg>, expected_src: &str) -> bool {
    match view {
        View::Image { src, .. } => src == expected_src,
        View::Grid { cells, .. } => cells.iter().any(|c| has_image_src(c, expected_src)),
        View::Column { children, .. } | View::Row { children, .. } => {
            children.iter().any(|c| has_image_src(c, expected_src))
        }
        View::MouseArea { content, .. } => has_image_src(content, expected_src),
        View::Overlay { base, content, .. } => {
            has_image_src(base, expected_src) || has_image_src(content, expected_src)
        }
        _ => false,
    }
}

#[test]
fn plan061_shortcut_add_edit_reorder_persist_and_ui_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    {
        let mut host = test_host(dir.path());
        let mut rt = AutoShellRuntime::new().expect("auto shell init");
        rt.sync_from_host(&mut host, false).expect("sync");

        // Add shortcut via UI events with bare domain (auto-prepends https://).
        rt.dispatch_ui_event(&mut host, false, None, "TopSiteStartAdd", &[])
            .expect("start add");
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "EditTopSiteTitle",
            &[AceStateValue::Str("知乎".into())],
        )
        .expect("edit title");
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "EditTopSiteUrl",
            &[AceStateValue::Str("www.zhihu.com".into())],
        )
        .expect("edit url");
        rt.dispatch_ui_event(&mut host, false, None, "TopSiteSaveEdit", &[])
            .expect("save add");

        // Add a second shortcut.
        host.save_top_site_shortcut(None, "GitHub", "github.com")
            .expect("add github");

        let top = host.top_sites(8);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].title, "知乎");
        assert_eq!(top[0].address, "https://www.zhihu.com");
        assert_eq!(top[1].title, "GitHub");
        assert_eq!(top[1].address, "https://github.com");

        // Edit GitHub title in-place via UI events.
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "TopSiteStartEdit",
            &[
                AceStateValue::Str("GitHub".into()),
                AceStateValue::Str("https://github.com".into()),
            ],
        )
        .expect("start edit");
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "EditTopSiteTitle",
            &[AceStateValue::Str("GitHub 代码".into())],
        )
        .expect("edit title");
        rt.dispatch_ui_event(&mut host, false, None, "TopSiteSaveEdit", &[])
            .expect("save edit");
        assert_eq!(host.top_sites(8)[1].title, "GitHub 代码");

        // Reorder: move GitHub left, then Zhihu is index 1.
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "TopSiteMoveLeft",
            &[AceStateValue::Str("https://github.com".into())],
        )
        .expect("move left");
        let after_left = host.top_sites(8);
        assert_eq!(after_left[0].address, "https://github.com");
        assert_eq!(after_left[1].address, "https://www.zhihu.com");

        // Move back right.
        rt.dispatch_ui_event(
            &mut host,
            false,
            None,
            "TopSiteMoveRight",
            &[AceStateValue::Str("https://github.com".into())],
        )
        .expect("move right");
        assert_eq!(host.top_sites(8)[0].address, "https://www.zhihu.com");

        // Move left again before restart to verify persistence of order & edited title.
        assert!(host.move_top_site("https://github.com", -1));
        host.close_all().expect("close");
    }

    let restarted = test_host(dir.path());
    let top = restarted.top_sites(8);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].title, "GitHub 代码");
    assert_eq!(top[0].address, "https://github.com");
    assert_eq!(top[1].title, "知乎");
    assert_eq!(top[1].address, "https://www.zhihu.com");
}

#[test]
fn plan061_favicon_cache_rejects_html_and_projects_into_start_page_image() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut host = test_host(dir.path());
    host.save_top_site_shortcut(None, "Rust", "https://www.rust-lang.org/")
        .expect("save shortcut");

    // HTML error pages must be rejected.
    assert!(
        top_site_visuals::save_favicon_bytes(
            dir.path(),
            "https://www.rust-lang.org/",
            b"<html><body>404 Not Found</body></html>",
        )
        .is_err()
    );

    // Valid PNG favicon is cached and projected into View::Image icon_src.
    let mut fake_png = b"\x89PNG\r\n\x1a\n".to_vec();
    fake_png.extend_from_slice(&[1u8; 40]);
    let saved_icon =
        top_site_visuals::save_favicon_bytes(dir.path(), "https://www.rust-lang.org/", &fake_png)
            .expect("save png favicon");
    let vis = top_site_visuals::resolve_visuals(dir.path(), "Rust", "https://www.rust-lang.org/");
    assert_eq!(vis.icon_src, saved_icon.to_string_lossy().to_string());

    let mut rt = AutoShellRuntime::new().expect("auto shell init");
    rt.sync_from_host(&mut host, false).expect("sync");
    let frame = rt.frame().expect("frame");
    let view = project_auto_view(&frame, &View::empty());
    assert!(
        has_image_src(&view, &vis.icon_src),
        "expected projected View::Image with cached favicon icon_src"
    );
}
