
//! PLAN-013 Windows 浏览会话恢复与故障隔离集成测试（V-01 至 V-05）。
//!
//! 全部在隔离配置目录、隔离 WebView2 profile 与本地回环 HTTP 测试站上运行；
//! 零外部网络依赖，零测试内构建（运行前先构建 `auto-scape.exe`）。

#![cfg(windows)]


mod common;
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{
    resolve_fixture_root, AutoscapeHost, HistoryRoute,
};
use auto_scape::session_store::{
    SavedTab, SessionSnapshot, SessionStore, SESSION_SCHEMA_VERSION,
};
use auto_scape::webview_probe::{WebViewOutcome, WebViewProbeOptions};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p013-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE_M0_TEXT_ROOT or sibling auto-lang fixtures")
}

struct LoopbackHttp {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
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
    let requests = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let req_c = Arc::clone(&requests);
    let stop_c = Arc::clone(&stop);

    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let req_c = Arc::clone(&req_c);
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
                            .unwrap_or("/")
                            .to_string();
                        if !path.ends_with("/favicon.ico") {
                            req_c.lock().unwrap().push(path.clone());
                        }
                        let (delay_ms, resp) = match path.as_str() {
                            "/page1" => {
                                let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Session Page 1</title></head><body><h1>Session Page 1</h1><input id=\"q\" type=\"text\"><button id=\"btn\" onclick=\"document.getElementById('out').textContent='ok:'+document.getElementById('q').value\">Go</button><div id=\"out\"></div></body></html>";
                                (
                                    None,
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    )
                                    .into_bytes(),
                                )
                            }
                            "/page2" => {
                                let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Session Page 2</title></head><body><h1>Session Page 2</h1></body></html>";
                                (
                                    None,
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    )
                                    .into_bytes(),
                                )
                            }
                            "/doc.at" | "/doc2.at" => {
                                let body = "doc \"Session Doc\" {\n    h1 \"AutoDown Doc\"\n    p \"read only\"\n}\n";
                                (
                                    None,
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/autodown; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    )
                                    .into_bytes(),
                                )
                            }
                            "/slow" => {
                                let body = "<!doctype html><html><head><title>Slow</title></head><body>Slow</body></html>";
                                (
                                    Some(15000u64),
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    )
                                    .into_bytes(),
                                )
                            }
                            _ => (
                                None,
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found".to_vec(),
                            ),
                        };
                        if let Some(ms) = delay_ms {
                            std::thread::sleep(Duration::from_millis(ms));
                        }
                        let _ = stream.write_all(&resp);
                        let _ = stream.flush();
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    LoopbackHttp {
        port,
        requests,
        stop,
    }
}

fn step_until(host: &mut AutoscapeHost, max_ticks: usize, pred: impl Fn(&AutoscapeHost) -> bool) {
    for _ in 0..max_ticks {
        if pred(host) {
            return;
        }
        host.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_autoscape_script(
    config_home: &std::path::Path,
    work_dir: &std::path::Path,
    evidence_path: &std::path::Path,
    script: &str,
    probe: bool,
    hold_ms: u64,
) -> serde_json::Value {
    let _win_guard = common::real_window_lock();
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let mut cmd = Command::new(&exe);
    cmd.arg("--config-home")
        .arg(config_home)
        .arg("--fixture-root")
        .arg(fixture_root())
        .arg("--evidence")
        .arg(evidence_path)
        .arg("--hold-ms")
        .arg(hold_ms.to_string())
        .arg("--min-frames")
        .arg("2")
        .arg("--exit-on-script")
        .arg("--script")
        .arg(script);
    if probe {
        cmd.arg("--webview-probe")
            .arg("--webview-profile")
            .arg(config_home.join("wv-profile"));
    }
    let output = cmd
        .current_dir(work_dir)
        .output()
        .expect("run auto-scape");
    if !output.status.success() {
        let ev_text = std::fs::read_to_string(evidence_path).unwrap_or_default();
        panic!(
            "auto-scape failed ({:?}): stdout={} stderr={} evidence={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            ev_text
        );
    }
    let raw = std::fs::read_to_string(evidence_path).expect("read evidence");
    serde_json::from_str(&raw).expect("parse evidence")
}

/// V-01：正常重启、页签顺序/选中/类型/路由保真与后台页签惰性装载。
#[test]
fn p013_v01_normal_restart_lazy_restore_and_route_fidelity() {
    let started = Instant::now();
    let tmp = scratch("v01");
    let config_home = tmp.path().join("cfg");
    let server = spawn_http();

    // 1) 首轮会话：打开 Gallery、Counter、Todo、空白页与 Gallery，选中第 1 项（Counter）。
    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), config_home.clone());
        let todo_proj = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../auto-ui/examples/ui/013-todo");
        host = host
            .with_todo_project(todo_proj, config_home.join("todo-code"), None)
            .expect("todo project");
        // Tab 0: Gallery (默认)
        // Tab 1: Counter
        host.new_tab();
        host.navigate("app://auto.demo.counter/").expect("nav counter");
        step_until(&mut host, 100, |h| {
            h.active_tab()
                .committed
                .as_ref()
                .is_some_and(|c| c.session.is_some())
        });

        // Tab 2: Todo (app://auto.demo.todo/)
        host.new_tab();
        host.navigate("app://auto.demo.todo/").expect("nav todo");
        step_until(&mut host, 100, |h| {
            h.active_tab()
                .committed
                .as_ref()
                .is_some_and(|c| c.session.is_some())
        });

        // Tab 3: about:blank
        host.new_tab();

        // Tab 4: Gallery (avoid exceeding AseSessionHost 2-live-session limit)
        host.new_tab();
        host.navigate("app://auto.gallery/").expect("nav gallery4");
        step_until(&mut host, 100, |h| {
            h.active_tab()
                .committed_address() == Some("app://auto.gallery/")
        });

        // 选中 Tab 1 (Counter) 并正常关闭
        host.select_tab(1).expect("select tab 1");
        host.close_all().expect("close_all");
    }

    // 2) 重启：首帧应为 about:start 且存在可恢复候选（clean_shutdown = true）
    let mut host2 = AutoscapeHost::with_roots(fixture_root(), config_home.clone());
    assert_eq!(host2.tabs().len(), 1);
    assert_eq!(host2.active_tab().committed_address(), Some("about:start"));
    let cand = host2.recovery_candidate().expect("recovery candidate");
    assert!(!cand.crashed);
    assert_eq!(cand.snapshot.tabs.len(), 5);
    assert_eq!(cand.snapshot.active_index, 1);

    // 验证 .at 外壳同步了恢复提示
    let shell_rt = AutoShellRuntime::from_host(&host2, false).expect("auto shell");
    let states = shell_rt.states();
    assert!(states
        .iter()
        .any(|(k, v)| k == "session_recovery_visible" && matches!(v, auto_ui_runtime::ui::ace_state_bridge::AceStateValue::Bool(true))));

    // 只启动并关闭 Gallery 不消费候选
    host2.close_all().expect("close gallery without action");
    drop(host2);

    let mut host3 = AutoscapeHost::with_roots(fixture_root(), config_home.clone())
        .with_todo_project(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../auto-ui/examples/ui/013-todo"),
            config_home.join("todo-code"),
            None,
        )
        .expect("todo project on host3");
    assert!(host3.recovery_candidate().is_some(), "candidate must survive Gallery-only open/close");

    // 3) 显式恢复：立即仅装载活动页签（Tab 1: Counter），后台页签保持惰性（零多余 guest）
    let loads_before_restore = host3.session_host().metrics.loads;
    host3.restore_session().expect("restore_session");
    step_until(&mut host3, 100, |h| {
        h.active_tab().committed.as_ref().is_some_and(|c| c.session.is_some())
    });
    assert_eq!(host3.tabs().len(), 5);
    assert_eq!(host3.active_index(), 1);
    assert_eq!(host3.tabs()[0].title(), "新标签页");
    assert_eq!(host3.tabs()[1].title(), "Counter");
    assert_eq!(host3.tabs()[2].title(), "Todo");
    assert_eq!(host3.tabs()[3].title(), "新标签页");
    assert_eq!(host3.tabs()[4].title(), "Gallery");
    assert!(host3.tabs()[2].deferred_restore.is_some());
    assert!(host3.tabs()[4].deferred_restore.is_some());
    assert!(host3.tabs()[1].committed.as_ref().is_some_and(|c| c.session.is_some()), "active Counter tab must mount guest");
    assert!(host3.tabs()[2].committed.is_none(), "Todo background tab must stay lazy");
    assert_eq!(
        host3.session_host().metrics.loads - loads_before_restore,
        1,
        "restore must mount exactly the foreground tab, no background guest"
    );

    // 4) 切入后台页签 Tab 2 (Todo) 才装载
    host3.select_tab(2).expect("select tab 2");
    step_until(&mut host3, 100, |h| {
        h.active_tab().committed.as_ref().is_some_and(|c| c.session.is_some())
    });
    assert!(host3.tabs()[2].deferred_restore.is_none());
    assert_eq!(
        host3.session_host().metrics.loads - loads_before_restore,
        2,
        "background tab mounts only on first selection"
    );
    assert_eq!(host3.tabs()[2].history.len(), 1, "fresh history origin across restart");
    assert!(host3.tabs()[2].committed.as_ref().is_some_and(|c| c.session.is_some()), "Todo mounts on first selection");
    host3.close_all().expect("close host3");

    // 5) 路由保真：同一 HTTPS 地址分别以 WebView 与 AutowebLegacy 路由保存并在恢复时保持原路由
    let https_url = format!("https://127.0.0.1:{}/page1", server.port);
    let route_cfg = tmp.path().join("cfg-routes");
    let store = SessionStore::new(route_cfg.clone());
    store
        .save(&SessionSnapshot {
            version: SESSION_SCHEMA_VERSION,
            clean_shutdown: true,
            active_index: 0,
            tabs: vec![
                SavedTab {
                    address: https_url.clone(),
                    title: "WV Route".into(),
                    route: HistoryRoute::WebView,
                    pinned: false,
                    group_id: None,
                },
                SavedTab {
                    address: https_url,
                    title: "Legacy Route".into(),
                    route: HistoryRoute::AutowebLegacy,
                    pinned: false,
                    group_id: None,
                },
            ],
            tab_groups: Vec::new(),
        })
        .expect("save route fixture");
    let mut route_host = AutoscapeHost::with_roots(fixture_root(), route_cfg)
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            desktop_mode: true, // headless route check without spawning Edge
            probe_mode: false,
            profile_dir: tmp.path().join("wv-dummy"),
            runtime_dir: None,
            spki_pin: None,
            ..Default::default()
        });
    route_host.restore_session().expect("restore routes");
    let _ = server.requests.lock().unwrap().len();
    assert!(route_host.tabs()[0]
        .pending
        .as_ref()
        .is_some_and(|p| p.is_webview), "tab 0 must restore as WebView route");
    route_host.select_tab(1).expect("select tab 1");
    assert!(route_host.tabs()[1]
        .pending
        .as_ref()
        .is_some_and(|p| p.web.is_some() && !p.is_webview), "tab 1 must restore as AutowebLegacy route");
    route_host.close_all().expect("close route_host");

    let elapsed = started.elapsed().as_secs_f64();
    println!("TIMING p013_v01_normal_restart_lazy_restore_and_route_fidelity: {elapsed:.3}s");
    assert!(elapsed <= 10.0);
}

/// V-02：真实子进程异常退出恢复、未选择重开保留候选、放弃后不再提示。
#[test]
fn p013_v02_abnormal_exit_recovery_and_dismiss() {
    let _win_guard = common::real_window_lock();
    let started = Instant::now();
    let tmp = scratch("v02");
    let cfg = tmp.path().join("cfg");
    let server = spawn_http();
    let slow_url = format!("http://127.0.0.1:{}/slow", server.port);
    let mut phase = started;

    // 1) 真窗子进程提交 Clock 后发起未完成的慢请求，随后被强制结束（不执行 close_all）。
    let mut child = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_auto-scape")));
    child.arg("--config-home")
        .arg(&cfg)
        .arg("--fixture-root")
        .arg(fixture_root())
        .arg("--evidence")
        .arg(tmp.path().join("ev-killed.json"))
        .arg("--hold-ms")
        .arg("20000")
        .arg("--min-frames")
        .arg("2")
        .arg("--exit-on-script")
        .arg("--script")
        .arg(format!("2:open:app://auto.demo.clock/,6:open:{slow_url},8:wvwait:*"));
    let mut child = child.spawn().expect("spawn auto-scape");
    let deadline = Instant::now() + Duration::from_secs(8);
    let saw_slow = loop {
        if server.requests.lock().unwrap().iter().any(|r| r == "/slow") {
            break true;
        }
        if Instant::now() >= deadline || child.try_wait().ok().flatten().is_some() {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(saw_slow, "child must reach the in-flight slow request before being killed (exited={:?}, requests={:?})", child.try_wait().ok().flatten().is_some(), server.requests.lock().unwrap().clone());
    child.kill().expect("kill auto-scape");
    child.wait().expect("reaped auto-scape");
    println!("TIMING v02 phase kill-child: {:.3}s", phase.elapsed().as_secs_f64());
    phase = Instant::now();

    // 2) 重启：异常退出候选只含已提交目标；仅启动不选择就离开，候选仍保留。
    {
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        let cand = h.recovery_candidate().expect("crashed candidate");
        assert!(cand.crashed, "killed process must be reported as abnormal exit");
        assert_eq!(cand.snapshot.tabs.len(), 1);
        assert_eq!(cand.snapshot.tabs[0].address, "app://auto.demo.clock/");
        assert!(h.is_session_writer(), "kernel must release the writer lock after a kill");
    }
    println!("TIMING v02 phase crashed-host: {:.3}s", phase.elapsed().as_secs_f64());
    phase = Instant::now();

    // 3) 真窗恢复：仅重开已提交的 Clock；慢请求不重放。
    let ev3 = tmp.path().join("ev3.json");
    let j3 = run_autoscape_script(&cfg, tmp.path(), &ev3, "2:restoresession", false, 5000);
    assert_eq!(j3["session_recovery"]["load_state"], "loaded_crashed");
    assert_eq!(j3["session_recovery"]["restored_count"], 1);
    let tabs3 = j3["before_window_close"]["tabs"].as_array().unwrap();
    assert_eq!(tabs3.len(), 1);
    assert_eq!(tabs3[0]["committed_address"], "app://auto.demo.clock/");
    assert!(tabs3[0]["pending"].is_null(), "killed in-flight request must not be restored");
    assert_eq!(j3["shutdown"]["done"], true);
    println!("TIMING v02 phase restore-window: {:.3}s", phase.elapsed().as_secs_f64());
    phase = Instant::now();

    // 4) 放弃候选后再次启动不再提出同一记录。
    {
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(h.recovery_candidate().is_some(), "restored session must be offered again");
        h.dismiss_session_recovery().expect("dismiss");
        h.close_all().unwrap();
        let mut after = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(after.recovery_candidate().is_none(), "dismissed candidate must not reappear");
        assert_eq!(after.active_tab().committed_address(), Some("about:start"));
        after.close_all().unwrap();
    }
    assert_eq!(
        server.requests.lock().unwrap().iter().filter(|r| *r == "/slow").count(),
        1,
        "the unfinished slow request must not be replayed"
    );

    let elapsed = started.elapsed().as_secs_f64();
    println!("TIMING v02 phase dismiss: {:.3}s", phase.elapsed().as_secs_f64());
    println!("TIMING p013_v02_abnormal_exit_recovery_and_dismiss: {elapsed:.3}s");
    assert!(elapsed <= 10.0);
}

/// V-03：损坏/截断/未知版本快照、可重复发布失败与同配置双实例隔离。
#[test]
fn p013_v03_corrupt_version_write_failure_and_dual_instance() {
    let started = Instant::now();
    let tmp = scratch("v03");

    // 1) 缺失快照
    {
        let cfg = tmp.path().join("missing");
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg);
        assert_eq!(h.active_tab().committed_address(), Some("about:start"));
        assert!(h.recovery_candidate().is_none());
        h.close_all().unwrap();
    }

    // 2) 截断/损坏 JSON：保留旧文件不覆盖，Gallery 与收藏可用
    {
        let cfg = tmp.path().join("corrupt");
        std::fs::create_dir_all(&cfg).unwrap();
        let bad_bytes = b"{\"version\": 1, \"tabs\": [";
        std::fs::write(cfg.join("session.json"), bad_bytes).unwrap();
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert_eq!(h.active_tab().committed_address(), Some("about:start"));
        assert!(h.recovery_candidate().is_none());
        assert!(h.errors.iter().any(|e| e.contains("session:")));
        // 未浏览直接关闭不覆盖坏文件
        h.close_all().unwrap();
        assert_eq!(std::fs::read(cfg.join("session.json")).unwrap(), bad_bytes);
    }

    // 3) 未知版本：保留旧文件，Gallery 可用
    {
        let cfg = tmp.path().join("unknown-ver");
        std::fs::create_dir_all(&cfg).unwrap();
        let future_json = br#"{"version": 999, "clean_shutdown": true, "active_index": 0, "tabs": []}"#;
        std::fs::write(cfg.join("session.json"), future_json).unwrap();
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(h.recovery_candidate().is_none());
        assert!(h.errors.iter().any(|e| e.contains("unsupported version 999")));
        h.close_all().unwrap();
        assert_eq!(std::fs::read(cfg.join("session.json")).unwrap(), future_json);
    }

    // 4) 可重复发布失败：不覆盖磁盘上最后一次有效写入
    {
        let cfg = tmp.path().join("write-fail");
        let mut h = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        h.navigate("app://auto.demo.counter/").unwrap();
        step_until(&mut h, 100, |x| {
            x.active_tab().committed.as_ref().is_some_and(|c| c.session.is_some())
        });
        let valid_before = std::fs::read_to_string(cfg.join("session.json")).unwrap();
        assert!(valid_before.contains("auto.demo.counter"));

        h.set_session_write_error_override(Some("disk full (simulated)".into()));
        h.new_tab();
        let ev = h.evidence();
        assert!(ev["session_recovery"]["last_save_error"]
            .as_str()
            .unwrap_or("")
            .contains("disk full"));
        assert_eq!(
            std::fs::read_to_string(cfg.join("session.json")).unwrap(),
            valid_before,
            "failed publish must preserve last valid session.json"
        );
        h.close_all().unwrap();
    }

    // 5) 双实例同配置根：第二实例正常浏览，不抢锁、不覆盖活跃写入者会话
    {
        let cfg = tmp.path().join("dual");
        let mut h1 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(h1.is_session_writer());
        h1.navigate("app://auto.demo.counter/").unwrap();
        step_until(&mut h1, 100, |x| {
            x.active_tab().committed.as_ref().is_some_and(|c| c.session.is_some())
        });
        let snap_h1 = std::fs::read_to_string(cfg.join("session.json")).unwrap();

        let mut h2 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(!h2.is_session_writer(), "second instance must be read-only");
        assert!(h2.recovery_candidate().is_none(), "active writer must not be misclassified as crashed");
        h2.new_tab();
        h2.navigate("app://auto.demo.clock/").unwrap();
        step_until(&mut h2, 100, |x| {
            x.active_tab().committed.as_ref().is_some_and(|c| c.session.is_some())
        });
        assert_eq!(
            std::fs::read_to_string(cfg.join("session.json")).unwrap(),
            snap_h1,
            "second instance must not overwrite active writer's session.json"
        );
        h2.close_all().unwrap();
        h1.close_all().unwrap();
    }

    let elapsed = started.elapsed().as_secs_f64();
    println!("TIMING p013_v03_corrupt_version_write_failure_and_dual_instance: {elapsed:.3}s");
    assert!(elapsed <= 10.0);
}

/// V-04：真实 WebView2 渲染进程故障隔离、历史连续性与手动重试恢复。
#[test]
fn p013_v04_renderer_process_fault_and_retry() {
    let started = Instant::now();
    let tmp = scratch("v04");
    let cfg = tmp.path().join("cfg");
    let ev = tmp.path().join("ev.json");
    let server = spawn_http();
    let page1_url = format!("http://127.0.0.1:{}/page1", server.port);
    let page2_url = format!("http://localhost:{}/page2", server.port);

    // 1) 真窗 + 隔离 WebView2 profile：打开 Counter（原生正控）与 page1；先真实终止
    // GPU 进程（非内容进程：页签必须保持可交互），再触发真实渲染进程退出后重试。
    let script = format!(
        "2:open:app://auto.demo.counter/,6:newtab,8:open:{page1_url},10:wvwait:Session Page 1,12:wvcrash:gpu,22:wveval:after_gpu:document.title,23:wvwaiteval:after_gpu,26:wvcrash:renderer,28:wvwaiterr:进程,34:retry,36:wvwait:Session Page 1,38:wveval:after_retry:document.title,39:wvwaiteval:after_retry"
    );
    let j = run_autoscape_script(&cfg, tmp.path(), &ev, &script, true, 9000);
    assert_eq!(j["script_completed"], true);
    assert_eq!(j["before_window_close"]["tabs"][1]["history"].as_array().unwrap().len(), 2, "retry must not append duplicate history (about:blank + page1)");
    assert_eq!(
        j["before_window_close"]["tabs"][1]["webview_crashed"],
        false,
        "nav_log={:?}",
        j["before_window_close"]["nav_log"]
    );
    let fault_events = j["webview_probe"]["fault_events"].as_array().unwrap();
    assert!(
        fault_events.iter().any(|f| f["event"] == "ProcessFailed"
            && f["outcome"] == "non-content process; tab kept"),
        "GPU process failure must be recorded without isolating the tab: {fault_events:?}"
    );
    assert!(
        fault_events
            .iter()
            .any(|f| f["event"] == "ProcessFailed" && f.get("environment_retired").is_some()),
        "real renderer ProcessFailed must be recorded: {fault_events:?}"
    );
    assert_eq!(
        j["webview_probe"]["script_results"]["after_gpu"],
        serde_json::json!("Session Page 1"),
        "tab must stay interactive after the GPU process is killed"
    );
    let isolated: Vec<&serde_json::Value> = j["before_window_close"]["nav_log"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "webview-process-failed")
        .collect();
    assert_eq!(isolated.len(), 1, "only the renderer failure may isolate the tab");
    assert_eq!(
        j["webview_probe"]["script_results"]["after_retry"],
        serde_json::json!("Session Page 1")
    );
    assert_eq!(j["shutdown"]["done"], true);

    // 2) 正控（经事件）：单个页签的渲染进程故障不波及同环境另一网页页签与原生页签。
    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("iso-cfg"))
            .with_webview_probe(WebViewProbeOptions {
                enabled: true,
                desktop_mode: true,
                probe_mode: false,
                profile_dir: tmp.path().join("wv-iso"),
                runtime_dir: None,
                spki_pin: None,
                ..Default::default()
            });
        host.new_tab();
        host.navigate(&page1_url).expect("stage page1");
        let failed_id = host.active_tab().id;
        host.new_tab();
        host.navigate(&page2_url).expect("stage page2");
        let other_id = host.active_tab().id;
        let gallery_session = host.tabs()[0].committed.as_ref().and_then(|p| p.session);
        host.apply_webview_outcome(WebViewOutcome::ProcessFailed {
            tab_id: failed_id,
            env_generation: 1,
            controller_generation: 1,
            kind: 1,
            reason: "injected renderer failure".into(),
        });
        let failed = host.tabs().iter().find(|t| t.id == failed_id).unwrap();
        assert!(failed.webview_crashed && failed.failure.as_ref().is_some_and(|f| f.is_crash));
        let other = host.tabs().iter().find(|t| t.id == other_id).unwrap();
        assert!(!other.webview_crashed, "sibling WebView tab must not be isolated");
        assert!(other.failure.is_none() && other.pending.is_some(), "sibling keeps its navigation");
        assert_eq!(
            host.tabs()[0].committed.as_ref().and_then(|p| p.session),
            gallery_session,
            "native tab must be untouched"
        );
        assert_eq!(host.tabs()[0].webview_crashed, false);
        host.close_all().expect("close iso host");
    }

    let elapsed = started.elapsed().as_secs_f64();
    println!("TIMING p013_v04_renderer_process_fault_and_retry: {elapsed:.3}s");
    assert!(elapsed <= 10.0);
}

/// V-05：共享 WebView2 浏览器进程异常退出、去重标记、乱序/旧代次回调防护与洁净收口。
#[test]
fn p013_v05_browser_process_exit_isolation_and_cleanup() {
    let started = Instant::now();
    let tmp = scratch("v05");
    let cfg = tmp.path().join("cfg");
    let ev = tmp.path().join("ev.json");
    let server = spawn_http();
    let page1_url = format!("http://127.0.0.1:{}/page1", server.port);
    let page2_url = format!("http://127.0.0.1:{}/page2", server.port);

    // 1) 真窗：打开 Counter（原生正控）+ 两个 WebView 页签，触发共享浏览器进程退出，切回原生页签可点击，再重试 WebView 恢复
    let script = format!(
        "2:open:app://auto.demo.counter/,5:newtab,7:open:{page1_url},9:wvwait:Session Page 1,11:newtab,13:open:{page2_url},15:wvwait:Session Page 2,17:wvcrash:browser,19:wvwaiterr:浏览器进程,21:selecttab:0,22:click:2,24:selecttab:2,25:retry,27:wvwait:Session Page 2"
    );
    let j = run_autoscape_script(&cfg, tmp.path(), &ev, &script, true, 9500);
    assert_eq!(j["script_completed"], true);
    assert_eq!(j["before_window_close"]["tabs"][2]["webview_crashed"], false);
    assert_eq!(j["webview_probe"]["live_controllers"], 0, "close_all must release all controllers");
    assert_eq!(j["webview_probe"]["closed_cleanly"], true);
    assert_eq!(j["shutdown"]["done"], true);
    let exits: Vec<&str> = j["before_window_close"]["nav_log"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "webview-browser-exited")
        .map(|e| e["outcome"].as_str().unwrap_or(""))
        .collect();
    let markings: Vec<&str> = exits
        .iter()
        .copied()
        .filter(|o| o.starts_with("marked "))
        .collect();
    assert_eq!(
        markings.len(),
        1,
        "both WebView tabs in the shared environment must be marked exactly once: {exits:?}"
    );
    assert!(markings[0].starts_with("marked 2 webview tab(s)"), "{markings:?}");

    // 2) 回调边界：重复 BrowserProcessExited 与旧代次 ProcessFailed 均被丢弃不污染新环境
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cb-cfg"));
    host.apply_webview_outcome(WebViewOutcome::BrowserProcessExited {
        env_generation: 2,
        affected_tab_ids: vec![1],
        process_id: 9999,
        kind: 1,
        reason: "first exit".into(),
    });
    // 重复同一 env_generation=2 应被丢弃
    host.apply_webview_outcome(WebViewOutcome::BrowserProcessExited {
        env_generation: 2,
        affected_tab_ids: vec![1],
        process_id: 9999,
        kind: 1,
        reason: "duplicate exit".into(),
    });
    // 旧代次 env_generation=1 的 ProcessFailed 应被丢弃
    host.apply_webview_outcome(WebViewOutcome::ProcessFailed {
        tab_id: 1,
        env_generation: 1,
        controller_generation: 1,
        kind: 1,
        reason: "stale renderer failure".into(),
    });
    assert!(host.nav_log.iter().any(|e| e.outcome.contains("duplicate or stale browser exit dropped")));
    assert!(host.nav_log.iter().any(|e| e.outcome.contains("stale process failure dropped")));
    host.close_all().unwrap();

    let elapsed = started.elapsed().as_secs_f64();
    println!("TIMING p013_v05_browser_process_exit_isolation_and_cleanup: {elapsed:.3}s");
    assert!(elapsed <= 10.0);
}
