#![cfg(windows)]

use auto_scape::auto_shell::{collect_frame_texts, render_outlet_content, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, ShellAppKind};
use auto_scape::webview_probe::WebViewProbeOptions;
use std::path::PathBuf;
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

#[test]
fn p026_v01_bookmark_folders_and_html_roundtrip() {
    let cfg1 = TempDir::new().unwrap();
    let export_dir = TempDir::new().unwrap();
    let html_path = export_dir.path().join("bookmarks.html");

    let mut host1 = AutoscapeHost::with_roots(fixture_root(), cfg1.path().to_path_buf());
    host1.navigate("app://auto.demo.counter/").unwrap();
    host1.step();
    host1.add_favorite().unwrap();
    host1.set_bookmark_folder(0, "Work/Tools").unwrap();
    host1.navigate("app://auto.demo.clock/").unwrap();
    host1.step();
    host1.add_favorite().unwrap();
    host1.set_bookmark_folder(1, "Work\\Time").unwrap();

    assert_eq!(host1.list_bookmark_folders(), vec!["Work/Time", "Work/Tools"]);
    let bytes = host1.export_bookmarks_html(&html_path).unwrap();
    assert!(bytes > 50);

    // Append an unsafe javascript link and a duplicate link.
    let mut raw = std::fs::read_to_string(&html_path).unwrap();
    raw.push_str("<DT><A HREF=\"javascript:alert(1)\">Bad</A>\n");
    std::fs::write(&html_path, raw).unwrap();
    host1.close_all().unwrap();

    let cfg2 = TempDir::new().unwrap();
    let mut host2 = AutoscapeHost::with_roots(fixture_root(), cfg2.path().to_path_buf());
    let imported = host2.import_bookmarks_html(&html_path).unwrap();
    assert_eq!(imported, 2);
    assert_eq!(
        host2.bookmark_folder("app://auto.demo.counter/"),
        "Work/Tools"
    );
    assert_eq!(host2.bookmark_folder("app://auto.demo.clock/"), "Work/Time");

    // Re-importing the same file skips duplicates.
    let reimported = host2.import_bookmarks_html(&html_path).unwrap();
    assert_eq!(reimported, 0);
    host2.close_all().unwrap();
}

#[test]
fn p026_v02_reader_mode_and_v03_export() {
    let cfg = TempDir::new().unwrap();
    let out_dir = TempDir::new().unwrap();
    let mut host = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );
    let mut rt = AutoShellRuntime::from_host(&host, false).expect(".at shell compiles");

    let tab_id = host.active_tab().id;
    let html = r#"<html><head><title>Web Page</title></head><body>
      <nav>Sidebar Noise</nav>
      <article>
        <h1>AutoDown Reader Demo</h1>
        <script>evil()</script>
        <p>Clean body with <a href="https://example.org/doc">reference</a> and 中文.</p>
        <ul><li>Point A</li><li>Point B</li></ul>
        <blockquote>Notable quote</blockquote>
      </article>
      <footer>Foot Noise</footer>
    </body></html>"#;

    host.apply_reader_html(tab_id, "https://example.org/article", html)
        .unwrap();
    assert!(host.in_reader_mode());
    assert!(matches!(
        host.active_tab().committed.as_ref().map(|p| &p.target.kind),
        Some(ShellAppKind::WebDoc)
    ));

    rt.sync_from_host(&host, false).unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("AutoDown 阅读模式")));

    let outlet = render_outlet_content(&host, rt.revision());
    let rendered = format!("{outlet:?}");
    assert!(rendered.contains("AutoDown Reader Demo"));
    assert!(!rendered.contains("Sidebar Noise"));

    // Export reader doc to Markdown and HTML.
    let md_path = out_dir.path().join("reader.md");
    let html_path = out_dir.path().join("reader.html");
    host.export_active_page(&md_path).unwrap();
    host.export_active_page(&html_path).unwrap();
    let md = std::fs::read_to_string(&md_path).unwrap();
    let exported_html = std::fs::read_to_string(&html_path).unwrap();
    assert!(md.contains("AutoDown Reader Demo"));
    assert!(exported_html.contains("<!DOCTYPE html>"));

    // Default export writes under <config_root>/exports.
    let default_path = host.export_active_page_default().unwrap();
    assert!(default_path.exists());

    // Exit reader mode navigates back to source URL.
    host.exit_reader_mode().unwrap();
    assert!(!host.in_reader_mode());

    host.close_all().unwrap();
}

#[test]
fn p026_v04_tab_pin_group_reorder_and_mute() {
    let cfg = TempDir::new().unwrap();
    let mut host = enable_dummy_webview(
        AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf()),
        cfg.path(),
    );

    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    host.new_tab();
    host.navigate("app://auto.demo.clock/").unwrap();
    host.step();
    let clock_id = host.active_tab().id;

    // Pin Clock (index 2) -> moves to pinned prefix (index 0) and stays active.
    assert!(host.toggle_pin_tab(2).unwrap());
    assert_eq!(host.tabs()[0].id, clock_id);
    assert!(host.tabs()[0].pinned);
    assert_eq!(host.active_index(), 0);

    // Pinned tab cannot move past unpinned partition.
    host.move_tab(0, 2).unwrap();
    assert_eq!(host.tabs()[0].id, clock_id);

    // Unpinned tabs can reorder within unpinned partition while keeping active tab intact.
    let tab1_id = host.tabs()[1].id;
    let tab2_id = host.tabs()[2].id;
    host.move_tab(1, 2).unwrap();
    assert_eq!(host.tabs()[1].id, tab2_id);
    assert_eq!(host.tabs()[2].id, tab1_id);
    assert_eq!(host.active_tab().id, clock_id);

    // Tab groups & collapse.
    let gid = host.create_tab_group("Research", "indigo");
    host.assign_tab_group(1, Some(gid.clone())).unwrap();
    assert_eq!(host.tab_group_name(&gid), Some("Research"));
    assert!(host.toggle_tab_group_collapsed(&gid).unwrap());

    // Mute toggles and decorates display title in `.at` shell.
    assert!(host.toggle_mute_tab(0).unwrap());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();
    rt.sync_from_host(&host, false).unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("📌") && t.contains("🔇")));
    assert!(texts.iter().any(|t| t.contains("[Research]")));

    host.close_all().unwrap();
}
