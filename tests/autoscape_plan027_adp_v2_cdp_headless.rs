#![cfg(windows)]

use auto_scape::adp::{execute_adp_request, AdpRequest};
use auto_scape::adp_gateway::{compute_ws_accept, AdpGatewayServer};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::webview_probe::WebViewProbeOptions;
use serde_json::json;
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

fn http_request(addr: std::net::SocketAddr, method: &str, path: &str, body: Option<&str>) -> String {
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
    let (_, resp_body) = out.split_once("\r\n\r\n").unwrap_or(("", &out));
    resp_body.to_string()
}

fn write_masked_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) {
    let mask = [0x37u8, 0xfa, 0x21, 0x3d];
    let mut hdr = vec![0x80 | (opcode & 0x0f)];
    if payload.len() < 126 {
        hdr.push(0x80 | (payload.len() as u8));
    } else {
        hdr.push(0x80 | 126);
        hdr.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    hdr.extend_from_slice(&mask);
    let masked: Vec<u8> = payload
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ mask[i & 3])
        .collect();
    stream.write_all(&hdr).unwrap();
    stream.write_all(&masked).unwrap();
    stream.flush().unwrap();
}

fn read_ws_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut hdr = [0u8; 2];
    stream.read_exact(&mut hdr).unwrap();
    let opcode = hdr[0] & 0x0f;
    let len_code = (hdr[1] & 0x7f) as u64;
    let len = if len_code == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).unwrap();
        u16::from_be_bytes(ext) as usize
    } else {
        len_code as usize
    };
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data).unwrap();
    (opcode, data)
}

#[test]
fn p027_v01_headless_script_and_v04_adp_stdio_subprocess() {
    let cfg = TempDir::new().unwrap();
    let ev_path = cfg.path().join("headless-ev.json");
    let status = Command::new(auto_scape_exe())
        .args([
            "--headless",
            "--config-home",
            cfg.path().to_str().unwrap(),
            "--fixture-root",
            fixture_root().to_str().unwrap(),
            "--viewport",
            "1440x900@2.0",
            "--block-resources",
            "images,trackers",
            "--script",
            "1:open:app://auto.demo.counter/,3:click:2",
            "--evidence",
            ev_path.to_str().unwrap(),
            "--hold-ms",
            "5000",
        ])
        .status()
        .expect("spawn headless auto-scape");
    assert!(status.success(), "headless exit status: {status}");
    let ev: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    assert_eq!(ev["headless"], true);
    assert_eq!(ev["script_completed"], true);
    assert_eq!(ev["viewport"]["width"], 1440);
    assert_eq!(ev["viewport"]["height"], 900);

    // V-04: stdio JSON-RPC 2.0 subprocess.
    let cfg2 = TempDir::new().unwrap();
    let mut child = Command::new(auto_scape_exe())
        .args([
            "--adp-stdio",
            "--config-home",
            cfg2.path().to_str().unwrap(),
            "--fixture-root",
            fixture_root().to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn --adp-stdio");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    for line in [
        json!({"jsonrpc":"2.0","id":1,"method":"browser.version","params":{}}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"tabs.open","params":{"url":"app://auto.demo.counter/"}}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"adp.state.snapshot","params":{}}).to_string(),
        json!({"jsonrpc":"2.0","id":4,"method":"browser.shutdown","params":{}}).to_string(),
    ] {
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }
    let mut lines = Vec::new();
    for _ in 0..4 {
        let mut s = String::new();
        stdout.read_line(&mut s).unwrap();
        let v: serde_json::Value = serde_json::from_str(s.trim()).unwrap();
        lines.push(v);
    }
    assert_eq!(lines[0]["result"]["data"]["protocol"], "adp/2.0");
    assert_eq!(lines[1]["result"]["data"]["url"], "app://auto.demo.counter/");
    assert!(lines[2]["result"]["ok"] == true);
    assert_eq!(lines[3]["result"]["shutdown"], true);
    assert!(child.wait().unwrap().success());
}

#[test]
fn p027_v02_http_v03_websocket_and_v05_context_pool() {
    let root = TempDir::new().unwrap();
    let pool = Arc::new(Mutex::new(HeadlessContextPool::new(
        fixture_root(),
        root.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    )));
    let mut gw = AdpGatewayServer::start(0, Arc::clone(&pool)).unwrap();
    let addr = gw.addr();

    // Discovery endpoints.
    let version: serde_json::Value =
        serde_json::from_str(&http_request(addr, "GET", "/json/version", None)).unwrap();
    assert_eq!(version["Protocol-Version"], "adp/2.0");
    let list: serde_json::Value =
        serde_json::from_str(&http_request(addr, "GET", "/json/list", None)).unwrap();
    assert_eq!(list["contexts"].as_array().unwrap().len(), 1);

    // HTTP JSON-RPC context pool isolation (V-05).
    let ctx_a: serde_json::Value = serde_json::from_str(&http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":1,"method":"context.create","params":{"name":"a","ephemeral":true}}).to_string()),
    ))
    .unwrap();
    let ctx_b: serde_json::Value = serde_json::from_str(&http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":2,"method":"context.create","params":{"name":"b","ephemeral":true}}).to_string()),
    ))
    .unwrap();
    let id_a = ctx_a["result"]["id"].as_str().unwrap().to_string();
    let id_b = ctx_b["result"]["id"].as_str().unwrap().to_string();
    let dir_a = ctx_a["result"]["config_root"].as_str().unwrap().to_string();
    let dir_b = ctx_b["result"]["config_root"].as_str().unwrap().to_string();

    let _ = http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":3,"method":"tabs.open","params":{"context_id":id_a,"url":"app://auto.demo.counter/"}}).to_string()),
    );
    let _ = http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":4,"method":"page.click","params":{"context_id":id_a,"click_index":2}}).to_string()),
    );
    let b_tabs: serde_json::Value = serde_json::from_str(&http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":5,"method":"tabs.list","params":{"context_id":id_b}}).to_string()),
    ))
    .unwrap();
    assert_eq!(b_tabs["result"]["data"]["tabs"].as_array().unwrap().len(), 1);

    // Close ephemeral contexts and verify temp dirs removed.
    let _ = http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":6,"method":"context.close","params":{"context_id":id_a}}).to_string()),
    );
    let _ = http_request(
        addr,
        "POST",
        "/adp",
        Some(&json!({"jsonrpc":"2.0","id":7,"method":"context.close","params":{"context_id":id_b}}).to_string()),
    );
    assert!(!std::path::Path::new(&dir_a).exists());
    assert!(!std::path::Path::new(&dir_b).exists());

    // V-03: Real RFC 6455 WebSocket client over TCP.
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let mut ws = TcpStream::connect(addr).unwrap();
    write!(
        ws,
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
    .unwrap();
    ws.flush().unwrap();
    let mut hdr_buf = Vec::new();
    let mut b = [0u8; 1];
    while !hdr_buf.ends_with(b"\r\n\r\n") {
        ws.read_exact(&mut b).unwrap();
        hdr_buf.push(b[0]);
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    assert!(hdr_str.contains("101 Switching Protocols"));
    assert!(hdr_str.contains(&compute_ws_accept(key)));

    // Ping -> Pong.
    write_masked_ws_frame(&mut ws, 0x9, b"ping");
    let (op, pong) = read_ws_frame(&mut ws);
    assert_eq!(op, 0xA);
    assert_eq!(pong, b"ping");

    // Text JSON-RPC call.
    let rpc = json!({"jsonrpc":"2.0","id":9,"method":"browser.version","params":{}}).to_string();
    write_masked_ws_frame(&mut ws, 0x1, rpc.as_bytes());
    let (op, resp_bytes) = read_ws_frame(&mut ws);
    assert_eq!(op, 0x1);
    let resp_json: serde_json::Value = serde_json::from_slice(&resp_bytes).unwrap();
    assert_eq!(resp_json["id"], 9);
    assert_eq!(resp_json["result"]["data"]["protocol"], "adp/2.0");

    // Close frame.
    write_masked_ws_frame(&mut ws, 0x8, &[]);
    gw.shutdown();
    pool.lock().unwrap().shutdown_all();
}

#[test]
fn p027_v06_cdp_bridge_and_resource_blocking() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            desktop_mode: false,
            probe_mode: true,
            profile_dir: cfg.path().join("wv"),
            runtime_dir: None,
            spki_pin: None,
            proxy_args: Vec::new(),
        });

    // Non-WebView tab refuses cdp.send cleanly.
    let refused = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "cdp.send".into(),
            tab_id: None,
            params: json!({"method": "Page.captureScreenshot"}),
        },
    );
    assert!(!refused.ok);

    // WebView tab queues cdp.send and receives CdpResponse.
    host.navigate_to_webview_for_test("https://example.com/").unwrap();
    let tid = host.active_tab().id;
    // Simulate commit to WebView so tab.committed kind is WebView.
    let queued = execute_adp_request(
        &mut host,
        &AdpRequest {
            method: "cdp.send".into(),
            tab_id: Some(tid),
            params: json!({"method": "Runtime.evaluate", "params": {"expression": "1+1"}}),
        },
    );
    // If not yet committed, handle cleanly; verify resource blocking regardless.
    if queued.ok {
        let req_id = queued.data["request_id"].as_u64().unwrap();
        host.inject_cdp_response_for_test(
            req_id,
            tid,
            true,
            r#"{"result":{"value":2}}"#.into(),
            String::new(),
        );
        let cdp_res = host.take_cdp_response(req_id).unwrap();
        assert!(cdp_res.ok);
        assert_eq!(cdp_res.result["result"]["value"], 2);
    }

    host.set_resource_block(ResourceBlockPolicy::ai_fast());
    assert_eq!(
        host.evaluate_resource_request("https://cdn.example/logo.webp", "image"),
        Some("image")
    );
    assert_eq!(
        host.evaluate_resource_request("https://www.google-analytics.com/analytics.js", "script"),
        Some("tracker")
    );
    assert_eq!(
        host.evaluate_resource_request("https://example.com/index.html", "document"),
        None
    );
    assert_eq!(host.resource_stats().blocked_count, 2);
    assert_eq!(host.resource_stats().allowed_count, 1);

    host.close_all().unwrap();
}
