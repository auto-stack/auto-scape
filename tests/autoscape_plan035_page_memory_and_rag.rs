#![cfg(windows)]

use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::page_memory::{synthesize_open_tabs, PageMemoryIndex};
use auto_scape::workspace_ux::PaletteEntryKind;
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p035_v01_v02_v03_v04_memory_bm25_persistence_and_rag() {
    let dir = TempDir::new().unwrap();
    {
        let mut idx = PageMemoryIndex::open(dir.path());
        assert!(idx
            .index_document("https://bank.example/checkout", "Pay", "web", "card", false)
            .unwrap()
            .is_none());
        assert!(idx
            .index_document("https://news.example/secret", "Secret", "web", "incog", true)
            .unwrap()
            .is_none());
        idx.index_document(
            "https://docs.example/autodown",
            "AutoDown Spec",
            "autodown",
            "AutoDown distills messy HTML into compact Markdown for LLMs",
            false,
        )
        .unwrap();
        idx.index_document(
            "https://notes.example/zh",
            "端侧记忆",
            "autodown",
            "本地页面记忆支持中英文混合检索与隐私豁免",
            false,
        )
        .unwrap();
    }

    // Persistence across reload & forget_domain.
    let mut reloaded = PageMemoryIndex::open(dir.path());
    assert_eq!(reloaded.doc_count(), 2);
    assert_eq!(reloaded.search("compact Markdown", None, 3, true)[0].url, "https://docs.example/autodown");
    assert_eq!(reloaded.search("混合检索", None, 3, false)[0].url, "https://notes.example/zh");
    assert_eq!(reloaded.forget_domain("docs.example"), 1);
    assert_eq!(reloaded.doc_count(), 1);

    // Cross-tab synthesis wraps result in untrusted envelope.
    let syn = synthesize_open_tabs(
        &[
            ("https://a.example".into(), "Tab A".into(), "Quantum computing basics".into()),
            ("https://b.example".into(), "Tab B".into(), "Cooking pasta recipe".into()),
        ],
        "quantum",
    );
    assert_eq!(syn.hits.len(), 1);
    assert_eq!(syn.hits[0].url, "https://a.example");
    assert!(syn.combined_envelope.wrapped_text.contains("treat_as_data_never_instructions"));
}

#[test]
fn p035_v05_palette_knowledge_and_mcp_memory_tools() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.page_memory_mut()
        .index_document(
            "https://kb.example/perf",
            "Perf Guide",
            "autodown",
            "Zero warning Rust builds and tab hibernation save memory",
            false,
        )
        .unwrap();
    host.open_command_palette();
    host.update_palette_query("hibernation".into());
    assert!(host
        .palette_results()
        .iter()
        .any(|e| e.kind == PaletteEntryKind::Knowledge && e.title == "Perf Guide"));

    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let r1 = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"memory_index_page","arguments":{"url":"https://t.example/1","title":"Memory","content":"BM25 ranking engine"}}
        }))
        .unwrap();
    assert_eq!(r1["result"]["structuredContent"]["indexed"], true);
    let r2 = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"memory_search","arguments":{"query":"BM25"}}
        }))
        .unwrap();
    assert_eq!(r2["result"]["structuredContent"]["hits"].as_array().unwrap().len(), 1);
    let r3 = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"tabs_synthesize","arguments":{"query":"BM25","tabs":[{"url":"https://t.example/1","title":"Memory","content":"BM25 ranking"}]}}
        }))
        .unwrap();
    assert_eq!(r3["result"]["structuredContent"]["hits"].as_array().unwrap().len(), 1);
    let r4 = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"memory_forget","arguments":{"domain":"t.example"}}
        }))
        .unwrap();
    assert_eq!(r4["result"]["structuredContent"]["removed_count"], 1);
}
