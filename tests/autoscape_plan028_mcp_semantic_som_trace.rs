#![cfg(windows)]

use auto_scape::ai_snapshot::{check_actionability, parse_cdp_ax_tree_to_snapshot};
use auto_scape::browser_shell::resolve_fixture_root;
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::{McpHttpServer, McpSession};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

fn auto_scape_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"))
}

fn http_req(addr: std::net::SocketAddr, method: &str, path: &str, body: Option<&str>) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    let payload = body.unwrap_or("");
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
    s.flush().unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (_, b) = out.split_once("\r\n\r\n").unwrap_or(("", &out));
    b.to_string()
}

#[test]
fn p028_v01_mcp_stdio_full_counter_flow() {
    let cfg = TempDir::new().unwrap();
    let mut child = Command::new(auto_scape_exe())
        .args([
            "--mcp-stdio",
            "--config-home",
            cfg.path().to_str().unwrap(),
            "--fixture-root",
            fixture_root().to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn --mcp-stdio");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let mut call = |msg: Value| -> Value {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(line.trim()).unwrap()
    };

    let init = call(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(init["result"]["serverInfo"]["name"], "autoscape");

    // Notification emits no reply.
    drop(call);
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();

    let mut call = |msg: Value| -> Value {
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(line.trim()).unwrap()
    };

    let tools = call(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    assert!(tools["result"]["tools"].as_array().unwrap().len() >= 16);

    let opened = call(json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"tab_open","arguments":{"url":"app://auto.demo.counter/"}}
    }));
    assert_eq!(opened["result"]["isError"], false);

    let snap1 = call(json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"snapshot","arguments":{}}
    }));
    let nodes = snap1["result"]["structuredContent"]["snapshot"]["nodes"]
        .as_array()
        .unwrap();
    let plus_ref = nodes
        .iter()
        .find(|n| n["role"] == "button" && n["name"] == "+")
        .expect("+ button ref")["ref_id"]
        .as_str()
        .unwrap()
        .to_string();

    let clicked = call(json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"click","arguments":{"ref_id":plus_ref}}
    }));
    assert_eq!(clicked["result"]["isError"], false);

    let snap2 = call(json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"snapshot","arguments":{"diff":true}}
    }));
    assert_eq!(snap2["result"]["isError"], false);
    assert!(snap2["result"]["structuredContent"]["snapshot"]["compact_text"]
        .as_str()
        .unwrap()
        .contains("1"));

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn p028_v02_http_sse_v04_autodown_som_v05_wait_dialog_trace() {
    let root = TempDir::new().unwrap();
    let trace_path = root.path().join("trace.json");
    let pool = HeadlessContextPool::new(
        fixture_root(),
        root.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let session = Arc::new(Mutex::new(McpSession::new(pool)));
    let mut srv = McpHttpServer::start(0, Arc::clone(&session)).unwrap();
    let addr = srv.addr();

    let health: Value = serde_json::from_str(&http_req(addr, "GET", "/health", None)).unwrap();
    assert_eq!(health["ok"], true);
    let sse = http_req(addr, "GET", "/sse", None);
    assert!(sse.contains("event: endpoint"));
    assert!(sse.contains("data: /mcp"));

    let nav_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"navigate","arguments":{"url":"app://auto.demo.counter/"}}
        }).to_string()),
    ))
    .unwrap();
    assert_eq!(nav_resp["result"]["isError"], false);

    let wait_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"wait_for","arguments":{"text":"Counter","timeout_ms":1000}}
        }).to_string()),
    ))
    .unwrap();
    assert_eq!(wait_resp["result"]["structuredContent"]["matched"], true);

    let som_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"screenshot_som","arguments":{"overlay":true}}
        }).to_string()),
    ))
    .unwrap();
    assert!(!som_resp["result"]["structuredContent"]["marks"]
        .as_array()
        .unwrap()
        .is_empty());

    let extract_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"extract_autodown","arguments":{
                "url":"https://example.org/post",
                "html":"<nav>Noise</nav><article><h1>Title 中文</h1><script>x()</script><p>Body</p></article>"
            }}
        }).to_string()),
    ))
    .unwrap();
    let ad = extract_resp["result"]["structuredContent"]["autodown"]
        .as_str()
        .unwrap();
    assert!(ad.contains("# Title 中文"));
    assert!(!ad.contains("Noise"));
    assert!(!ad.contains("x()"));

    let dlg_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"set_dialog_policy","arguments":{"mode":"auto_accept"}}
        }).to_string()),
    ))
    .unwrap();
    assert_eq!(dlg_resp["result"]["isError"], false);

    let trace_resp: Value = serde_json::from_str(&http_req(
        addr,
        "POST",
        "/mcp",
        Some(&json!({
            "jsonrpc":"2.0","id":6,"method":"tools/call",
            "params":{"name":"trace_export","arguments":{"path":trace_path.to_str().unwrap()}}
        }).to_string()),
    ))
    .unwrap();
    assert!(trace_resp["result"]["structuredContent"]["steps_count"]
        .as_u64()
        .unwrap()
        >= 5);
    assert!(trace_path.exists());

    srv.shutdown();
    session.lock().unwrap().pool.shutdown_all();
}

#[test]
fn p028_v03_cdp_ax_tree_and_actionability_rules() {
    let ax = json!({
        "nodes": [
            {"ignored": true, "role": {"value": "link"}, "name": {"value": "Hidden Link"}},
            {"role": {"value": "button"}, "name": {"value": "Save"}, "backendDOMNodeId": 7},
            {"role": {"value": "button"}, "name": {"value": "Locked"}, "backendDOMNodeId": 8, "properties": [{"name":"disabled","value":{"value":true}}]},
            {"role": {"value": "button"}, "name": {"value": "Invisible"}, "backendDOMNodeId": 9, "properties": [{"name":"hidden","value":{"value":true}}]}
        ]
    });
    let snap = parse_cdp_ax_tree_to_snapshot(1, 1, "https://example.org", "Demo", &ax);
    assert_eq!(snap.nodes.len(), 3);
    assert!(check_actionability(&snap.nodes[0]).actionable);
    assert!(!check_actionability(&snap.nodes[1]).actionable);
    assert!(!check_actionability(&snap.nodes[2]).actionable);
}
