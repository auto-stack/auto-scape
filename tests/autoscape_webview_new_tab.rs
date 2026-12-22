
//! PLAN-009 WebView2 新窗口请求（`target="_blank"` / `window.open`）转新页签与scheme隔离测试。

#![cfg(windows)]


mod common;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p009-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

struct LoopbackHttp {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for LoopbackHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn_http() -> LoopbackHttp {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);

    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split(' ').nth(1))
                            .unwrap_or("/");
                        let body = match path {
                            "/home" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Video Index</title></head>
<body>
  <a id="blank-link" href="/video1" target="_blank">Open Video 1</a>
  <button id="open-btn" onclick="window.open('/video2', '_blank')">Open Video 2</button>
</body></html>"#,
                            "/video1" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Video 1</title></head><body><h1>Video 1</h1></body></html>"#,
                            "/video2" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Video 2</title></head><body><h1>Video 2</h1></body></html>"#,
                            _ => "<!doctype html><html><head><title>404</title></head><body>404</body></html>",
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    LoopbackHttp { port, stop }
}

fn run_script(tag: &str, script: &str, hold_ms: u64, min_frames: usize) -> serde_json::Value {
    let _win_guard = common::real_window_lock();
    let tmp = scratch(tag);
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let status = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(tmp.path().join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg(hold_ms.to_string())
        .arg("--min-frames")
        .arg(min_frames.to_string())
        .arg("--exit-on-script")
        .current_dir(tmp.path())
        .status()
        .expect("run auto-scape");
    assert!(status.success(), "{tag}: exit {status}");
    let raw = std::fs::read_to_string(&ev_path).unwrap();
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn p009_v01_target_blank_and_window_open_open_new_tab() {
    let t0 = Instant::now();
    let http = spawn_http();
    let home = format!("http://127.0.0.1:{}/home", http.port);
    let script = format!(
        "1:open:{home},3:wvwait:Video Index,\
         5:wveval:blank:click_blank_link,6:wvwait:Video 1,\
         8:selecttab:0,10:wveval:winopen:click_window_open,11:wvwait:Video 2"
    );
    let ev = run_script("v01", &script, 8500, 20);
    let before = &ev["before_window_close"];
    let tabs = before["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 3, "expected 3 tabs: {tabs:?}");
    assert_eq!(tabs[0]["title"], "Video Index");
    assert_eq!(tabs[1]["title"], "Video 1");
    assert_eq!(
        tabs[1]["committed_address"],
        format!("http://127.0.0.1:{}/video1", http.port)
    );
    assert_eq!(tabs[2]["title"], "Video 2");
    assert_eq!(
        tabs[2]["committed_address"],
        format!("http://127.0.0.1:{}/video2", http.port)
    );
    let cbs = before["webview_probe"]["callbacks"].as_array().unwrap();
    let nw_count = cbs
        .iter()
        .filter(|c| c["event"] == "NewWindowRequested" && c["handled_as"] == "new_tab")
        .count();
    assert_eq!(nw_count, 2, "expected 2 NewWindowRequested callbacks: {cbs:?}");
    eprintln!("p009_v01 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p009_v02_new_window_blocks_non_http_schemes() {
    let t0 = Instant::now();
    let http = spawn_http();
    let home = format!("http://127.0.0.1:{}/home", http.port);
    let script = format!(
        "1:open:{home},3:wvwait:Video Index,\
         5:wveval:bad:trigger_new_window_app_scheme,6:wvwaiteval:bad"
    );
    let ev = run_script("v02", &script, 6500, 14);
    let before = &ev["before_window_close"];
    let tabs = before["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 1, "app:// new window must not open a tab: {tabs:?}");
    let blocked = before["webview_probe"]["blocked_schemes"]
        .as_array()
        .unwrap();
    assert!(
        blocked
            .iter()
            .any(|b| b["scheme"] == "app" && b["cancelled_in"] == "NewWindowRequested"),
        "expected NewWindowRequested scheme block: {blocked:?}"
    );
    assert_eq!(before["session_host"]["metrics"]["loads"], 0);
    eprintln!("p009_v02 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}
