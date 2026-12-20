use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::web_clipper::{
    build_scape_source_snapshot, NotesFeaturePackClient, WebClipperStore, NOTES_FP_INTERFACE,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use tempfile::TempDir;

fn spawn_mock_notes_fp_server() -> (String, Arc<Mutex<BTreeSet<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(BTreeSet::new()));
    let seen_clone = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = vec![0u8; 32_768];
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first_line = req.lines().next().unwrap_or("");
            let body = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
            let resp_json = if first_line.starts_with("GET /api/health") {
                json!({"status": "ok", "interface": NOTES_FP_INTERFACE})
            } else if first_line.starts_with("POST /api/entry/v1/source/capture") {
                let v: Value = serde_json::from_str(body).unwrap_or(json!({}));
                let has_all = ["cred", "producer", "operation_id", "source_json", "text", "attachment_path", "attachment_name"]
                    .iter()
                    .all(|k| v.get(*k).is_some());
                let op_id = v.get("operation_id").and_then(|x| x.as_str()).unwrap_or("");
                let src: Value = v
                    .get("source_json")
                    .and_then(|x| x.as_str())
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(json!({}));
                let hash = src.get("source_hash").and_then(|x| x.as_str()).unwrap_or("");
                if !has_all || hash.is_empty() || hash == "v1" || src.as_object().map_or(0, |o| o.len()) > 7 {
                    json!({"ok": false, "err_code": "invalid_request", "err_detail": "bad envelope or source"})
                } else {
                    let mut guard = seen_clone.lock().unwrap();
                    let replayed = !guard.insert(op_id.to_string());
                    json!({"ok": true, "note_id": 42, "revision": 1, "replayed": replayed})
                }
            } else {
                json!({"ok": false, "err_code": "not_found"})
            };
            let body_s = resp_json.to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_s}",
                body_s.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}"), seen)
}

#[test]
fn plan043_clipper_persistence_notes_fp_sync_and_fallbacks() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let (mock_url, _seen) = spawn_mock_notes_fp_server();

    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    host.set_notes_fp_url(&mock_url);

    // Health probe matches notes.fpack/1.
    let client = NotesFeaturePackClient::new(&mock_url);
    let health = client.probe_health().unwrap();
    assert!(health.compatible);
    assert_eq!(health.interface, "notes.fpack/1");

    // Clip active page + highlight CRUD.
    let clip = host.clip_active_page(vec!["docs".into()]).unwrap();
    assert_eq!(clip.source_hash.len(), 64);
    assert_ne!(clip.source_hash, "v1");
    assert!(std::path::Path::new(&clip.snapshot_path).exists());

    let hl = host
        .add_highlight_to_clip(&clip.clip_id, "Key insight from page", "Remember this", "blue")
        .unwrap();
    assert_eq!(hl.color, "blue");

    // Persistence across reopen.
    let reopened = WebClipperStore::open(cfg.path());
    let loaded = reopened.get_clip(&clip.clip_id).unwrap();
    assert_eq!(loaded.highlights.len(), 1);
    assert_eq!(loaded.highlights[0].note, "Remember this");

    // Live sync to mock notes.fpack/1 (first call committed, second idempotent replayed=true).
    let r1 = host.sync_clip_to_notes_fp(&clip.clip_id, "scape-cred").unwrap();
    assert!(r1.ok);
    assert!(!r1.replayed);
    assert_eq!(r1.note_id, Some(42));
    let r2 = host.sync_clip_to_notes_fp(&clip.clip_id, "scape-cred").unwrap();
    assert!(r2.ok);
    assert!(r2.replayed);

    // Client-side rejects sentinel "v1" hash before any HTTP call.
    let mut bad_src = build_scape_source_snapshot(
        "https://example.com/a",
        "A",
        "Author",
        "Quote",
        "Body",
        "url",
        "https://example.com/a",
    )
    .unwrap();
    bad_src.source_hash = "v1".into();
    assert!(client
        .capture_source_adapter("c", "scape", "op-bad-1", &bad_src, "body", "", "")
        .is_err());

    // Offline Launcher handoff envelope.
    let handoff_dir = cfg.path().join("handoff");
    let env_path = host.export_clip_to_handoff(&clip.clip_id, &handoff_dir).unwrap();
    assert!(env_path.exists());
    let env_json: Value =
        serde_json::from_str(&std::fs::read_to_string(&env_path).unwrap()).unwrap();
    assert_eq!(env_json["schema_version"], 1);
    assert_eq!(env_json["producer"], "scape");

    // Offline Jade snapshot bundle + conflict protection.
    let jade_dir = cfg.path().join("jade-exports");
    let pkg = host.export_clip_to_jade(&clip.clip_id, &jade_dir, "exp-001").unwrap();
    assert!(pkg.join("note.json").exists());
    assert!(pkg.join("note.md").exists());
    assert!(pkg.join("note.txt").exists());
    assert!(pkg.join("source.json").exists());
    assert!(pkg.join("manifest.json").exists());

    // Different clip colliding on same export_id MUST fail with request_conflict.
    let clip2 = host
        .clipper_mut()
        .clip_page("https://other.example.com", "Other", "Bob", "Different body", vec![])
        .unwrap();
    let err = host
        .export_clip_to_jade(&clip2.clip_id, &jade_dir, "exp-001")
        .unwrap_err();
    assert!(err.contains("request_conflict"));
}

#[test]
fn plan043_at_shell_and_mcp_clipper_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let (mock_url, _) = spawn_mock_notes_fp_server();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "ToggleClipperPanel", &[])
        .unwrap();
    assert!(host.clipper_panel_open());
    rt.dispatch_ui_event(&mut host, false, None, "ClipActivePage", &[])
        .unwrap();
    assert_eq!(host.clipper().list_clips(None).len(), 1);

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
    assert!(list.len() >= 42);

    let saved = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"clip_save_page","arguments":{"tags":["mcp"]}}
        }))
        .unwrap();
    let cid = saved["result"]["structuredContent"]["clip_id"]
        .as_str()
        .unwrap()
        .to_string();

    let hl = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"clip_add_highlight","arguments":{"clip_id": cid, "quote":"Test quote", "note":"Test note"}}
        }))
        .unwrap();
    assert_eq!(hl["result"]["isError"], false);

    let sync = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"clip_sync_notes","arguments":{"clip_id": cid, "notes_url": mock_url}}
        }))
        .unwrap();
    assert_eq!(sync["result"]["structuredContent"]["ok"], true);
}
