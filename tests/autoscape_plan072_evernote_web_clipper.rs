use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::web_clipper::{
    build_clip_extract_script, extract_clip_autodown, prepare_notes_sync_body, sha256_hex,
    ClipMediaKind, ClipMode, NotesFeaturePackClient, WebClipperStore, MAX_NOTES_BODY_BYTES,
    NOTES_FP_INTERFACE,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use tempfile::TempDir;

fn spawn_media_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    // Minimal valid PNG header + bytes and MP4 stub.
    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
        b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
        0x00, 0x90, 0x77, 0x53, 0xDE,
    ];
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
            let (ct, body) = if first.contains("/hero.png") {
                ("image/png", png_bytes.as_slice())
            } else if first.contains("/poster.png") {
                ("image/png", png_bytes.as_slice())
            } else if first.contains("/demo.mp4") {
                ("video/mp4", mp4_bytes.as_slice())
            } else {
                ("text/plain", b"not found".as_slice())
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

#[derive(Default)]
struct RealNotesMockLog {
    capture_bodies: Vec<Value>,
    asset_imports: Vec<Value>,
    tag_updates: Vec<Value>,
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos;
            break;
        }
    }
    let header = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let content_len = header
        .lines()
        .find_map(|l| {
            let lower = l.to_ascii_lowercase();
            lower
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let body_start = header_end + 4;
    while buf.len() < body_start + content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[body_start..]).to_string();
    let first_line = header.lines().next().unwrap_or("").to_string();
    Some((first_line, body))
}

fn spawn_real_autonotes_server(reject_capture: bool) -> (String, Arc<Mutex<RealNotesMockLog>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let log = Arc::new(Mutex::new(RealNotesMockLog::default()));
    let log_c = Arc::clone(&log);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let Some((first_line, body)) = read_http_request(&mut s) else {
                continue;
            };
            let resp_body = if first_line.starts_with("GET /api/health") {
                // Real auto-notes can double-encode JSON strings.
                let inner = json!({"status": "ok", "interface": NOTES_FP_INTERFACE}).to_string();
                serde_json::to_string(&inner).unwrap()
            } else if first_line.starts_with("POST /api/entry/v1/source/capture") {
                let v: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                log_c.lock().unwrap().capture_bodies.push(v.clone());
                if reject_capture {
                    json!({"ok": false, "err_code": "unauthorized", "err_detail": "bad cred"})
                        .to_string()
                } else {
                    json!({
                        "ok": true,
                        "note": {"note_id": "n-77", "revision": 3},
                        "receipt": {"note_id": "n-77", "status": "committed"}
                    })
                    .to_string()
                }
            } else if first_line.starts_with("POST /api/assets/v1/import") {
                let v: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                log_c.lock().unwrap().asset_imports.push(v);
                json!({"ok": true, "asset_id": "a-1"}).to_string()
            } else if first_line.starts_with("POST /api/fp/v1/tags") {
                let v: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                log_c.lock().unwrap().tag_updates.push(v);
                json!({"ok": true, "revision": 4}).to_string()
            } else {
                json!({"ok": false, "err_code": "not_found"}).to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}"), log)
}

#[test]
fn plan072_strips_ads_banners_popups_and_formats_rich_autodown_with_media() {
    let js = build_clip_extract_script(ClipMode::Article);
    assert!(js.contains("cloneNode(true)"));
    assert!(js.contains("data-autoscape-video"));
    assert!(js.contains("bilibili.com"));
    assert!(js.contains("stripped_noise_count"));

    let raw_html = r#"
    <!DOCTYPE html>
    <html>
      <head>
        <title>Rust Deep Dive - Blog</title>
        <meta property="og:title" content="Rust Deep Dive" />
        <meta name="author" content="Alice" />
        <meta property="og:site_name" content="Example Tech" />
        <meta property="article:published_time" content="2026-12-20" />
        <style>.ad { color: red; }</style>
        <script>console.log("tracker");</script>
      </head>
      <body>
        <nav class="navbar"><a href="/">Home</a><a href="/pricing">Pricing</a></nav>
        <div class="cookie-banner">Accept cookies popup text!</div>
        <div class="ad-banner">BUY NOW SPONSORED AD</div>
        <div style="display: none">Hidden SEO spam text</div>
        <aside class="sidebar">Related junk sidebar</aside>
        <article class="post-content">
          <h1>Rust Deep Dive</h1>
          <div class="ad-unit">Inline ad unit must be stripped</div>
          <p>This is a <strong>real article</strong> with <a href="javascript:alert(1)">bad link</a> and <a href="/docs/guide">good link</a>.</p>
          <h2>Code Example</h2>
          <pre><code class="language-rust">fn main() { println!("hi"); }</code></pre>
          <table>
            <thead><tr><th>Feature</th><th>Status</th></tr></thead>
            <tbody><tr><td>AutoDown</td><td>Ready</td></tr></tbody>
          </table>
          <blockquote><p>Keep only useful knowledge.</p></blockquote>
          <ul><li>First point</li><li>Second point</li></ul>
          <figure>
            <img data-src="/images/arch.png" alt="Architecture" />
            <figcaption>System Architecture Diagram</figcaption>
          </figure>
          <img src="https://tracker.doubleclick.net/pixel.gif" width="1" height="1" alt="px" />
          <video poster="/images/video-poster.jpg" title="Walkthrough">
            <source src="/media/demo.mp4" type="video/mp4" />
          </video>
          <iframe src="https://player.bilibili.com/player.html?bvid=BV1xx411c7mD" title="B站讲解"></iframe>
          <iframe src="https://ads.example.com/frame"></iframe>
        </article>
        <div class="comments">User comment noise</div>
        <footer>Copyright Footer Noise</footer>
      </body>
    </html>
    "#;

    let clip = extract_clip_autodown(
        "https://tech.example.com/posts/rust",
        raw_html,
        ClipMode::Article,
        "",
        "",
        "",
        "重点关注视频讲解部分",
        &["rust".into(), "knowledge".into()],
        2,
    );

    assert_eq!(clip.title, "Rust Deep Dive");
    assert_eq!(clip.author, "Alice");
    assert_eq!(clip.site_name, "Example Tech");
    assert_eq!(clip.published_at, "2026-12-20");
    assert!(clip.stripped_noise_count >= 10, "got {}", clip.stripped_noise_count);

    let ad = &clip.autodown_body;
    assert!(ad.contains("# Rust Deep Dive"));
    assert!(ad.contains("$callout(type: \"info\", title: \"网页剪藏来源\")"));
    assert!(ad.contains("$callout(type: \"tip\", title: \"剪藏笔记\")"));
    assert!(ad.contains("重点关注视频讲解部分"));
    assert!(ad.contains("**real article**"));
    assert!(ad.contains("[good link](https://tech.example.com/docs/guide)"));
    assert!(!ad.contains("javascript:alert"));
    assert!(ad.contains("```rust\nfn main() { println!(\"hi\"); }\n```"));
    assert!(ad.contains("| Feature | Status |"));
    assert!(ad.contains("| --- | --- |"));
    assert!(ad.contains("> Keep only useful knowledge."));
    assert!(ad.contains("- First point"));
    assert!(ad.contains("![Architecture](https://tech.example.com/images/arch.png)"));
    assert!(ad.contains("*System Architecture Diagram*"));
    assert!(ad.contains("![Walkthrough](https://tech.example.com/images/video-poster.jpg)"));
    assert!(ad.contains("$callout(type: \"note\", title: \"视频: Walkthrough\")"));
    assert!(ad.contains("https://tech.example.com/media/demo.mp4"));
    assert!(ad.contains("$callout(type: \"note\", title: \"视频: B站讲解\")"));

    // Noise must be gone!
    for noise in [
        "Accept cookies",
        "BUY NOW SPONSORED AD",
        "Hidden SEO spam",
        "Related junk sidebar",
        "Inline ad unit",
        "User comment noise",
        "Copyright Footer Noise",
        "doubleclick.net",
        "ads.example.com",
    ] {
        assert!(!ad.contains(noise), "noise leaked: {noise}");
    }

    // Bookmark & Selection modes.
    let bm = extract_clip_autodown(
        "https://tech.example.com/posts/rust",
        raw_html,
        ClipMode::Bookmark,
        "",
        "",
        "",
        "稍后再看",
        &[],
        0,
    );
    assert!(bm.autodown_body.contains("模式：书签"));
    assert!(bm.autodown_body.contains("稍后再看"));

    let sel = extract_clip_autodown(
        "https://tech.example.com/posts/rust",
        "<p>Just the <strong>highlighted</strong> sentence.</p>",
        ClipMode::Selection,
        "",
        "",
        "",
        "",
        &[],
        0,
    );
    assert!(sel.autodown_body.contains("**highlighted**"));
}

#[test]
fn plan072_offline_media_download_local_clip_ad_and_jade_bundle_with_attachments() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let media_base = spawn_media_server();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    let html = format!(
        r#"<html><head><title>Media Clip</title></head><body>
        <article>
          <p>Offline media caching test paragraph with enough length to pass readability scoring comfortably.</p>
          <img src="{media_base}/hero.png" alt="Hero" />
          <video poster="{media_base}/poster.png" title="DemoClip">
            <source src="{media_base}/demo.mp4" type="video/mp4" />
          </video>
        </article>
        </body></html>"#
    );
    let rec = host
        .clip_from_html(
            &format!("{media_base}/article.html"),
            &html,
            ClipMode::Article,
            "Tester",
            "Local",
            "2026-12-26",
            "Offline note",
            vec!["media".into()],
            true,
            0,
        )
        .unwrap();

    assert_eq!(rec.media.len(), 3, "expected hero img + poster + mp4");
    assert!(rec.media.iter().any(|m| m.kind == ClipMediaKind::Image));
    assert!(rec.media.iter().any(|m| m.kind == ClipMediaKind::Video));
    for m in &rec.media {
        assert!(Path::new(&m.local_path).exists());
        let bytes = std::fs::read(&m.local_path).unwrap();
        assert_eq!(sha256_hex(&bytes), m.sha256);
    }
    assert!(rec.autodown_body.contains("(assets/"));
    assert!(Path::new(&rec.autodown_path).exists());
    assert!(Path::new(&rec.snapshot_path).exists());

    // Persistence across store reopen.
    let reopened = WebClipperStore::open(cfg.path());
    let loaded = reopened.get_clip(&rec.clip_id).unwrap();
    assert_eq!(loaded.media.len(), 3);

    // Upgraded Jade bundle includes note.ad and SHA-256 verified attachments.
    let pkg = host.export_clip_to_jade_default(&rec.clip_id).unwrap();
    assert!(pkg.join("note.ad").exists());
    assert!(pkg.join("manifest.json").exists());
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(pkg.join("manifest.json")).unwrap())
            .unwrap();
    let atts = manifest["attachments"].as_array().unwrap();
    assert_eq!(atts.len(), 3);
    for a in atts {
        let rel = a["path"].as_str().unwrap();
        assert!(pkg.join(rel).exists());
    }

    // Delete clip cleans up index & directory.
    let clip_dir = Path::new(&rec.autodown_path).parent().unwrap().to_path_buf();
    assert!(host.delete_clip(&rec.clip_id).unwrap());
    assert!(host.clipper().get_clip(&rec.clip_id).is_none());
    assert!(!clip_dir.exists());
}

#[test]
fn plan072_real_autonotes_fpack_contract_nested_receipt_assets_tags_and_16k_truncation() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let (mock_url, log) = spawn_real_autonotes_server(false);
    let media_base = spawn_media_server();

    // Double-encoded health JSON unwrap.
    let client = NotesFeaturePackClient::new(&mock_url);
    let health = client.probe_health().unwrap();
    assert!(health.compatible);
    assert_eq!(health.interface, NOTES_FP_INTERFACE);

    // 16 KiB body truncation helper.
    let huge_para = "知识整理需要结构化的 AutoDown 文档。".repeat(800);
    let (truncated, was_trunc) = prepare_notes_sync_body(&huge_para);
    assert!(was_trunc);
    assert!(truncated.len() <= MAX_NOTES_BODY_BYTES);

    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.set_notes_fp_url(&mock_url);
    let html = format!(
        "<html><head><title>Long Article</title></head><body><article><p>{huge_para}</p><img src=\"{media_base}/hero.png\" alt=\"Hero\" /></article></body></html>"
    );
    let clip = host
        .clip_from_html(
            &format!("{media_base}/long"),
            &html,
            ClipMode::Article,
            "Bob",
            "NotesSite",
            "2026-12-26",
            "",
            vec![
                "rust".into(),
                "autonotes".into(),
                "evernote-clip".into(),
                "a".repeat(50), // should be capped to 32 bytes
            ],
            true,
            0,
        )
        .unwrap();

    let receipt = host
        .sync_clip_to_notes_fp_with_options(&clip.clip_id, "secret-cred", true)
        .unwrap();
    assert!(receipt.ok);
    assert_eq!(receipt.note_id, Some(77));
    assert_eq!(receipt.note_id_str.as_deref(), Some("n-77"));
    assert_eq!(receipt.revision, Some(3));
    assert_eq!(receipt.synced_assets, 2, "1 image + 1 full clip.ad");
    assert_eq!(receipt.synced_tags.len(), 4);
    assert!(receipt.synced_tags.iter().all(|t| t.len() <= 32));

    let g = log.lock().unwrap();
    assert_eq!(g.capture_bodies.len(), 1);
    let cap_text = g.capture_bodies[0]["text"].as_str().unwrap();
    assert!(cap_text.len() <= 16_384);
    assert_eq!(g.asset_imports.len(), 2);
    assert_eq!(g.asset_imports[0]["note_id"], "77");
    assert_eq!(g.asset_imports[0]["source"], "scape");
    assert_eq!(g.tag_updates.len(), 1);
    assert_eq!(g.tag_updates[0]["note_id"], "n-77");
    assert_eq!(g.tag_updates[0]["expected_revision"], 3);
    drop(g);

    // Non-offline rejection MUST return Err (must NOT hide behind handoff).
    let (reject_url, _) = spawn_real_autonotes_server(true);
    host.set_notes_fp_url(&reject_url);
    let rej = host.sync_clip_with_offline_fallback(&clip.clip_id, "bad-cred");
    assert!(rej.is_err());

    // Offline connection failure writes v1 Launcher handoff automatically.
    let dead_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    host.set_notes_fp_url(format!("http://127.0.0.1:{dead_port}"));
    let fb = host
        .sync_clip_with_offline_fallback(&clip.clip_id, "cred")
        .unwrap();
    assert!(fb.ok);
    assert_eq!(fb.endpoint, "handoff://incoming");
    assert!(Path::new(fb.handoff_path.as_deref().unwrap()).exists());
}

#[test]
fn plan072_at_shell_clipper_ui_and_mcp_53_tools_preserved() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "ToggleClipperPanel", &[])
        .unwrap();
    assert!(host.clipper_panel_open());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "SetClipMode",
        &[AceStateValue::Str("full_page".into())],
    )
    .unwrap();
    assert_eq!(host.clip_mode(), ClipMode::FullPage);
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditClipTags",
        &[AceStateValue::Str("rust, notes".into())],
    )
    .unwrap();
    assert_eq!(host.parse_clip_tags(), vec!["rust", "notes"]);
    rt.dispatch_ui_event(&mut host, false, None, "ToggleClipDownloadMedia", &[])
        .unwrap();
    assert!(!host.clip_download_media());
    rt.dispatch_ui_event(&mut host, false, None, "ToggleClipAutoSync", &[])
        .unwrap();
    assert!(host.clip_auto_sync_notes());
    rt.dispatch_ui_event(&mut host, false, None, "ToggleClipAutoSync", &[])
        .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "ClipActivePage", &[])
        .unwrap();
    let clips = host.clipper().list_clips(None);
    assert_eq!(clips.len(), 1);
    let cid = clips[0].clip_id.clone();

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "ExportClipJade",
        &[AceStateValue::Str(cid.clone())],
    )
    .unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OpenClipPreview",
        &[AceStateValue::Str(cid.clone())],
    )
    .unwrap();
    assert!(!host.clipper_panel_open());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "DeleteClip",
        &[AceStateValue::Str(cid)],
    )
    .unwrap();
    assert!(host.clipper().list_clips(None).is_empty());

    // MCP exact 53-tool contract preserved + rich HTML clip_save_page works.
    let pool = HeadlessContextPool::new(
        fixture,
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 53);

    let saved = sess
        .handle_mcp_message(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "clip_save_page",
                "arguments": {
                    "url": "https://example.com/mcp-test",
                    "mode": "article",
                    "note": "Via MCP",
                    "tags": ["mcp"],
                    "download_media": false,
                    "html": "<html><head><title>MCP Clip</title></head><body><div class='ad-banner'>JUNK</div><article><p>Clean MCP content paragraph.</p></article></body></html>"
                }
            }
        }))
        .unwrap();
    let text = saved["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("MCP Clip"));
    assert!(text.contains("Via MCP"));
    assert!(!text.contains("JUNK"));
}
