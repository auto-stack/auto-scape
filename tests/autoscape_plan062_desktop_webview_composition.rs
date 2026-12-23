//! PLAN-062: End-to-end AutoOS virtual desktop offscreen WebView2 composition test.
//!
//! Verifies:
//! 1. `AUTO_OS_RQ_ENDPOINT` + `AUTO_OS_RQ_ROUTE` + `AUTO_OS_RQ_APP` env adoption.
//! 2. Zero visible top-level HWNDs for the `auto-scape` child PID.
//! 3. Real offscreen WebView2 creation and `DisplayOp::Image("bitmap://...-live-...")`
//!    streaming over the RQ broker pipe (`bm_shm`).
//! 4. Real `InputMsg::PointerMoved` / `PointerPressed` / `PointerReleased` forwarded
//!    via CDP `Input.dispatchMouseEvent` clicking an HTML `<button>` (verifying `/clicked`).
//! 5. `ControlMsg::ScaleChanged`, `ControlMsg::Visibility`, and `ControlMsg::Close`
//!    clean exit with zero leaked sessions.

#![cfg(windows)]

mod common;

use auto_ui_runtime::ui::desktop_protocol::message::{
    ControlMsg, DisplayOp, InputMsg, MouseButton, ProtocolMsg,
};
use auto_ui_runtime::ui::desktop_protocol::rqhost::{
    adopt_one, composed_v2, pump_client, RqEvent, RqIds, RqServe,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};

static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_pipe(tag: &str) -> String {
    let seq = PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        r"\\.\pipe\autoscape-p062-{tag}-{}-{seq}",
        std::process::id()
    )
}

fn spawn_loopback_click_server(stop: Arc<AtomicBool>, clicked: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /clicked") {
                        clicked.store(true, Ordering::SeqCst);
                        let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                        let _ = stream.write_all(resp.as_bytes());
                    } else {
                        let body = r#"<!doctype html><html><head><title>PLAN062_INIT</title></head><body style="margin:0;background:#1e3a8a"><button id="btn" style="position:fixed;inset:0;width:100vw;height:100vh;background:#2255cc;color:#fff;font-size:32px;border:0" onclick="document.title='CLICKED_OK';this.style.background='#22aa44';fetch('/clicked')">Click Me</button></body></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    port
}

fn count_visible_top_level_windows(pid: u32) -> usize {
    struct Ctx {
        pid: u32,
        count: usize,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid == ctx.pid && IsWindowVisible(hwnd).as_bool() {
            ctx.count += 1;
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pid, count: 0 };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.count
}

#[test]
fn p062_desktop_offscreen_webview_live_composition_and_input() {
    let _win_guard = common::real_window_lock();
    let tmp = tempfile::Builder::new()
        .prefix("p062-wv-")
        .tempdir()
        .expect("tempdir");
    let stop = Arc::new(AtomicBool::new(false));
    let clicked = Arc::new(AtomicBool::new(false));
    let port = spawn_loopback_click_server(Arc::clone(&stop), Arc::clone(&clicked));

    let pipe = unique_pipe("live");
    let (serve, _claim) = RqServe::start(&pipe).expect("RqServe::start");
    let ev_path = tmp.path().join("evidence.json");
    let profile_dir = tmp.path().join("wv-profile");
    let url = format!("http://127.0.0.1:{port}/page");
    let script = format!("2:open:{url}");

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let mut child = Command::new(&exe)
        .arg("--config-home")
        .arg(tmp.path().join("config"))
        .arg("--webview-probe")
        .arg("--webview-profile")
        .arg(&profile_dir)
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .env("AUTO_OS_RQ_ENDPOINT", &pipe)
        .env("AUTO_OS_RQ_ROUTE", "7")
        .env("AUTO_OS_RQ_APP", "auto-scape")
        .current_dir(tmp.path())
        .spawn()
        .expect("spawn desktop auto-scape via env");
    let child_pid = child.id();

    let mut ids = RqIds::default();
    let adopt_deadline = Instant::now() + Duration::from_secs(8);
    let (route_name, end) = loop {
        if let Some(entry) = serve.pending.lock().unwrap().pop() {
            break entry;
        }
        assert!(Instant::now() < adopt_deadline, "RQ adopt timeout");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(route_name, "7", "AUTO_OS_RQ_ROUTE must be sent as adopt name");

    let (mut client, events) = adopt_one("auto-scape".to_string(), end, &mut ids, 5000).unwrap();
    assert_eq!(client.app_name, "auto-scape", "AUTO_OS_RQ_APP Hello identity");
    assert!(events
        .iter()
        .any(|e| matches!(e, RqEvent::Adopted { title, .. } if title == "AutoScape")));
    let wid = client.inner.wid.unwrap().0;

    // Wait for real live-surface bitmap image op in DisplayList v2.
    let frame_deadline = Instant::now() + Duration::from_secs(18);
    let mut saw_live_bitmap = None::<String>;
    while Instant::now() < frame_deadline {
        let (_, alive) = pump_client(&mut client, &mut ids);
        assert!(alive, "client exited before live WebView frame arrived");
        if let Some(list) = composed_v2(&client) {
            for op in &list.ops {
                if let DisplayOp::Image { src, .. } = op {
                    if src.starts_with("bitmap://") && src.contains("live-live_autoscape-wv-") {
                        saw_live_bitmap = Some(src.clone());
                        break;
                    }
                }
            }
        }
        if saw_live_bitmap.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let live_src = saw_live_bitmap.expect("expected live-surface bitmap op in DisplayList v2");
    eprintln!("PLAN-062 live bitmap src={live_src}");

    // Zero visible top-level HWNDs for child PID (PLAN-075 contract).
    assert_eq!(
        count_visible_top_level_windows(child_pid),
        0,
        "desktop offscreen WebView2 must not open any visible top-level HWND"
    );

    // Inject pointer move/down/up over the broker pipe into the full-viewport HTML button.
    for msg in [
        InputMsg::PointerMoved {
            wid,
            x: 320.0,
            y: 280.0,
        },
        InputMsg::PointerPressed {
            wid,
            button: MouseButton::Left,
            x: 320.0,
            y: 280.0,
            modifiers: 0,
        },
        InputMsg::PointerReleased {
            wid,
            button: MouseButton::Left,
            x: 320.0,
            y: 280.0,
            modifiers: 0,
        },
    ] {
        let _ = client.inner.end.send(&ProtocolMsg::Input(msg));
    }

    let click_deadline = Instant::now() + Duration::from_secs(6);
    while !clicked.load(Ordering::SeqCst) && Instant::now() < click_deadline {
        let (_, alive) = pump_client(&mut client, &mut ids);
        assert!(alive, "client exited before click completed");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        clicked.load(Ordering::SeqCst),
        "broker pointer click must reach offscreen WebView2 button and trigger /clicked"
    );

    // Verify ScaleChanged + Visibility + Close lifecycle cleanly shuts down.
    let _ = client
        .inner
        .end
        .send(&ProtocolMsg::Control(ControlMsg::ScaleChanged {
            wid,
            scale: 2.0,
        }));
    let _ = client
        .inner
        .end
        .send(&ProtocolMsg::Control(ControlMsg::Visibility {
            wid,
            visible: false,
        }));
    let pump_until = Instant::now() + Duration::from_millis(250);
    while Instant::now() < pump_until {
        let (_, alive) = pump_client(&mut client, &mut ids);
        assert!(alive);
        std::thread::sleep(Duration::from_millis(15));
    }
    let _ = client
        .inner
        .end
        .send(&ProtocolMsg::Control(ControlMsg::Close { wid }));

    let exit_deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        let _ = pump_client(&mut client, &mut ids);
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < exit_deadline, "child did not exit on Close");
        std::thread::sleep(Duration::from_millis(20));
    };
    stop.store(true, Ordering::Relaxed);
    assert!(status.success(), "unexpected exit status: {status}");

    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    let wv = &report["before_window_close"]["webview_probe"];
    assert_eq!(wv["webview_created"], true);
    assert_eq!(wv["composition_gap"]["mode"], "desktop-offscreen-bm-shm");
    assert_eq!(wv["composition_gap"]["visible_top_level_hwnd"], false);
    assert!(report["cleanup_error"].is_null());
    assert!(report["session_host"]["live"]
        .as_array()
        .unwrap()
        .is_empty());
}
