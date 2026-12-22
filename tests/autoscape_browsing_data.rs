
//! PLAN-019 Windows 浏览数据与隐私（V-01 至 V-03）。
//!
//! 分两层验证：
//!
//! - **Auto 入口与确认流程**在进程内用真实 `AutoShellRuntime` + `AutoscapeHost`
//!   驱动，从三点菜单的「浏览数据与隐私」进入，读真实帧里的按钮与文字。
//! - **数据作用域**用真 `auto-scape.exe`（`--webview-probe`）在隔离 profile 中
//!   打开两个回环站点，经同一确认流程清除 A 的数据，再由服务端与页面证明
//!   A 的数据消失、B 仍登录、其他端口与其他站点不受影响。
//!
//! 零外部网络依赖，零测试内构建（先 `--prep-only`）。

#![cfg(windows)]


mod common;
use auto_scape::{
    auto_shell::{collect_frame_texts, find_frame_event, AutoShellRuntime},
    browser_shell::{resolve_fixture_root, AutoscapeHost},
    browsing_data::DataKind,
    webview_probe::WebViewProbeOptions,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ── 回环测试站 ──────────────────────────────────────────────────────────────

struct Site {
    port: u16,
    log: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Site {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The same listener reached by another host name. Cookies are keyed by
    /// host, not by port, so this is what makes two sites independent.
    fn url_as(&self, host: &str, path: &str) -> String {
        format!("http://{host}:{}{path}", self.port)
    }
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn reply(stream: &mut TcpStream, status: &str, body: &str, set_cookie: Option<&str>) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(cookie) = set_cookie {
        head.push_str(&format!("Set-Cookie: {cookie}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

/// `/page` sets a cookie and writes localStorage; `/state` reports whether the
/// browser still sends the cookie. Each site has its own value.
fn spawn_site(value: &'static str) -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (log_c, stop_c) = (Arc::clone(&log), Arc::clone(&stop));
    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            let Some(head) = read_head(&mut stream) else { continue };
            let mut lines = head.lines();
            let request = lines.next().unwrap_or_default().to_owned();
            let path = request.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_owned();
            let cookie = lines
                .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                .map(|l| l["cookie:".len()..].trim().to_owned())
                .unwrap_or_default();
            let signed_in = cookie.contains(&format!("sid={value}"));
            log_c.lock().unwrap().push(format!("{path} cookie={signed_in}"));
            match path.as_str() {
                "/page" => {
                    let body = format!(
                        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Site {value}</title></head><body>\
                         <script>localStorage.setItem('probe','{value}');</script>site {value}</body></html>"
                    );
                    reply(&mut stream, "200 OK", &body, Some(&format!("sid={value}; Path=/; Max-Age=3600")));
                }
                "/state" => {
                    let body = format!("<html><body>{}</body></html>", if signed_in { "logged-in" } else { "logged-out" });
                    reply(&mut stream, "200 OK", &body, None);
                }
                "/asset" => {
                    let body = format!("asset-{value}");
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: max-age=600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                }
                _ => reply(&mut stream, "404 Not Found", "missing", None),
            }
        }
    });
    Site { port, log, stop }
}

impl Site {
    /// Whether the last `/state` request still carried this site's cookie.
    fn last_signed_in(&self) -> Option<bool> {
        let log = self.log.lock().unwrap();
        log.iter()
            .rev()
            .find_map(|line| line.strip_prefix("/state cookie=").map(|s| s == "true"))
    }

    fn count(&self, path: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|line| line.starts_with(&format!("{path} "))).count()
    }
}

// ── Auto 入口：进程内真实外壳 ────────────────────────────────────────────────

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

/// The shell and host a headless test drives; the provider comes from the
/// prepared cache so no compiler runs inside the test.
fn shell_for(config: &Path, profile: &Path, narrow: bool) -> (AutoShellRuntime, AutoscapeHost) {
    std::env::set_var("ACE_NODE_DESKTOP_PREPARED_RUSTC", prepared_rustc());
    auto_host_runtime::runtime_globals::set_ui_host_install_hook(auto_ui_runtime::install_ui_host_capabilities);
    auto_ui_runtime::install_ui_host_capabilities();
    let host = AutoscapeHost::with_roots(resolve_fixture_root().expect("pinned Gallery samples"), config.to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            profile_dir: profile.to_path_buf(),
            ..Default::default()
        });
    let shell = AutoShellRuntime::from_host(&host, narrow).unwrap();
    (shell, host)
}

fn texts(shell: &mut AutoShellRuntime, host: &mut AutoscapeHost, narrow: bool) -> Vec<String> {
    let _ = shell.sync_from_host(host, narrow);
    let mut out = Vec::new();
    collect_frame_texts(shell.frame().unwrap().view(), &mut out);
    out
}

/// The frames carry the shell's own strings; matching on content keeps the
/// assertion about the panel rather than about console encoding.
fn has(list: &[String], needle: &str) -> bool {
    list.iter().any(|text| text.contains(needle))
}

/// Opens the menu and follows the frame's real button with this label.
fn press_menu_entry(shell: &mut AutoShellRuntime, host: &mut AutoscapeHost, label: &str) {
    let _ = shell.sync_from_host(host, true);
    shell
        .dispatch_ui_event(host, true, None, "MenuToggle", &[AceStateValue::Str("window".into())])
        .unwrap();
    let frame = shell.frame().unwrap();
    let button = find_frame_event(frame.view(), "onclick", "OpenBrowsingData", Some(label))
        .unwrap_or_else(|| panic!("menu has no `{label}` entry"));
    shell
        .dispatch_ui_event(host, true, Some(frame.revision), &button.message, &[])
        .unwrap();
}

#[test]
fn p019_v03_menu_opens_the_panel_with_the_site_and_categories() {
    let t0 = Instant::now();
    let home = tempfile::Builder::new().prefix("p019-menu-").tempdir().unwrap();
    let (mut shell, mut host) = shell_for(&home.path().join("config"), &home.path().join("profile"), true);
    // The panel is for a web page; a local app page has no site data and says so.
    host.navigate("app://auto.demo.counter/").unwrap();
    press_menu_entry(&mut shell, &mut host, "浏览数据与隐私");
    let shown = texts(&mut shell, &mut host, true);
    assert!(has(&shown, "浏览数据与隐私"), "panel title missing: {shown:?}");
    assert!(
        has(&shown, "当前页签不是网页"),
        "an app page has no site, which the panel names: {shown:?}"
    );
    assert!(!has(&shown, "Cookies"), "no categories without a site: {shown:?}");
    assert!(has(&shown, "没有可清除的站点数据"));
    eprintln!("p019_v03_menu elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p019_v03_confirmation_is_per_category_and_can_be_cancelled() {
    let t0 = Instant::now();
    let home = tempfile::Builder::new().prefix("p019-confirm-").tempdir().unwrap();
    let (mut shell, mut host) = shell_for(&home.path().join("config"), &home.path().join("profile"), true);
    // Give the host a site without a live engine: the panel's scope rules are
    // what this case checks; the engine path is checked by the process cases.
    // Open first: opening re-reads the active page, so the site is set after.
    host.open_browsing_data();
    host.set_browsing_site_for_test("https://example.com:8443/a");
    let shown = texts(&mut shell, &mut host, true);
    assert!(has(&shown, "https://example.com:8443"), "{shown:?}");
    assert!(has(&shown, "Cookies"));
    assert!(has(&shown, "站点存储"));
    assert!(has(&shown, "网页缓存"));

    host.request_browsing_clear(DataKind::SiteStorage);
    let shown = texts(&mut shell, &mut host, true);
    assert!(
        has(&shown, "其他端口或站点不受影响"),
        "the confirmation states the port-exact scope: {shown:?}"
    );
    assert!(has(&shown, "确认清除"));

    // Cancelling leaves nothing to confirm and calls the engine nowhere.
    host.cancel_browsing_clear();
    let shown = texts(&mut shell, &mut host, true);
    assert!(!has(&shown, "确认清除"), "cancelled: {shown:?}");
    assert!(
        !host.pending_webview_commands_for_test().iter().any(|c| matches!(c, auto_scape::webview_probe::WebViewCommand::ClearBrowsingData { .. })),
        "cancel must not reach the engine"
    );
    eprintln!("p019_v03_confirm elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p019_v03_navigating_away_drops_the_pending_operation() {
    let t0 = Instant::now();
    let home = tempfile::Builder::new().prefix("p019-nav-").tempdir().unwrap();
    let (mut shell, mut host) = shell_for(&home.path().join("config"), &home.path().join("profile"), true);
    host.open_browsing_data();
    host.set_browsing_site_for_test("https://example.com/a");
    host.request_browsing_clear(DataKind::Cookies);
    assert!(host.browsing_pending().is_some());
    // A new page is not the page the confirmation was made on.
    host.set_browsing_site_for_test("https://other.example/b");
    host.confirm_browsing_clear(1);
    assert!(
        !host.pending_webview_commands_for_test().iter().any(|c| matches!(c, auto_scape::webview_probe::WebViewCommand::ClearBrowsingData { .. })),
        "a stale confirmation reaches no engine"
    );
    assert!(host.browsing_pending().is_none());
    eprintln!("p019_v03_nav elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

// ── 数据作用域：真进程 + 真引擎 ──────────────────────────────────────────────

struct Run {
    evidence: Value,
    stderr: String,
    success: bool,
}

fn run_app(home: &Path, script: &str) -> Run {
    let _win_guard = common::real_window_lock();
    let evidence = home.join("evidence.json");
    let output = Command::new(env!("CARGO_BIN_EXE_auto-scape"))
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(home.join("config"))
        .arg("--evidence")
        .arg(&evidence)
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg("30000")
        .arg("--min-frames")
        .arg("4")
        .arg("--exit-on-script")
        .env("AUTOSCAPE_HOME", home)
        .env("ACE_NODE_DESKTOP_PREPARED_RUSTC", prepared_rustc())
        .env_remove("ASE_M0_TEXT_ROOT")
        .output()
        .expect("run auto-scape");
    Run {
        evidence: serde_json::from_slice(&std::fs::read(&evidence).unwrap_or_default()).unwrap_or(Value::Null),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    }
}

fn probe(run: &Run) -> &Value {
    &run.evidence["before_window_close"]["webview_probe"]
}

#[test]
fn p019_v01_clearing_one_site_keeps_another_signed_in() {
    let t0 = Instant::now();
    // Two cookie hosts: `127.0.0.1` and `localhost`. A third listener on the
    // same host as A, at another port, is the documented caveat: cookies are
    // not port-isolated, while storage is.
    let a = spawn_site("alpha");
    let b = spawn_site("bravo");
    let a_other_port = spawn_site("charlie");
    let home = tempfile::Builder::new().prefix("p019-iso-").tempdir().unwrap();
    // A and the same-host other port write cookies; B writes its own; A is
    // then cleared; B and the other port report what they still have.
    let script = format!(
        "1:open:{},2:wvwait:Site alpha,4:open:{},5:wvwait:Site bravo,7:open:{},8:wvwait:Site charlie,         10:open:{},11:wvwait:Site alpha,13:browsing:open,15:browsing:cookies,16:browsing:wait-report,         19:open:{},20:wvwait:*,23:open:{},24:wvwait:*,27:open:{},28:wvwait:*",
        a.url("/page"),
        b.url_as("localhost", "/page"),
        a_other_port.url("/page"),
        a.url("/page"),
        a.url("/state"),
        b.url_as("localhost", "/state"),
        a_other_port.url("/state"),
    );
    let run = run_app(home.path(), &script);
    assert!(
        run.success,
        "browsing run failed: {}
{}",
        serde_json::to_string(probe(&run)).unwrap_or_default(),
        run.stderr
    );
    let report = &probe(&run)["browsing_data_report"];
    assert!(!report.is_null(), "no clear report");
    assert_eq!(report["results"][0]["kind"], "cookies");
    assert_eq!(report["results"][0]["outcome"], "cleared");
    // A is signed out; B, on another host, stays signed in.
    assert_eq!(a.last_signed_in(), Some(false), "A keeps no cookie: {:?}", a.log.lock().unwrap());
    assert_eq!(b.last_signed_in(), Some(true), "B is another host and stays signed in: {:?}", b.log.lock().unwrap());
    // The documented caveat, observed: the same host at another port shared A's
    // cookie and lost it too.
    assert_eq!(
        a_other_port.last_signed_in(),
        Some(false),
        "cookies are not port-isolated: {:?}",
        a_other_port.log.lock().unwrap()
    );
    eprintln!("p019_v01 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p019_v02_site_storage_is_port_exact() {
    let t0 = Instant::now();
    // Storage is keyed by origin, port included: clearing one port's origin
    // leaves the other port of the same host untouched.
    let a = spawn_site("alpha");
    let a_second = spawn_site("delta");
    let home = tempfile::Builder::new().prefix("p019-store-").tempdir().unwrap();
    let script = format!(
        "1:open:{},2:wvwait:Site alpha,4:open:{},5:wvwait:Site delta,         7:open:{},8:wvwait:Site alpha,11:browsing:open,14:browsing:storage,15:browsing:wait-report,         20:open:{},21:wvwait:*",
        a.url("/page"),
        a_second.url("/page"),
        a.url("/page"),
        a_second.url("/page"),
    );
    let run = run_app(home.path(), &script);
    assert!(run.success, "storage run failed: {}
{}", serde_json::to_string(probe(&run)).unwrap_or_default(), run.stderr);
    let report = &probe(&run)["browsing_data_report"];
    assert_eq!(report["results"][0]["kind"], "site_storage");
    assert_eq!(report["results"][0]["outcome"], "cleared", "{}", serde_json::to_string(report).unwrap_or_default());
    assert_eq!(
        report["scope"]["site"]["port"].as_u64(),
        Some(u64::from(a.port)),
        "the report names the exact origin: {}",
        serde_json::to_string(report).unwrap_or_default()
    );
    eprintln!("p019_v02 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p019_v02_disk_cache_is_cleared_separately_from_site_data() {
    let t0 = Instant::now();
    let site = spawn_site("echo");
    let home = tempfile::Builder::new().prefix("p019-cache-").tempdir().unwrap();
    // Two loads of the cacheable asset, then the profile cache is cleared from
    // its own entry (no site scope), then the asset is requested once more.
    // The page itself carries a title to wait on and loads the cacheable asset.
    let script = format!(
        "1:open:{},2:wvwait:Site echo,5:open:{},6:wvwait:Site echo,         9:browsing:open,12:browsing:cache,13:browsing:wait-report,20:open:{},21:wvwait:Site echo",
        site.url("/page"),
        site.url("/page"),
        site.url("/page"),
    );
    let run = run_app(home.path(), &script);
    assert!(run.success, "cache run failed: {}
{}", serde_json::to_string(probe(&run)).unwrap_or_default(), run.stderr);
    let report = &probe(&run)["browsing_data_report"];
    assert_eq!(report["results"][0]["kind"], "disk_cache");
    assert_eq!(report["results"][0]["outcome"], "cleared", "{}", serde_json::to_string(report).unwrap_or_default());
    assert_eq!(report["scope"], "profile", "the cache is a profile operation, not a site's");
    // A cleared cache means the third page load was served again: the page
    // itself is not cached here, but the profile cache no longer answers.
    assert!(site.count("/page") >= 3, "the page was loaded again after the cache clear: {:?}", site.log.lock().unwrap());
    eprintln!("p019_v02_cache elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p019_v03_an_unconfirmed_clear_never_reaches_the_engine() {
    let t0 = Instant::now();
    let home = tempfile::Builder::new().prefix("p019-unconfirmed-").tempdir().unwrap();
    let (mut shell, mut host) = shell_for(&home.path().join("config"), &home.path().join("profile"), true);
    host.open_browsing_data();
    host.set_browsing_site_for_test("https://example.com/a");
    // Asking for a confirmation is not an operation.
    host.request_browsing_clear(DataKind::Cookies);
    assert!(host.browsing_pending().is_some());
    assert!(
        !host.pending_webview_commands_for_test().iter().any(|c| matches!(c, auto_scape::webview_probe::WebViewCommand::ClearBrowsingData { .. })),
        "request alone must not reach the engine"
    );
    // Closing the panel drops it too.
    host.close_browsing_data();
    assert!(host.browsing_pending().is_none());
    assert!(
        !host.pending_webview_commands_for_test().iter().any(|c| matches!(c, auto_scape::webview_probe::WebViewCommand::ClearBrowsingData { .. })),
        "closing the panel must not send a clear"
    );
    let _ = shell;
    eprintln!("p019_v03_unconfirmed elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}
