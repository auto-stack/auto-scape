#[cfg(windows)]
mod common;

#[cfg(windows)]
use auto_scape::webview_probe::{classify_new_window_request, NewWindowDisposition};

#[cfg(windows)]
#[test]
fn plan065_classify_new_window_request_dispositions() {
    assert_eq!(
        classify_new_window_request("https://example.com/v1", false, false),
        NewWindowDisposition::NewTab
    );
    assert_eq!(
        classify_new_window_request("https://example.com/oauth", true, false),
        NewWindowDisposition::PopupWindow
    );
    assert_eq!(
        classify_new_window_request("https://accounts.google.com/gsi/select?client_id=1", false, false),
        NewWindowDisposition::PopupWindow
    );
    assert_eq!(
        classify_new_window_request("about:blank", false, false),
        NewWindowDisposition::PopupWindow
    );
    assert_eq!(
        classify_new_window_request("", false, false),
        NewWindowDisposition::PopupWindow
    );
    assert_eq!(
        classify_new_window_request("app://auto.demo.counter/", true, true),
        NewWindowDisposition::BlockScheme
    );
    assert_eq!(
        classify_new_window_request("javascript:alert(1)", true, true),
        NewWindowDisposition::BlockScheme
    );
}

#[cfg(windows)]
#[test]
fn plan065_e2e_oauth_popup_preserves_window_opener_and_auto_closes() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();

    let server_thread = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split(' ').nth(1))
                        .unwrap_or("/");
                    let body = match path {
                        "/opener" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>OAuth Opener</title></head>
<body>
  <button id="open-btn" onclick="window.open('/popup', 'oauth', 'width=480,height=560')">Sign in with Google</button>
  <script>
    window.addEventListener('message', function(e) {
      document.title = 'OAUTH_OK:' + e.data;
    });
  </script>
</body></html>"#,
                        "/popup" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>OAuth Select</title></head>
<body>
  <script>
    setTimeout(function() { location.replace('/gsi/transform'); }, 150);
  </script>
</body></html>"#,
                        "/gsi/transform" => r#"<!doctype html>
<html><head><meta charset="utf-8"><title>GSI Transform</title></head>
<body>
  <script>
    if (window.opener) {
      window.opener.postMessage('google_cred_123', '*');
      window.close();
    } else {
      document.title = 'NO_OPENER';
    }
  </script>
</body></html>"#,
                        _ => "<!doctype html><html><head><title>404</title></head><body>404</body></html>",
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let _win_guard = common::real_window_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let opener_url = format!("http://127.0.0.1:{port}/opener");
    let script = format!(
        "1:open:{opener_url},3:wvwait:OAuth Opener,\
         5:wveval:open:click_window_open,6:wvwait:OAUTH_OK:google_cred_123"
    );
    let status = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(tmp.path().join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("15000")
        .arg("--min-frames")
        .arg("20")
        .arg("--exit-on-script")
        .current_dir(tmp.path())
        .status()
        .expect("run auto-scape");
    stop.store(true, Ordering::Relaxed);
    let _ = server_thread.join();

    assert!(status.success(), "auto-scape exit {status}");
    let raw = std::fs::read_to_string(&ev_path).unwrap();
    let ev: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let before = &ev["before_window_close"];
    let tabs = before["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 1, "OAuth popup must not open a disconnected tab: {tabs:?}");
    assert_eq!(
        tabs[0]["title"], "OAUTH_OK:google_cred_123",
        "expected opener to receive postMessage credential: {tabs:?}"
    );
    let cbs = before["webview_probe"]["callbacks"].as_array().unwrap();
    assert!(
        cbs.iter()
            .any(|c| c["event"] == "NewWindowRequested" && c["handled_as"] == "popup_window"),
        "expected NewWindowRequested handled_as=popup_window: {cbs:?}"
    );
    assert!(
        cbs.iter().any(|c| c["event"] == "PopupWindowCloseRequested"),
        "expected PopupWindowCloseRequested callback: {cbs:?}"
    );
}
