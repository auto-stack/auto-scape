//! PLAN-017 r2：AutoScape 是统一下载体系的前端。
//!
//! 每个用例经 AutoUI 的正式解析入口（`resolve_manifest_host_shared_for_app`）
//! 取得桌面宿主投递的受管服务身份，再运行真实 `auto-scape.exe`、真实
//! `downloads-service.exe` 与真实策略。来源站是回环桩。
//!
//! 前置：`AUTO_OS_ROOT` 指向 AutoOS 检出；服务发布件含 `submit` 的请求头支持；
//! `auto-scape` 主体已被授予 `submit`、暂停、继续、取消。

#![cfg(windows)]

use auto_ui_runtime::ui::desktop_protocol::endpoint::HostAction;
use auto_ui_runtime::ui::desktop_protocol::message::{FrameMsg, ProtocolMsg};
use auto_ui_runtime::ui::desktop_protocol::rqhost::{adopt_one, pump_client, RqIds, RqServe};
use auto_ui_runtime::ui::osconfig_daemon::{
    resolve_manifest_host_shared_for_app, ManifestHostResolution,
};
use auto_ui_runtime::ui::session::DesktopCommand;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BODY_LEN: usize = 65_536;
const TRICKLE_LEN: usize = 600_000;
const CHUNK: usize = 100_000;
const CHUNK_EVERY: Duration = Duration::from_millis(220);
/// One browser run must settle well inside the ten-second budget of a case.
/// Loading a page takes this debug build about seven seconds on its own.
const RUN_LIMIT: Duration = Duration::from_millis(9_500);

fn os_root() -> PathBuf {
    std::env::var_os("AUTO_OS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("D:/autostack/auto-os"))
}

fn prepared_rustc() -> String {
    std::env::var("ACE_NODE_DESKTOP_PREPARED_RUSTC").unwrap_or_else(|_| {
        Command::new("rustc")
            .arg("--version")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    })
}

type Managed = auto_ui_runtime::ui::osconfig_daemon::HostBackendEnv;

/// The managed service as the desktop host resolves it for AutoScape.
fn managed_for_scape() -> Managed {
    match resolve_manifest_host_shared_for_app(
        &os_root(),
        "auto-get",
        "auto-scape",
        Duration::from_secs(20),
    ) {
        ManifestHostResolution::Ready { env, .. } => env,
        other => panic!("managed service not ready for auto-scape: {other:?}"),
    }
}

fn key_of<'a>(env: &'a Managed, key: &str) -> &'a str {
    env.entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
        .unwrap_or_else(|| panic!("{key} delivered"))
}

/// One authenticated call to the real downloads service.
fn service_call(daemon: &str, cred: &str, path: &str, mut body: Value) -> Value {
    body["interface_version"] = json!("downloads.fpack/1");
    body["cred"] = json!(cred);
    let agent = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let response = agent
        .post(format!("{daemon}{path}"))
        .json(&body)
        .send()
        .unwrap_or_else(|e| panic!("the service answers {path}: {e}"));
    response
        .json()
        .unwrap_or_else(|e| panic!("a JSON answer from {path}: {e}"))
}

fn body_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 7 + 3) % 251) as u8).collect()
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }
    }
}

/// What the origin was asked, and whether the asker carried the member cookie.
#[derive(Clone, Debug)]
struct Served {
    path: String,
    cookie: bool,
}

/// Lets a test hold a file after its first chunk until it says so.
struct Hold {
    released: Mutex<bool>,
    signal: std::sync::Condvar,
}

impl Hold {
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.signal.notify_all();
    }

    fn wait(&self, limit: Duration) {
        let (mut released, waited) = (*self.released.lock().unwrap(), Instant::now());
        while !released && waited.elapsed() < limit {
            let (guard, _) = self
                .signal
                .wait_timeout(self.released.lock().unwrap(), limit)
                .unwrap();
            released = *guard;
        }
    }
}

struct Origin {
    port: u16,
    served: Arc<Mutex<Vec<Served>>>,
    stop: Arc<AtomicBool>,
    /// `Some` for a test that holds the file after its first chunk.
    _hold: Option<Arc<Hold>>,
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Origin {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn requests_for(&self, path: &str) -> Vec<Served> {
        self.served
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.path == path)
            .cloned()
            .collect()
    }
}

/// `/page` links to both files; `/member.bin` is served only to a request
/// that carries the cookie the page set. Files trickle when `hold` is set so a pause is visible.
fn spawn_origin_unless(hold: Option<Arc<Hold>>) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (served_c, stop_c) = (Arc::clone(&served), Arc::clone(&stop));
    let hold_c = hold.clone();
    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            let (stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let (served, stop, hold) = (Arc::clone(&served_c), Arc::clone(&stop_c), hold_c.clone());
            std::thread::spawn(move || serve(stream, served, stop, hold));
        }
    });
    Origin {
        port,
        served,
        stop,
        _hold: hold,
    }
}

fn serve(
    mut stream: TcpStream,
    served: Arc<Mutex<Vec<Served>>>,
    stop: Arc<AtomicBool>,
    hold: Option<Arc<Hold>>,
) {
    let Some(head) = read_head(&mut stream) else {
        return;
    };
    let first = head.lines().next().unwrap_or_default().to_owned();
    let path = first
        .split(' ')
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_owned();
    let cookie = head.lines().any(|line| {
        let mut parts = line.splitn(2, ':');
        parts
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("cookie"))
            && parts
                .next()
                .is_some_and(|value| value.contains("session=ticket-1"))
    });
    served.lock().unwrap().push(Served {
        path: path.clone(),
        cookie,
    });
    let mut reply = |status: &str, headers: &[(&str, String)], body: &[u8]| {
        let mut text = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        let _ = stream.write_all(text.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    };
    match path.as_str() {
        "/page" => {
            let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Download Page</title></head>
<body><a id="dl" href="/file.bin">download</a><a id="member" href="/member.bin">member</a></body></html>"#;
            reply(
                "200 OK",
                &[
                    ("Content-Type", "text/html; charset=utf-8".to_owned()),
                    ("Set-Cookie", "session=ticket-1; Path=/".to_owned()),
                ],
                html.as_bytes(),
            );
        }
        "/file.bin" | "/member.bin" => {
            let name = path.trim_start_matches('/');
            if name == "member.bin" && !cookie {
                reply(
                    "403 Forbidden",
                    &[("Content-Type", "text/plain".to_owned())],
                    b"member only",
                );
                return;
            }
            let body = body_bytes(if name == "member.bin" {
                BODY_LEN
            } else {
                TRICKLE_LEN
            });
            let hold = hold.filter(|_| name == "file.bin");
            let text = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(text.as_bytes());
            let _ = stream.flush();
            for (index, chunk) in body.chunks(CHUNK).enumerate() {
                if stream
                    .write_all(chunk)
                    .and_then(|_| stream.flush())
                    .is_err()
                    || stop.load(Ordering::Relaxed)
                {
                    return;
                }
                if index == 0 {
                    if let Some(hold) = &hold {
                        // Long enough for the pause to land, short enough to end a run.
                        hold.wait(Duration::from_secs(10));
                    }
                }
                if hold.is_some() {
                    std::thread::sleep(CHUNK_EVERY);
                }
            }
        }
        _ => reply("404 Not Found", &[], b""),
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    origin: Origin,
    managed: Managed,
}

impl Fixture {
    fn new() -> Self {
        Fixture::with_hold(false)
    }

    /// With `hold`, the big file waits after its first chunk until the service
    /// reports the task paused (or six seconds pass).
    fn with_hold(hold: bool) -> Self {
        let temp = tempfile::Builder::new()
            .prefix("p017-dl-")
            .tempdir()
            .unwrap();
        let home = temp.path().to_owned();
        // Earlier runs may have landed these names; the service writes the same ones.
        for name in ["file.bin", "member.bin"] {
            let _ = std::fs::remove_file(landed(name));
        }
        let hold = hold.then(|| {
            Arc::new(Hold {
                released: Mutex::new(false),
                signal: std::sync::Condvar::new(),
            })
        });
        let origin = spawn_origin_unless(hold.clone());
        let managed = managed_for_scape();
        if let Some(hold) = hold {
            let url = origin.url("/file.bin");
            let daemon = key_of(&managed, "AUTO_GET_DAEMON").to_owned();
            let cred = key_of(&managed, "AUTOGET_HANDOFF_CRED").to_owned();
            std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(15);
                while Instant::now() < deadline {
                    let paused = service_call(&daemon, &cred, "/api/list", json!({ "limit": 200 }))
                        ["tasks"]
                        .as_array()
                        .is_some_and(|tasks| {
                            tasks
                                .iter()
                                .any(|task| task["source_ref"] == url && task["state"] == "paused")
                        });
                    if paused {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                hold.release();
            });
        }
        Self {
            _temp: temp,
            home,
            origin,
            managed,
        }
    }

    fn env(&self, key: &str) -> &str {
        key_of(&self.managed, key)
    }

    /// Run the real browser with the managed keys and a script.
    fn run(&self, script: &str, daemon: &str, pid: &str, cred: &str) -> Run {
        let evidence = self.home.join(format!("evidence-{}.json", now_ns()));
        let started_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let started = Instant::now();
        let mut output = Command::new(env!("CARGO_BIN_EXE_auto-scape"))
            .arg("--webview-probe")
            .arg("--config-home")
            .arg(self.home.join("config"))
            .arg("--evidence")
            .arg(&evidence)
            .arg("--script")
            .arg(script)
            .arg("--hold-ms")
            .arg("20000")
            .arg("--min-frames")
            .arg("4")
            .arg("--exit-on-script")
            .env("AUTOSCAPE_HOME", &self.home)
            .env_remove("AUTOSCAPE_DOWNLOAD_DIR")
            .env("AUTO_GET_DAEMON", daemon)
            .env("AUTO_GET_DAEMON_PID", pid)
            .env("AUTOGET_HANDOFF_CRED", cred)
            .env("ACE_NODE_DESKTOP_PREPARED_RUSTC", prepared_rustc())
            .current_dir(&self.home)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start auto-scape");
        // Pipes are drained on their own threads: WebView2 children may hold
        // the handles for a while after the browser itself has exited.
        let drained = |pipe: Option<Box<dyn Read + Send>>| {
            let (sent, seen) = std::sync::mpsc::channel();
            if let Some(mut pipe) = pipe {
                std::thread::spawn(move || {
                    let mut text = String::new();
                    let _ = pipe.read_to_string(&mut text);
                    let _ = sent.send(text);
                });
            }
            seen
        };
        let stdout = drained(
            output
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let stderr = drained(
            output
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let status = output.wait().expect("auto-scape exits");
        // The browser's own lifetime: WebView2 children may hold the pipes
        // for a while after it is gone.
        let seen_after_ms = std::fs::read_to_string(self.home.join("downloads.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|e| e["step"] == "seen")
            .and_then(|e| e["at_ms"].as_u64())
            .map(|at| (at as u128).saturating_sub(started_ms));
        let elapsed = started.elapsed();
        self.wait_webviews_gone();
        Run {
            ok: status.success(),
            seen_after_ms,
            status: status.to_string(),
            elapsed,
            // Not part of the measured time, but the next case waits for it:
            // WebView2 children exit only some seconds after the browser, and a
            // browser started while they linger takes far longer to load a page.
            stdout: stdout
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_default(),
            stderr: stderr
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_default(),
            journal: std::fs::read_to_string(self.home.join("downloads.jsonl"))
                .unwrap_or_default()
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect(),
            evidence: serde_json::from_slice(&std::fs::read(&evidence).unwrap_or_default())
                .unwrap_or(Value::Null),
        }
    }

    /// WebView2 child processes outlive the browser by some seconds, and a
    /// browser started while they linger takes far longer to load a page. The
    /// ones of this run, named by its home folder, are stopped before the next
    /// run starts; this is not part of the measured time.
    fn wait_webviews_gone(&self) {
        let marker = self
            .home
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let script = format!(
            "for($i=0;$i -lt 60;$i++){{$p=Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object {{$_.CommandLine -like '*{marker}*'}};if(-not $p){{exit 0}};$p|ForEach-Object{{Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue}};Start-Sleep -m 500}};exit 1"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// The managed keys of this machine's real service.
    fn real(&self) -> (&str, &str, &str) {
        (
            self.env("AUTO_GET_DAEMON"),
            self.env("AUTO_GET_DAEMON_PID"),
            self.env("AUTOGET_HANDOFF_CRED"),
        )
    }

    /// Every task of this app: the service pages oldest first, so all pages are read.
    fn list(&self) -> Vec<Value> {
        let (daemon, _, cred) = self.real();
        let mut tasks = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..5 {
            let page = service_call(
                daemon,
                cred,
                "/api/list",
                json!({ "limit": 200, "cursor": cursor }),
            );
            tasks.extend(page["tasks"].as_array().cloned().unwrap_or_default());
            cursor = page["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        tasks
    }

    fn tasks_for(&self, url: &str) -> Vec<Value> {
        self.list()
            .into_iter()
            .filter(|task| task["source_ref"] == url)
            .collect()
    }

    /// Wait until the service has the task in `state`; the task record is returned.
    fn wait_task(&self, task_id: &str, wanted: &[&str]) -> Value {
        let (daemon, _, cred) = self.real();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let task = service_call(daemon, cred, "/api/get", json!({ "task_id": task_id }))
                ["task"]
                .clone();
            if task["state"]
                .as_str()
                .is_some_and(|state| wanted.contains(&state))
            {
                return task;
            }
            assert!(
                Instant::now() < deadline,
                "task {task_id} did not reach {wanted:?}: {task}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Wait until the landed file holds exactly `len` bytes; its content is
    /// returned and the file is removed again.
    fn wait_file(&self, name: &str, len: usize) -> Vec<u8> {
        let path = landed(name);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(bytes) = std::fs::read(&path) {
                if bytes.len() == len {
                    let _ = std::fs::remove_file(&path);
                    return bytes;
                }
            }
            assert!(
                Instant::now() < deadline,
                "the file did not land: {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn click(member: bool) -> String {
        // The click reports itself, so the step is done after one click.
        format!(
            "3:wveval:click:(()=>{{const e=document.querySelector('#{}');if(!e)return false;e.click();return true}})()",
            if member { "member" } else { "dl" }
        )
    }
}

struct Run {
    ok: bool,
    seen_after_ms: Option<u128>,
    #[allow(dead_code)]
    status: String,
    elapsed: Duration,
    #[allow(dead_code)]
    stdout: String,
    stderr: String,
    journal: Vec<Value>,
    evidence: Value,
}

fn now_ns() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default()
}

impl Run {
    fn steps(&self) -> Vec<&str> {
        self.journal
            .iter()
            .filter_map(|e| e["step"].as_str())
            .collect()
    }

    fn downloads(&self) -> &Value {
        self.evidence
            .get("downloads")
            .unwrap_or_else(|| &self.evidence["webview_probe"]["downloads"])
    }

    fn downloads_overlay(&self) -> &Value {
        &self.evidence["webview_probe"]["downloads_overlay_observation"]
    }

    /// The browser exits 0 only when the script ran to its end.
    fn settled(self, what: &str) -> Run {
        assert!(
            self.ok,
            "{what}: the script did not run to its end in {:.2}s\nsteps={:?}\norigin log in stdout:\n{}\nstderr:\n{}",
            self.elapsed.as_secs_f64(),
            self.steps(),
            self.downloads(),
            self.stderr
        );
        eprintln!(
            "{what}: {:.2}s, first seen after {:?} ms; steps={:?}; panel={}",
            self.elapsed.as_secs_f64(),
            self.seen_after_ms,
            self.steps(),
            self.downloads(),
        );
        assert!(
            self.elapsed < RUN_LIMIT,
            "{what} took {:.2}s",
            self.elapsed.as_secs_f64()
        );
        self
    }
}

/// Where the browser's downloads land by default, the one directory the
/// service's policy lets `auto-scape` use.
fn landed(name: &str) -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|profile| {
            PathBuf::from(profile)
                .join("Downloads")
                .join("AutoScape")
                .join(name)
        })
        .unwrap_or_else(|| PathBuf::from(name))
}

#[test]
fn p017_v01_a_click_starts_the_task_without_a_prompt() {
    let f = Fixture::new();
    let url = f.origin.url("/file.bin");
    // The service is told about the task and takes it over before the script moves on.
    let script = format!(
        "1:open:{},2:wvwait:Download Page,{},4:dlwait:submitted,5:dlwait:browser_cancelled",
        f.origin.url("/page"),
        Fixture::click(false)
    );
    let (daemon, pid, cred) = f.real();
    let run = f.run(&script, daemon, pid, cred).settled("direct start");
    let steps = run.steps();
    assert_eq!(
        steps,
        ["seen", "submitted", "browser_cancelled"],
        "{steps:?}"
    );
    assert!(
        !run.journal
            .iter()
            .any(|e| e["step"] == "service_identity_mismatch"),
        "{steps:?}"
    );
    let task_id = run.journal[1]["task_id"]
        .as_str()
        .expect("the task id is journaled");
    let tasks = f.tasks_for(&url);
    assert_eq!(tasks.len(), 1, "one task for the file: {}", f.list().len());
    assert_eq!(tasks[0]["task_id"], task_id);
    // No prompt was ever shown and the page carries no download surface.
    let probe = &run.evidence["webview_probe"];
    assert!(probe.get("download_prompt").is_none() && probe.get("download_prompt_shown").is_none());
    // The service finishes the file itself; the browser never kept a copy.
    let task = f.wait_task(task_id, &["completed"]);
    assert_eq!(task["state"], "completed");
    let bytes = f.wait_file("file.bin", TRICKLE_LEN);
    assert_eq!(bytes, body_bytes(TRICKLE_LEN));
    let browser = f.origin.requests_for("/file.bin");
    assert!(
        browser.len() >= 2,
        "the browser's request and the service's own: {browser:?}"
    );
    eprintln!("p017_v01 elapsed {:.2}s", run.elapsed.as_secs_f64());
}

#[test]
fn p017_v02_a_cookie_protected_download_is_completed_by_the_service() {
    let f = Fixture::new();
    let url = f.origin.url("/member.bin");
    // Negative control: the same URL without the login cookie is refused by the origin.
    let unauthenticated = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap()
        .get(&url)
        .send()
        .expect("origin answers unauthenticated probe");
    assert_eq!(
        unauthenticated.status().as_u16(),
        403,
        "origin must refuse member.bin when Cookie is absent"
    );
    let script = format!(
        "1:open:{},2:wvwait:Download Page,{},4:dlwait:submitted,5:dlwait:browser_cancelled",
        f.origin.url("/page"),
        Fixture::click(true)
    );
    let (daemon, pid, cred) = f.real();
    let run = f
        .run(&script, daemon, pid, cred)
        .settled("cookie protected");
    let task_id = run.journal[1]["task_id"]
        .as_str()
        .expect("the task id is journaled");
    assert_eq!(f.tasks_for(&url).len(), 1);
    // The service fetches with the page's login state and lands the member file.
    let task = f.wait_task(task_id, &["completed", "failed"]);
    assert_eq!(
        task["state"], "completed",
        "the member file needs the cookie: {task}"
    );
    assert_eq!(f.wait_file("member.bin", BODY_LEN), body_bytes(BODY_LEN));
    let requests = f.origin.requests_for("/member.bin");
    assert!(
        requests.len() >= 3 && !requests[0].cookie && requests[1..].iter().all(|s| s.cookie),
        "probe lacked cookie (403); browser and service requests all carried it: {requests:?}"
    );
    eprintln!("p017_v02 elapsed {:.2}s", run.elapsed.as_secs_f64());
}

#[test]
fn p017_v03_v04_the_panel_shows_and_controls_the_same_task() {
    let f = Fixture::with_hold(true);
    // Stage 1: on a real web page, open the quick panel and pause THROUGH the
    // Win32 owned popup that renders over the WebView HWND. Both the panel and
    // the real service then report the same task as paused.
    let script = format!(
        "1:open:{},2:wvwait:Download Page,{},4:dlwait:submitted,5:dlpanel:open,6:dlpopupwait:pause,7:dlpopup:pause,8:dlstate:paused",
        f.origin.url("/page"),
        Fixture::click(false)
    );
    let (daemon, pid, cred) = f.real();
    let run = f.run(&script, daemon, pid, cred).settled("panel pause");
    let task_id = run.journal[1]["task_id"]
        .as_str()
        .expect("the task id is journaled");
    let panel = run.downloads();
    assert_eq!(panel["open"], true, "{panel}");
    let row = panel["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["task_id"] == task_id)
        .unwrap_or_else(|| panic!("the new download is in the panel: {panel}"));
    assert_eq!(row["file_name"], "file.bin");
    assert_eq!(row["state"], "paused", "{row}");
    let written = row["bytes_written"].as_u64().unwrap_or(0);
    assert!(
        written > 0 && written < TRICKLE_LEN as u64,
        "paused mid-transfer while the origin held/trickled the file: {row}"
    );
    assert_eq!(panel["active"], true, "a paused task is not finished");
    // The owned popup must be visible over the WebView HWND and fit inside the owner.
    let overlay = run.downloads_overlay();
    assert_eq!(overlay["mechanism"], "win32_owned_popup_hwnd", "{overlay}");
    assert_eq!(overlay["popup_hwnd_visible"], true, "{overlay}");
    assert_eq!(overlay["overlaps_webview"], true, "{overlay}");
    assert_eq!(overlay["inside_owner"], true, "{overlay}");
    let popup_row = overlay["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["task_id"] == task_id))
        .unwrap_or_else(|| panic!("the native popup lists the task: {overlay}"));
    assert_eq!(popup_row["file_name"], "file.bin");
    assert_eq!(popup_row["has_progress_bar"], true, "{popup_row}");
    // AutoGet sees the same task: the service's own answer names it paused.
    assert_eq!(f.wait_task(task_id, &["paused"])["state"], "paused");

    // Stage 2: resumed from the service side (as AutoGet's window would), a
    // narrow browser window (520x700) on a web page opens the panel, fits the
    // popup completely inside the window, and sees the same task reach completed.
    let resumed = service_call(daemon, cred, "/api/resume", json!({ "task_id": task_id }));
    assert!(resumed["task"]["state"].is_string(), "{resumed}");
    let script = format!(
        "1:resize:520x700,2:open:{},3:wvwait:Download Page,4:dlpanel:open,5:dlpopupwait:visible,6:dlstate:completed",
        f.origin.url("/page")
    );
    let run = f
        .run(&script, daemon, pid, cred)
        .settled("panel follows the service (narrow)");
    let panel = run.downloads();
    let row = panel["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["task_id"] == task_id)
        .unwrap_or_else(|| panic!("the task is still in the panel: {panel}"));
    assert_eq!(row["state"], "completed", "{row}");
    let overlay = run.downloads_overlay();
    assert_eq!(overlay["mechanism"], "win32_owned_popup_hwnd", "{overlay}");
    assert_eq!(overlay["narrow"], true, "{overlay}");
    assert_eq!(overlay["popup_hwnd_visible"], true, "{overlay}");
    assert_eq!(overlay["inside_owner"], true, "narrow popup fits inside 520px window: {overlay}");
    assert_eq!(overlay["overlaps_webview"], true, "{overlay}");
    assert_eq!(
        f.wait_file("file.bin", TRICKLE_LEN),
        body_bytes(TRICKLE_LEN)
    );
    eprintln!("p017_v03_v04 stage 2 elapsed {:.2}s", run.elapsed.as_secs_f64());
}

#[test]
fn p017_v05_open_download_center_sends_activate_on_desktop_bus() {
    let temp = tempfile::Builder::new()
        .prefix("p017-v05-desktop-")
        .tempdir()
        .unwrap();
    let tmp = temp.path();
    let ev_path = tmp.join("desktop-evidence.json");
    let pipe = format!(
        r"\\.\pipe\autoscape-plan017-v05-{}-{}",
        std::process::id(),
        now_ns()
    );
    let (serve, _claim) = RqServe::start(&pipe).expect("start desktop broker pipe");
    let started = Instant::now();

    let mut child = Command::new(env!("CARGO_BIN_EXE_auto-scape"))
        .arg("--render-mode=desktop")
        .arg("--desktop-endpoint")
        .arg(&pipe)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg("1:dlcenter")
        .env("ACE_NODE_DESKTOP_PREPARED_RUSTC", prepared_rustc())
        .current_dir(tmp)
        .spawn()
        .expect("spawn desktop auto-scape");

    let adopt_deadline = Instant::now() + Duration::from_secs(6);
    let end = loop {
        if let Some(item) = serve.pending.lock().unwrap().pop() {
            break item.1;
        }
        assert!(Instant::now() < adopt_deadline, "timed out waiting for adopt");
        std::thread::sleep(Duration::from_millis(10));
    };

    let mut ids = RqIds::default();
    let (mut client, _) =
        adopt_one("auto-scape".into(), end, &mut ids, 4000).expect("adopt auto-scape");

    let mut bus_records: Vec<String> = Vec::new();
    let bus_deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < bus_deadline && bus_records.is_empty() {
        while let Some(item) = client.inner.end.try_recv() {
            let msg = item.expect("desktop protocol message");
            let actions = client
                .inner
                .endpoint
                .on_message(msg)
                .expect("host endpoint accepts message");
            for action in actions {
                match action {
                    HostAction::DesktopBus { record, .. } => {
                        bus_records.push(record);
                    }
                    HostAction::ComposeFrame {
                        wid,
                        frame_id,
                        slot,
                        ..
                    }
                    | HostAction::ComposeFrameV2 {
                        wid,
                        frame_id,
                        slot,
                        ..
                    } => {
                        let _ = client.inner.end.send(&ProtocolMsg::Frame(FrameMsg::FrameAck {
                            wid,
                            frame_id,
                            slot,
                        }));
                    }
                    HostAction::BitmapReady { wid, slot, .. } => {
                        let _ = client
                            .inner
                            .end
                            .send(&ProtocolMsg::Frame(FrameMsg::BitmapAck { wid, slot }));
                    }
                    _ => {}
                }
            }
        }
        if bus_records.is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let close = client.inner.endpoint.close().expect("host close msg");
    let _ = client.inner.end.send(&close);
    let close_deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        let _ = pump_client(&mut client, &mut ids);
        if let Some(st) = child.try_wait().expect("try_wait") {
            break st;
        }
        if Instant::now() >= close_deadline {
            let _ = child.kill();
            panic!("child exited after close; bus={bus_records:?}");
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    serve.stop(&pipe);
    assert!(status.success(), "desktop child exited 0: {status:?}");
    assert_eq!(
        bus_records,
        ["activate\tauto-get"],
        "broker receives activate record for AutoGet on desktop bus"
    );
    assert_eq!(
        DesktopCommand::parse_records(&bus_records[0]),
        vec![DesktopCommand::ActivateApp("auto-get".to_owned())],
        "desktop host parses the record as ActivateApp(auto-get)"
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < RUN_LIMIT,
        "p017_v05 took {:.2}s",
        elapsed.as_secs_f64()
    );
    eprintln!("p017_v05 elapsed {:.2}s; bus={bus_records:?}", elapsed.as_secs_f64());
}

/// A listener that answers the managed interface but is not the vouched process.
fn spawn_same_interface_listener(calls: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let Some(head) = read_head(&mut stream) else {
                continue;
            };
            calls
                .lock()
                .unwrap()
                .push(head.lines().next().unwrap_or_default().to_owned());
            let health = br#"{"status":"ok","interface":"downloads.fpack/1"}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                health.len()
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.write_all(health);
        }
    });
    port
}

fn assert_browser_download(f: &Fixture, run: Run, what: &str) {
    let run = run.settled(what);
    let steps = run.steps();
    assert_eq!(
        steps,
        ["seen", "released", "finished"],
        "the refusal is named, nothing is submitted, the browser finishes"
    );
    assert_eq!(
        run.journal
            .iter()
            .find(|e| e["step"] == "released")
            .unwrap()["reason"],
        "service_identity_mismatch"
    );
    assert!(
        run.downloads()["tasks"]
            .as_array()
            .is_none_or(|tasks| tasks.is_empty()),
        "no task is known"
    );
    let landed = f.wait_file("file.bin", TRICKLE_LEN);
    assert_eq!(landed, body_bytes(TRICKLE_LEN));
}

#[test]
fn p017_v07_same_interface_listener_is_refused_with_the_vouched_process_elsewhere() {
    let f = Fixture::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let foreign = spawn_same_interface_listener(Arc::clone(&calls));
    let daemon = format!("http://127.0.0.1:{foreign}");
    let (_, vouched, cred) = f.real();
    let script = format!(
        "1:open:{},2:wvwait:Download Page,{},4:dlwait:finished",
        f.origin.url("/page"),
        Fixture::click(false)
    );
    let run = f.run(&script, &daemon, vouched, cred);
    assert_browser_download(&f, run, "same-interface listener");
    assert!(
        calls.lock().unwrap().is_empty(),
        "the foreign listener is never contacted, credential included"
    );
}

#[test]
fn p017_v06_service_gone_after_delivery_keeps_the_browser_download() {
    let f = Fixture::new();
    let (daemon, pid, cred) = f.real();
    let status = Command::new("taskkill")
        .args(["/PID", pid, "/F"])
        .output()
        .expect("stop the service");
    assert!(
        status.status.success(),
        "taskkill: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while service_answers(daemon) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !service_answers(daemon),
        "the managed service is unreachable"
    );
    let script = format!(
        "1:open:{},2:wvwait:Download Page,{},4:dlwait:finished",
        f.origin.url("/page"),
        Fixture::click(false)
    );
    let run = f.run(&script, daemon, pid, cred);
    let requests = f.origin.requests_for("/file.bin").len();
    assert_browser_download(&f, run, "service gone");
    // Only the browser asked for the file: there was nobody to hand it to.
    assert_eq!(requests, 1);
}

fn service_answers(daemon: &str) -> bool {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(500))
        .build()
        .unwrap()
        .get(format!("{daemon}/health"))
        .send()
        .is_ok()
}
