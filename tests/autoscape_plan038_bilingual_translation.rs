#![cfg(windows)]

use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::bilingual_translate::{
    build_webview_bilingual_clear_script, build_webview_bilingual_inject_script, LangCode,
    OpenAiCompatibleTranslator, TranslationProvider,
};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p038_v03_openai_compatible_translator_loopback_mock() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let body = r#"{"choices":[{"message":{"content":"你好，隐私浏览器"}}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let tr = OpenAiCompatibleTranslator {
        base_url: format!("http://{addr}"),
        api_key: "test-key".into(),
        model: "gpt-mock".into(),
        timeout_ms: 5_000,
    };
    let out = tr
        .translate_batch(&["Hello privacy browser".into()], LangCode::ZhCn)
        .unwrap();
    assert_eq!(out, vec!["你好，隐私浏览器"]);
    handle.join().unwrap();
}

#[test]
fn p038_v04_v05_scripts_selection_memory_shell_and_mcp() {
    let js = build_webview_bilingual_inject_script(&[("Hello \"world\"".into(), "你好".into())]);
    assert!(js.contains("autoscape-bilingual-tr"));
    assert!(js.contains(r#"Hello \"world\""#));
    assert!(build_webview_bilingual_clear_script().contains("remove()"));

    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    let sel = host
        .translate_selection_and_save("Tab hibernation saves memory", true)
        .unwrap();
    assert!(sel.saved_doc_id.is_some());
    assert!(!host.page_memory().search("hibernation", None, 3, false).is_empty());

    let mut shell = AutoShellRuntime::from_host(&host, false).expect("start shell");
    shell
        .dispatch_ui_event(&mut host, false, None, "ToggleBilingualTranslate", &[])
        .unwrap();
    assert!(host.bilingual_active());
    assert!(host.bilingual_status().contains("zh-CN"));

    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let res = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"page_translate_bilingual","arguments":{"markdown":"# Privacy\n\n```js\nlet x = 1;\n```\n","target":"zh-CN"}}
        }))
        .unwrap();
    assert_eq!(res["result"]["isError"], false);
    assert_eq!(res["result"]["structuredContent"]["skipped_code_blocks"], 1);
    assert!(res["result"]["structuredContent"]["markdown"]
        .as_str()
        .unwrap()
        .contains("> [译]"));
}
