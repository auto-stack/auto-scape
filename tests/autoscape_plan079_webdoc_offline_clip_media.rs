use auto_scape::auto_shell::{project_auto_view, render_outlet_content, AutoShellRuntime, ShellAutoMsg};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, WebDocPage};
use auto_scape::web_clipper::{ClipMediaAsset, ClipMediaKind, ClipMode};
use auto_scape::webdoc_media::{
    render_webdoc_view, WEBDOC_IMAGE_CARD_STYLE, WEBDOC_IMAGE_STYLE, WEBDOC_OPEN_BTN_STYLE,
    WEBDOC_PLACEHOLDER_STYLE, WEBDOC_SCROLL_STYLE, WEBDOC_THUMB_STYLE, WEBDOC_VIDEO_CARD_STYLE,
};
use auto_ui_runtime::ui::style::Style;
use auto_ui_runtime::ui::View;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread;
use tempfile::TempDir;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
    b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xDE,
];

fn spawn_media_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mp4_bytes: Vec<u8> = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isomstub-video-bytes".to_vec();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let first = req.lines().next().unwrap_or("");
            let (ct, body): (&str, &[u8]) = if first.contains("/hero.png") {
                ("image/png", TINY_PNG)
            } else if first.contains("/poster.png") {
                ("image/png", TINY_PNG)
            } else if first.contains("/demo.mp4") {
                ("video/mp4", &mp4_bytes)
            } else {
                ("text/plain", b"not found")
            };
            let status = if ct == "text/plain" {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(header.as_bytes());
            let _ = s.write_all(body);
        }
    });
    format!("http://{addr}")
}

fn collect_images<M: Clone + std::fmt::Debug>(view: &View<M>, out: &mut Vec<String>) {
    match view {
        View::Image { src, .. } => out.push(src.clone()),
        View::Column { children, .. } | View::Row { children, .. } => {
            for c in children {
                collect_images(c, out);
            }
        }
        View::Grid { cells, .. } => {
            for c in cells {
                collect_images(c, out);
            }
        }
        View::Scrollable { child, .. }
        | View::Container { child, .. }
        | View::MouseArea { content: child, .. } => collect_images(child, out),
        View::Overlay { base, content, .. } => {
            collect_images(base, out);
            collect_images(content, out);
        }
        _ => {}
    }
}

fn view_debug_contains<M: Clone + std::fmt::Debug>(view: &View<M>, needle: &str) -> bool {
    format!("{view:?}").contains(needle)
}

#[test]
fn plan079_clip_preview_renders_offline_images_as_real_view_image_in_scrollable_outlet() {
    let media_url = spawn_media_server();
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    let html = format!(
        r#"<html><head><title>Offline Clip Demo</title></head><body>
        <article>
          <h1>Offline Clip Demo</h1>
          <p>Paragraph before media.</p>
          <img src="{media_url}/hero.png" alt="Hero Diagram" />
          <video src="{media_url}/demo.mp4" poster="{media_url}/poster.png" title="Walkthrough"></video>
          <p>Paragraph after media.</p>
        </article></body></html>"#
    );
    let rec = host
        .clip_from_html(
            &format!("{media_url}/article"),
            &html,
            ClipMode::Article,
            "Author",
            "LocalDemo",
            "2026-12-26",
            "My offline note",
            vec!["clip".into()],
            true,
            0,
        )
        .expect("clip article with offline media");
    assert!(!rec.media.is_empty(), "expected downloaded media assets");
    assert!(
        rec.media.iter().any(|m| m.kind == ClipMediaKind::Image),
        "expected cached image asset: {:?}",
        rec.media
    );
    assert!(
        rec.media.iter().any(|m| m.kind == ClipMediaKind::Video),
        "expected cached video asset: {:?}",
        rec.media
    );

    host.open_clip_in_tab(&rec.clip_id).expect("open clip in tab");
    let outlet = render_outlet_content(&host, 1);
    assert!(
        matches!(outlet, View::Scrollable { .. }),
        "WebDoc outlet should be vertically scrollable"
    );

    let mut imgs = Vec::new();
    collect_images(&outlet, &mut imgs);
    assert!(
        imgs.len() >= 2,
        "expected hero + poster rendered as real View::Image nodes, got {imgs:?}"
    );
    for src in &imgs {
        assert!(
            Path::new(src).is_file(),
            "View::Image src must exist locally on disk: {src}"
        );
        assert!(
            src.contains("assets"),
            "View::Image src should resolve inside clip assets dir: {src}"
        );
    }

    assert!(view_debug_contains(&outlet, "Offline Clip Demo"));
    assert!(view_debug_contains(&outlet, "Paragraph before media."));
    assert!(view_debug_contains(&outlet, "离线媒体附件"));
    assert!(view_debug_contains(&outlet, "🎬"));
    assert!(view_debug_contains(&outlet, "打开原视频链接"));

    host.close_all().unwrap();
}

#[test]
fn plan079_webdoc_blocks_path_traversal_remote_images_and_code_fence_images() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path().join("clip-sec");
    let assets = base.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let ok_png = assets.join("ok.png");
    std::fs::write(&ok_png, TINY_PNG).unwrap();
    let outside_png = tmp.path().join("outside.png");
    std::fs::write(&outside_png, TINY_PNG).unwrap();

    let body = [
        "# Security Check",
        "",
        "![safe](assets/ok.png)",
        "",
        "![escape](../outside.png)",
        "",
        "![remote](https://example.com/unfetched.png)",
        "",
        "```md",
        "![in-code](assets/ok.png)",
        "```",
    ]
    .join("\n");

    let web = WebDocPage {
        address: "clip://sec/clip.ad".into(),
        canonical: "clip://sec/clip.ad".into(),
        title: "Security Check".into(),
        release: "web-clip".into(),
        app_id: "autoscape.clipper".into(),
        body,
        sha256_hex: "0000".into(),
        base_dir: Some(base),
        media_assets: Vec::new(),
    };
    let on_open = |u: String| u;
    let view = render_webdoc_view(&web, Some(&on_open));
    let mut imgs = Vec::new();
    collect_images(&view, &mut imgs);
    assert_eq!(
        imgs.len(),
        1,
        "only the safe local image outside code fence should render as View::Image: {imgs:?}"
    );
    assert!(imgs[0].ends_with("ok.png"));
    assert!(view_debug_contains(&view, "未离线缓存"));
    assert!(view_debug_contains(&view, "打开原链接"));
    assert!(view_debug_contains(&view, "![in-code](assets/ok.png)"));
}

#[test]
fn plan079_unreferenced_cached_image_and_svgdoc_render_cleanly() {
    for (name, s) in [
        ("WEBDOC_SCROLL_STYLE", WEBDOC_SCROLL_STYLE),
        ("WEBDOC_IMAGE_CARD_STYLE", WEBDOC_IMAGE_CARD_STYLE),
        ("WEBDOC_IMAGE_STYLE", WEBDOC_IMAGE_STYLE),
        ("WEBDOC_THUMB_STYLE", WEBDOC_THUMB_STYLE),
        ("WEBDOC_PLACEHOLDER_STYLE", WEBDOC_PLACEHOLDER_STYLE),
        ("WEBDOC_VIDEO_CARD_STYLE", WEBDOC_VIDEO_CARD_STYLE),
        ("WEBDOC_OPEN_BTN_STYLE", WEBDOC_OPEN_BTN_STYLE),
    ] {
        let (_, unmapped) = Style::parse_reported(s);
        assert!(
            unmapped.is_empty(),
            "{name} has unmapped style tokens {unmapped:?}: {s}"
        );
    }

    let tmp = TempDir::new().unwrap();
    let base = tmp.path().join("clip-extra");
    let assets = base.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let extra_png = assets.join("extra.png");
    std::fs::write(&extra_png, TINY_PNG).unwrap();

    let web = WebDocPage {
        address: "clip://extra/clip.ad".into(),
        canonical: "clip://extra/clip.ad".into(),
        title: "Inline SVG & Extra Asset".into(),
        release: "web-clip".into(),
        app_id: "autoscape.clipper".into(),
        body: "![inline-icon](svgdoc:<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'/>)\n".into(),
        sha256_hex: "1111".into(),
        base_dir: Some(base),
        media_assets: vec![ClipMediaAsset {
            kind: ClipMediaKind::Image,
            original_url: "https://example.com/extra.png".into(),
            local_path: extra_png.to_string_lossy().to_string(),
            mime: "image/png".into(),
            bytes: TINY_PNG.len() as u64,
            sha256: "abcd".into(),
            caption: "Extra Gallery Image".into(),
        }],
    };
    let view = render_webdoc_view::<()>(&web, None);
    let mut imgs = Vec::new();
    collect_images(&view, &mut imgs);
    assert_eq!(imgs.len(), 2, "expected svgdoc + unreferenced extra image: {imgs:?}");
    assert!(imgs.iter().any(|s| s.starts_with("svgdoc:")));
    assert!(imgs.iter().any(|s| s.ends_with("extra.png")));
    assert!(view_debug_contains(&view, "内联 SVG"));
    assert!(view_debug_contains(&view, "离线媒体附件"));
    assert!(view_debug_contains(&view, "Extra Gallery Image"));
}

#[test]
fn plan079_auto_shell_projects_webdoc_local_png_into_full_browser_view() {
    let media_url = spawn_media_server();
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let html = format!(
        r#"<html><head><title>Shell Embed</title></head><body><article><h1>Shell Embed</h1><img src="{media_url}/hero.png" alt="Embedded" /></article></body></html>"#
    );
    let rec = host
        .clip_from_html(
            &format!("{media_url}/embed"),
            &html,
            ClipMode::Article,
            "",
            "",
            "",
            "",
            Vec::new(),
            true,
            0,
        )
        .unwrap();
    host.open_clip_in_tab(&rec.clip_id).unwrap();

    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");
    rt.sync_from_host(&host, false).unwrap();
    let frame = rt.frame().unwrap();
    let outlet = render_outlet_content(&host, frame.revision);
    let projected: View<ShellAutoMsg> = project_auto_view(&frame, &outlet);

    let mut imgs = Vec::new();
    collect_images(&projected, &mut imgs);
    assert!(
        imgs.iter().any(|s| s.contains("assets") && Path::new(s).is_file()),
        "expected projected full shell view to embed local clip PNG: {imgs:?}"
    );

    host.close_all().unwrap();
}
