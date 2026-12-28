use auto_scape::autolens::{
    build_lens_notes_payload, capture_lens_region, extract_lens_context, LensRegion,
};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::hybrid_memory::{HybridSearchMode, MemorySourceKind};
use auto_scape::mcp_server::McpSession;
use auto_scape::page_memory::PageMemoryIndex;
use auto_scape::web_clipper::NOTES_FP_INTERFACE;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use tempfile::TempDir;

fn spawn_mock_lens_notes_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = vec![0u8; 32_768];
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("");
            let body = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
            let resp_json = if first.starts_with("GET /api/health") {
                json!({"status": "ok", "interface": NOTES_FP_INTERFACE})
            } else if first.starts_with("POST /api/entry/v1/source/capture") {
                let v: Value = serde_json::from_str(body).unwrap_or(json!({}));
                let prod = v.get("producer").and_then(|x| x.as_str()).unwrap_or("");
                let att_path = v.get("attachment_path").and_then(|x| x.as_str()).unwrap_or("");
                let src: Value = v
                    .get("source_json")
                    .and_then(|x| x.as_str())
                    .and_then(|x| serde_json::from_str(x).ok())
                    .unwrap_or(json!({}));
                let loc_kind = src.get("locator").and_then(|l| l.get("kind")).and_then(|x| x.as_str()).unwrap_or("");
                if prod == "lens" && loc_kind == "region" && !att_path.is_empty() {
                    // Align with real auto-notes@4e3d47e nested receipt contract
                    json!({"ok": true, "note": {"note_id": 99, "id": 99, "revision": 1}, "replayed": false})
                } else {
                    json!({"ok": false, "err_code": "invalid_request", "err_detail": "expected lens region + attachment"})
                }
            } else {
                json!({"ok": false, "err_code": "not_found"})
            };
            let s_body = resp_json.to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s_body}",
                s_body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[test]
fn plan044_hybrid_vector_memory_cross_lingual_and_privacy() {
    let mut idx = PageMemoryIndex::new_in_memory();

    // Privacy guards MUST exclude InPrivate & sensitive URLs.
    assert_eq!(
        idx.index_typed_document(
            "https://bank.example/login",
            "Bank Login",
            "web",
            "password vault secret",
            false,
            MemorySourceKind::Page
        )
        .unwrap(),
        None
    );
    assert_eq!(
        idx.index_typed_document(
            "https://docs.example/private",
            "Private Vault",
            "web",
            "credential secret",
            true,
            MemorySourceKind::Clip
        )
        .unwrap(),
        None
    );

    let d_vault = idx
        .index_typed_document(
            "https://docs.example/vault",
            "Zero-Knowledge Credential Vault",
            "autodown",
            "Encrypted storage with PBKDF2 authentication and TOTP codes",
            false,
            MemorySourceKind::Page,
        )
        .unwrap()
        .unwrap();
    let d_split = idx
        .index_typed_document(
            "https://docs.example/split-zh",
            "双栏分屏指南",
            "autodown",
            "使用主栏与副栏并排浏览网页并调节分屏比例",
            false,
            MemorySourceKind::Clip,
        )
        .unwrap()
        .unwrap();
    let _d_garden = idx
        .index_typed_document(
            "https://blog.example/garden",
            "Spring Garden Flowers",
            "web",
            "Tulips, roses, and sunny weather watering schedule",
            false,
            MemorySourceKind::Page,
        )
        .unwrap()
        .unwrap();
    let d_vault_note = idx
        .index_typed_document(
            "https://notes.example/totp-tip",
            "安全认证与动态码笔记",
            "autolens",
            "配置保险库自动锁定与 TOTP 动态码提示",
            false,
            MemorySourceKind::LensRegion,
        )
        .unwrap()
        .unwrap();

    // Cross-lingual ZH -> EN via Hybrid RRF.
    let zh_to_en = idx.search_hybrid("密码安全", None, 3, false, HybridSearchMode::Hybrid);
    assert!(!zh_to_en.is_empty());
    assert!(
        zh_to_en[0].doc_id == d_vault || zh_to_en[0].doc_id == d_vault_note,
        "unexpected top hit: {:?}",
        zh_to_en[0]
    );

    // Cross-lingual EN -> ZH via VectorOnly.
    let en_to_zh = idx.search_hybrid("split pane", None, 3, false, HybridSearchMode::VectorOnly);
    assert_eq!(en_to_zh[0].doc_id, d_split);

    // Morphological n-gram similarity.
    let morph = idx.search_hybrid("authenticating", None, 3, false, HybridSearchMode::Hybrid);
    assert!(morph.iter().any(|h| h.doc_id == d_vault));

    // Bm25Only works as lexical baseline.
    let bm25 = idx.search_hybrid("Tulips watering", None, 3, false, HybridSearchMode::Bm25Only);
    assert_eq!(bm25[0].url, "https://blog.example/garden");

    // Related docs links English vault doc <-> Chinese Lens note!
    let related = idx.find_related(d_vault, 3);
    assert!(!related.is_empty());
    assert_eq!(related[0].doc_id, d_vault_note);
}

#[test]
fn plan044_autolens_capture_notes_sync_and_46_mcp_tools() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mock_url = spawn_mock_lens_notes_server();

    let md = "# AutoScape Architecture\n\nSee [Notes Spec](https://example.com/spec).\n\n```rust\nfn main() {}\n```\n\nHybrid BM25 vector retrieval.";
    let ctx_snap = extract_lens_context("https://example.com/arch", "Arch", md);
    assert_eq!(ctx_snap.headings, vec![(1, "AutoScape Architecture".into())]);
    assert_eq!(ctx_snap.links, vec![("Notes Spec".into(), "https://example.com/spec".into())]);
    assert_eq!(ctx_snap.code_blocks, vec![("rust".into(), "fn main() {}".into())]);
    assert!(!ctx_snap.keywords.is_empty());
    assert!(!ctx_snap.capabilities.live_ocr);

    let region = LensRegion {
        x: 20.0,
        y: 40.0,
        width: 480.0,
        height: 240.0,
        coord_system: "css_px".into(),
        viewport_width: 1280,
        viewport_height: 800,
        dpr: 1.5,
    };
    let cap = capture_lens_region(cfg.path(), "https://example.com/arch", "Arch", md, region, "Key diagram").unwrap();
    assert!(cap.artifact_path.as_ref().unwrap().exists());
    let (src, att_path, att_name) = build_lens_notes_payload(&cap, "Key diagram").unwrap();
    assert_eq!(src.locator.kind, "region");
    assert_eq!(src.source_hash.len(), 64);
    assert!(!att_path.is_empty() && att_name.ends_with(".svg"));

    // Host + MCP end-to-end.
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    host.set_notes_fp_url(&mock_url);
    let _ = host
        .lens_capture_active_region(LensRegion::default(), "Capture note", Some("lens-cred"))
        .unwrap();
    assert!(host.page_memory().doc_count() >= 1);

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
    assert!(list.len() >= 46, "expected >= 46 MCP tools");

    let ext = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"lens_extract_context","arguments":{}}
        }))
        .unwrap();
    assert_eq!(ext["result"]["structuredContent"]["capabilities"]["live_ocr"], false);

    let lcap = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"lens_capture_region","arguments":{
                "region":{"x":10,"y":10,"width":300,"height":200,"coord_system":"css_px","viewport_width":1280,"viewport_height":800,"dpr":1.0},
                "note":"MCP lens capture",
                "sync_cred":"lens-cred",
                "notes_url": mock_url
            }}
        }))
        .unwrap();
    assert_eq!(lcap["result"]["isError"], false);

    let hsearch = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"memory_hybrid_search","arguments":{"query":"MCP lens","mode":"hybrid"}}
        }))
        .unwrap();
    assert_eq!(hsearch["result"]["isError"], false);
    assert!(!hsearch["result"]["structuredContent"].as_array().unwrap().is_empty());
}
