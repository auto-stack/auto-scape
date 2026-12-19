#![cfg(windows)]

use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::page_capture::{
    build_cdp_full_page_screenshot_params, encode_base64, render_png_with_annotations_svg,
    save_cdp_png_base64, CaptureAnnotation, CaptureMode,
};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p040_v01_v02_v03_cdp_params_png_validation_and_embedded_svg() {
    let reg = build_cdp_full_page_screenshot_params(
        None,
        &CaptureMode::Region {
            x: 10.0,
            y: 20.0,
            width: 300.0,
            height: 200.0,
        },
    );
    assert_eq!(reg["clip"]["width"], 300.0);

    let dir = TempDir::new().unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(b"dummy-png-body");
    let b64 = encode_base64(&png);
    let out = dir.path().join("shot.png");
    let written = save_cdp_png_base64(&b64, &out).unwrap();
    assert_eq!(written, png.len());
    assert!(save_cdp_png_base64(&encode_base64(b"BAD"), &out).is_err());

    let svg = render_png_with_annotations_svg(
        &png,
        800,
        600,
        &[
            CaptureAnnotation::Rect {
                x: 5.0,
                y: 5.0,
                width: 100.0,
                height: 40.0,
                color: "#ef4444".into(),
            },
            CaptureAnnotation::Highlight {
                x: 10.0,
                y: 60.0,
                width: 200.0,
                height: 20.0,
                color: "#facc15".into(),
            },
            CaptureAnnotation::Arrow {
                x1: 10.0,
                y1: 10.0,
                x2: 50.0,
                y2: 50.0,
                color: "#ef4444".into(),
            },
        ],
    )
    .unwrap();
    assert!(svg.contains("data:image/png;base64,"));
    assert!(svg.contains("<rect"));
    assert!(svg.contains("<line"));
}

#[test]
fn p040_v04_v05_host_capture_and_mcp_37_tools() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.navigate("app://auto.demo.counter/").unwrap();
    let _ = host.step();
    let out = cfg.path().join("counter.svg");
    let rec = host
        .capture_full_page_to_path(
            &out,
            &[CaptureAnnotation::TextNote {
                x: 24.0,
                y: 80.0,
                text: "Counter capture".into(),
                color: "#2563eb".into(),
            }],
        )
        .unwrap();
    assert_eq!(rec.annotation_count, 1);
    assert!(rec.bytes > 0);
    let content = fs::read_to_string(&out).unwrap();
    assert!(content.contains("Counter capture"));

    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 37);

    let mcp_out = cfg.path().join("mcp-cap.svg");
    let res = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"page_capture_full","arguments":{"path": mcp_out.to_str().unwrap()}}
        }))
        .unwrap();
    assert_eq!(res["result"]["isError"], false);
    assert!(mcp_out.exists());
}
