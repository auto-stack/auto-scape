//! PLAN-015 浏览器下载交接到 AutoGet 的集成测试。
//!
//! 真实 `auto-scape.exe`（`--webview-probe`）打开回环页面并从页面脚本触发下载链接；
//! 回环源站独立记录实际传输字节，桩服务按 AutoGet PLAN-007 合同应答。所有
//! 文件落在临时目录，不触碰用户的下载目录。

#![cfg(windows)]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const IFACE: &str = "downloads.fpack/1";
const BODY_LEN: usize = 1_200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceMode {
    Normal,
    RefusePrepare,
    Down,
}

struct Call {
    op: String,
    handoff_id: String,
    at: Instant,
    /// Wall-clock milliseconds, comparable with the journal and the origin log.
    at_ms: u64,
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

struct Fixture {
    tmp: tempfile::TempDir,
    home: PathBuf,
    out: PathBuf,
    /// Loopback page origin.
    port: u16,
    /// Loopback stand-in for the downloads service.
    service_port: u16,
    calls: Arc<Mutex<Vec<Call>>>,
    origin: Arc<Mutex<Value>>,
    stop: Arc<AtomicBool>,
    stop_origin: Arc<AtomicBool>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop_origin.store(true, Ordering::Relaxed);
    }
}

fn body_bytes() -> Vec<u8> {
    (0..BODY_LEN).map(|i| ((i * 7 + 3) % 251) as u8).collect()
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String)> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next()?.to_owned();
    let mut length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    while buf.len() < header_end + length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Some((first, String::from_utf8_lossy(&buf[header_end..header_end + length]).into_owned()))
}

fn respond(stream: &mut TcpStream, status: u16, reason: &str, headers: &[(&str, String)], body: &[u8]) {
    // The caller's own Content-Length wins, so a body is never announced twice.
    let length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| body.len().to_string());
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {length}\r\nConnection: close\r\n");
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("content-length") {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// A stand-in for `downloads-service` that speaks the handoff contract.
fn spawn_service(mode: ServiceMode, calls: Arc<Mutex<Vec<Call>>>) -> (u16, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_c = Arc::clone(&stop);
    std::thread::spawn(move || {
        let mut states: Vec<(String, Value)> = Vec::new();
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).ok();
                    let Some((first, body)) = read_request(&mut stream) else { continue };
                    let path = first.split(' ').nth(1).unwrap_or("/").to_owned();
                    if path == "/api/health" {
                        respond(&mut stream, 200, "OK", &[], br#"{"status":"ok","interface":"downloads.fpack/1"}"#);
                        continue;
                    }
                    let op = path.rsplit('/').next().unwrap_or("").to_owned();
                    let envelope: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let id = envelope["handoff_id"].as_str().unwrap_or("").to_owned();
                    calls.lock().unwrap().push(Call { op: op.clone(), handoff_id: id.clone(), at: Instant::now(), at_ms: wall_ms() });
                    let (status, payload) = match (mode, op.as_str()) {
                        (ServiceMode::Down, _) => (503, json!({"error":"internal"})),
                        (ServiceMode::RefusePrepare, "prepare") => (409, json!({"error":"handoff_conflict"})),
                        (_, "prepare") => {
                            states.push((id.clone(), json!({"handoff_id": id, "state": "prepared", "task_id": Value::Null})));
                            (200, json!({"ok": true, "created": true, "handoff": states.last().unwrap().1}))
                        }
                        (_, "confirm") => {
                            let view = states.iter_mut().find(|(hid, _)| *hid == id).map(|(_, view)| {
                                view["state"] = json!("confirmed");
                                view["task_id"] = json!("tsk_stub");
                                view.clone()
                            });
                            match view {
                                Some(view) => (200, json!({"ok": true, "created": true, "handoff": view})),
                                None => (404, json!({"error":"handoff_not_found"})),
                            }
                        }
                        (_, "get") | (_, "abandon") => match states.iter().find(|(hid, _)| *hid == id) {
                            Some((_, view)) => (200, json!({"ok": true, "handoff": view})),
                            None => (404, json!({"error":"handoff_not_found"})),
                        },
                        _ => (404, json!({"error":"not_found"})),
                    };
                    let text = payload.to_string();
                    respond(&mut stream, status, "Status", &[("Content-Type", "application/json".to_owned())], text.as_bytes());
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(3));
                }
                Err(_) => break,
            }
        }
    });
    (port, stop)
}

/// The page and the file it offers. `/file.bin` trickles so a cancel is visible.
fn spawn_origin(log: Arc<Mutex<Value>>, stop: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let body = body_bytes();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).ok();
                    let Some((first, payload)) = read_request(&mut stream) else { continue };
                    let path = first.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_owned();
                    let method = first.split(' ').next().unwrap_or("").to_owned();
                    match path.as_str() {
                        "/page" => {
                            let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Handoff Page</title>
<style>a,button{position:absolute;left:12px;height:48px;width:240px;font-size:18px}</style></head><body>
<a id="dl" href="/file.bin" style="top:12px">download</a>
<form id="pf" method="post" action="/post.bin"><input name="token" value="abc"></form>
<button id="post" type="submit" form="pf" style="top:72px">post</button>
</body></html>"#;
                            respond(&mut stream, 200, "OK", &[("Content-Type", "text/html; charset=utf-8".to_owned())], html.as_bytes());
                        }
                        "/file.bin" | "/post.bin" => {
                            {
                                let mut log = log.lock().unwrap();
                                let requests = log["requests"].as_u64().unwrap_or(0) + 1;
                                log["requests"] = json!(requests);
                                log["methods"].as_array_mut().unwrap().push(json!(method));
                            }
                            let name = path.trim_start_matches('/');
                            respond(&mut stream, 200, "OK", &[
                                ("Content-Type", "application/octet-stream".to_owned()),
                                ("Content-Disposition", format!("attachment; filename=\"{name}\"")),
                                ("Content-Length", body.len().to_string()),
                            ], &[]);
                            let mut sent = 0usize;
                            let mut closed = false;
                            while sent < body.len() {
                                let end = (sent + 100_000).min(body.len());
                                if stream.write_all(&body[sent..end]).is_err() || stream.flush().is_err() {
                                    closed = true;
                                    log.lock().unwrap()["closed_at_ms"] = json!(wall_ms());
                                    break;
                                }
                                sent = end;
                                log.lock().unwrap()["bytes"] = json!(sent);
                                if sent < body.len() {
                                    std::thread::sleep(Duration::from_millis(120));
                                }
                            }
                            let mut log = log.lock().unwrap();
                            log["closed"] = json!(closed);
                            log["complete"] = json!(!closed);
                        }
                        _ => respond(&mut stream, 404, "Not Found", &[], b""),
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(3));
                }
                Err(_) => break,
            }
        }
    });
    port
}

fn fixture(mode: ServiceMode) -> Fixture {
    let tmp = tempfile::Builder::new().prefix("p015-").tempdir().unwrap();
    let home = tmp.path().join("home");
    let out = tmp.path().join("out");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (service_port, stop) = spawn_service(mode, Arc::clone(&calls));
    let origin_log = Arc::new(Mutex::new(json!({"requests": 0, "methods": [], "bytes": 0, "closed": false, "complete": false, "closed_at_ms": null})));
    let stop_origin = Arc::new(AtomicBool::new(false));
    let origin_port = spawn_origin(Arc::clone(&origin_log), Arc::clone(&stop_origin));
    Fixture {
        tmp,
        home,
        out,
        port: origin_port,
        service_port,
        calls,
        origin: origin_log,
        stop,
        stop_origin,
    }
}

impl Fixture {

    fn run(&self, script: &str, managed: bool) -> Value {
        let evidence = self.home.join("evidence.json");
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_auto-scape"));
        command
            .arg("--webview-probe")
            .arg("--config-home")
            .arg(self.home.join("config"))
            .arg("--evidence")
            .arg(&evidence)
            .arg("--script")
            .arg(script)
            .arg("--hold-ms")
            .arg("9000")
            .arg("--min-frames")
            .arg("4")
            .arg("--exit-on-script")
            .env("AUTOSCAPE_HOME", &self.home)
            .env("AUTOSCAPE_HANDOFF_DIR", &self.out)
            .current_dir(&self.home);
        if managed {
            command
                .env("AUTO_GET_DAEMON", format!("http://127.0.0.1:{}", self.service_port))
                .env("AUTOGET_HANDOFF_CRED", "c".repeat(64));
        } else {
            command.env_remove("AUTO_GET_DAEMON").env_remove("AUTOGET_HANDOFF_CRED");
        }
        let output = command.output().expect("run auto-scape");
        if !output.status.success() {
            let ev: Value = serde_json::from_slice(&std::fs::read(&evidence).unwrap_or_default())
                .unwrap_or(Value::Null);
            let nav = ev["before_window_close"]["nav_log"].to_string();
            panic!(
                "auto-scape exited {:?}\nstdout: {}\nstderr: {}\nhome: {}\njournal: {:?}\norigin: {}\ncalls: {:?}\nnav: {}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
                self.home.display(),
                self.journal(),
                self.origin.lock().unwrap(),
                self.calls.lock().unwrap().iter().map(|c| c.op.clone()).collect::<Vec<_>>(),
                &nav[nav.len().saturating_sub(1500)..]
            );
        }
        serde_json::from_slice(&std::fs::read(&evidence).unwrap()).unwrap()
    }

    fn journal(&self) -> Vec<Value> {
        let path = self.home.join("download-handoff.jsonl");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn steps(&self) -> Vec<String> {
        self.journal().iter().map(|e| e["step"].as_str().unwrap_or("").to_owned()).collect()
    }
}

fn page_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/page")
}

#[test]
fn p015_v01_decline_keeps_the_browser_download() {
    let t0 = Instant::now();
    let f = fixture(ServiceMode::Normal);
    let script = format!(
        "1:open:{},2:wvwait:Handoff Page,3:wveval:click:document.querySelector('#dl').click(),4:dlanswer:no,5:dlwait:released,6:dlwait:finished:{BODY_LEN}",
        page_url(f.port)
    );
    f.run(&script, true);
    let steps = f.steps();
    assert_eq!(steps, ["seen", "released", "finished"], "{steps:?}");
    let released = f.journal().into_iter().find(|e| e["step"] == "released").unwrap();
    assert_eq!(released["reason"], "declined");
    assert!(f.calls.lock().unwrap().is_empty(), "declining must not call the service");
    let origin = f.origin.lock().unwrap().clone();
    assert_eq!(origin["bytes"], BODY_LEN);
    assert_eq!(origin["complete"], true);
    let file = f.out.join("file.bin");
    assert_eq!(std::fs::read(&file).unwrap().len(), BODY_LEN);
    std::fs::remove_file(file).unwrap();
    eprintln!("p015_v01 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p015_v02_accept_cancels_the_browser_then_confirms() {
    let t0 = Instant::now();
    let f = fixture(ServiceMode::Normal);
    let script = format!(
        "1:open:{},2:wvwait:Handoff Page,3:wveval:click:document.querySelector('#dl').click(),4:dlanswer:yes,5:dlwait:confirmed",
        page_url(f.port)
    );
    f.run(&script, true);
    let steps = f.steps();
    assert_eq!(
        steps,
        ["seen", "accepting", "prepared", "browser_cancelled", "confirmed"],
        "{steps:?}"
    );
    let confirmed = f.journal().into_iter().find(|e| e["step"] == "confirmed").unwrap();
    assert_eq!(confirmed["task_id"], "tsk_stub");
    let calls = f.calls.lock().unwrap();
    let ops: Vec<&str> = calls.iter().map(|c| c.op.as_str()).collect();
    assert_eq!(ops, ["prepare", "confirm"]);
    assert!(calls[1].at > calls[0].at, "confirm follows prepare");
    // Confirm is sent only after the host saw the browser download end. The
    // origin notices the closed connection a little later (<= 0.4 s measured),
    // so it is checked against the cancel, not against the confirm.
    let cancelled_at_ms = f.journal().iter().find(|e| e["step"] == "browser_cancelled").unwrap()["at_ms"]
        .as_u64()
        .unwrap();
    assert!(calls[1].at_ms >= cancelled_at_ms, "confirm {} before browser cancel {}", calls[1].at_ms, cancelled_at_ms);
    let origin = f.origin.lock().unwrap().clone();
    assert_eq!(origin["closed"], true, "the browser transfer is cut");
    assert!(
        origin["bytes"].as_u64().unwrap() < BODY_LEN as u64,
        "the browser did not finish: {:?}",
        origin["bytes"]
    );
    assert!(
        origin["closed_at_ms"].as_u64().unwrap() >= cancelled_at_ms,
        "the origin cannot see the close before the host cancelled"
    );
    assert!(!f.out.join("file.bin").exists(), "no browser file after a handover");
    eprintln!("p015_v02 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p015_v03_post_download_is_skipped_and_stays_with_the_browser() {
    let t0 = Instant::now();
    let f = fixture(ServiceMode::Normal);
    let script = format!(
        "1:open:{},2:wvwait:Handoff Page,3:wveval:click:document.querySelector('#post').click(),4:dlwait:skipped,5:dlwait:finished:{BODY_LEN}",
        page_url(f.port)
    );
    f.run(&script, true);
    let steps = f.steps();
    assert_eq!(steps, ["skipped", "finished"], "{steps:?}");
    assert!(f.calls.lock().unwrap().is_empty());
    assert_eq!(f.origin.lock().unwrap()["methods"], json!(["POST"]));
    let file = f.out.join("post.bin");
    assert_eq!(std::fs::read(&file).unwrap().len(), BODY_LEN);
    eprintln!("p015_v03 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p015_v04_unavailable_service_releases_the_browser_download() {
    let t0 = Instant::now();
    let f = fixture(ServiceMode::Down);
    let script = format!(
        "1:open:{},2:wvwait:Handoff Page,3:wveval:click:document.querySelector('#dl').click(),4:dlanswer:yes,5:dlwait:released,6:dlwait:finished:{BODY_LEN}",
        page_url(f.port)
    );
    f.run(&script, true);
    let steps = f.steps();
    assert_eq!(steps, ["seen", "accepting", "released", "finished"], "{steps:?}");
    let released = f.journal().into_iter().find(|e| e["step"] == "released").unwrap();
    assert_eq!(released["reason"], "service_unavailable");
    assert_eq!(f.calls.lock().unwrap().len(), 1, "one prepare attempt");
    std::fs::remove_file(f.out.join("file.bin")).ok();
    eprintln!("p015_v04 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p015_v05_refused_prepare_releases_the_browser_download() {
    let t0 = Instant::now();
    let f = fixture(ServiceMode::RefusePrepare);
    let script = format!(
        "1:open:{},2:wvwait:Handoff Page,3:wveval:click:document.querySelector('#dl').click(),4:dlanswer:yes,5:dlwait:released,6:dlwait:finished:{BODY_LEN}",
        page_url(f.port)
    );
    f.run(&script, true);
    let steps = f.steps();
    assert_eq!(steps, ["seen", "accepting", "released", "finished"], "{steps:?}");
    let released = f.journal().into_iter().find(|e| e["step"] == "released").unwrap();
    assert_eq!(released["reason"], "refused:handoff_conflict");
    assert_eq!(f.calls.lock().unwrap().len(), 1, "no confirm after a refused prepare");
    let file = f.out.join("file.bin");
    assert_eq!(std::fs::read(&file).unwrap().len(), BODY_LEN);
    eprintln!("p015_v05 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}
