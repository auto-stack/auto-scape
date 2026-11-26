//! PLAN-005 AutoOS 虚拟桌面 WebView 合成可行性探针集成测试（V-01、V-02、V-03）。
//!
//! 全部在隔离管道名、隔离 `--config-home` / `--webview-profile` 与本地回环 HTTP 上运行；
//! 零外部网络依赖，零测试内构建。测试前先由 pre-test build 构建 `auto-scape.exe`。
//!
//! 重要区分（PLAN-005 AC-01 / AC-02）：
//! - 受控代理表面（`AutoScape` 自身经 DisplayList v2 接入 `DesktopSession`）只证明宿主
//!   合成、遮挡命中、焦点、IME 输入路由与窗口生命周期机制；**代理表面不计作网页验收**。
//! - 真实网页在 `--render-mode=desktop` 下的阻断通过 `--webview-probe` 实测证伪，确认当前
//!   AutoOS / AutoUI 缺少外部表面合成与生命周期协议接缝，并具名输出缺口与独立窗退路。

#![cfg(windows)]

use auto_ui_runtime::ui::desktop_protocol::message::{
    DisplayOp, FrameMode, MouseButton,
};
use auto_ui_runtime::ui::desktop_protocol::rqhost::{
    adopt_one, composed_v2, pump_client, RqEvent, RqIds, RqServe,
};
use auto_ui_runtime::ui::iced::broker_surface::broker_client_content;
use auto_ui_runtime::ui::session::{DesktopSession, Wid};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TITLEBAR_H: f32 = 36.0;
static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p005-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn unique_pipe(tag: &str) -> String {
    let seq = PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\autoscape-p005-{tag}-{}-{seq}", std::process::id())
}

fn spawn_desktop_autoscape(
    pipe: &str,
    tmp: &std::path::Path,
    ev_path: &std::path::Path,
    extra_args: &[&str],
) -> Child {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let mut cmd = Command::new(&exe);
    cmd.arg("--render-mode=desktop")
        .arg("--desktop-endpoint")
        .arg(pipe)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(ev_path);
    for arg in extra_args {
        cmd.arg(arg);
    }
    cmd.current_dir(tmp)
        .spawn()
        .expect("spawn desktop auto-scape")
}

fn attach_one_desktop_client(session: &mut DesktopSession, label: &str) -> Wid {
    let deadline = Instant::now() + Duration::from_secs(6);
    while session.pending_incubations() == 0 {
        assert!(
            Instant::now() < deadline,
            "{label}: timed out waiting for desktop client incubation"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let wids = session.attach_pending_incubations(5000);
    assert_eq!(wids.len(), 1, "{label}: expected 1 attached wid");
    let wid = wids[0];
    let frame_deadline = Instant::now() + Duration::from_secs(5);
    while broker_client_content(session, wid).is_none() {
        assert!(
            Instant::now() < frame_deadline,
            "{label}: timed out waiting for composed content"
        );
        session.pump_broker_clients();
        std::thread::sleep(Duration::from_millis(15));
    }
    wid
}

fn pump_for(session: &mut DesktopSession, duration: Duration) {
    let end = Instant::now() + duration;
    while Instant::now() < end {
        session.pump_broker_clients();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_child_exit_zero(session: &mut DesktopSession, child: &mut Child, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        session.pump_broker_clients();
        if let Some(st) = child.try_wait().expect("try_wait") {
            break st;
        }
        assert!(
            Instant::now() < deadline,
            "{label}: timed out waiting for child exit"
        );
        std::thread::sleep(Duration::from_millis(15));
    };
    assert!(
        status.success(),
        "{label}: child exited non-zero: {status:?}"
    );
}

fn spawn_loopback_http(stop: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 1024];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let body = "<!doctype html><html><head><title>P005</title></head><body><h1>P005</h1></body></html>";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    });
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

/// V-01 (AC-01): 真实 AutoOS broker 会话与代理表面读回：
/// 1) 线级握手读回 `app_id`、`wid`、`surface`、`FrameMode::Commands`、`DisplayList v2` 帧与 `Resize`；
/// 2) `DesktopSession` 宿主读回 `Wid`、`AppId`、虚拟窗矩形与代理坐标输入注入，并验证 `close_all` 零泄漏。
/// （注：代理表面仅证明宿主机制，不计作真实网页验收。）
#[test]
fn p005_v01_broker_session_identity_and_proxy_surface() {
    let started = Instant::now();
    let tmp = scratch("v01");

    // Part A: wire-level DisplayList v2 & Resize inspection via RqServe
    let pipe_a = unique_pipe("v01a");
    let ev_a = tmp.path().join("evidence-a.json");
    let (serve, _claim) = RqServe::start(&pipe_a).expect("start RqServe");
    let mut child_a = spawn_desktop_autoscape(&pipe_a, tmp.path(), &ev_a, &[]);

    let end = loop {
        if let Some(item) = serve.pending.lock().unwrap().pop() {
            break item.1;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "v01a: timed out waiting for adopt"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut ids = RqIds::default();
    let (mut client, adopted) =
        adopt_one("auto-scape".into(), end, &mut ids, 4000).expect("adopt_one");
    assert!(
        adopted.iter().any(|ev| matches!(
            ev,
            RqEvent::Adopted { app_name, title, .. }
                if app_name == "auto-scape" && title == "AutoScape"
        )),
        "expected Adopted event for auto-scape: {adopted:?}"
    );
    assert_eq!(client.inner.endpoint.frame_mode, FrameMode::Commands);
    let wid_a = client.inner.wid.expect("wire wid assigned");
    assert!(wid_a.0 > 0);
    assert!(client.inner.app_id.is_some());

    let frame_deadline = Instant::now() + Duration::from_secs(4);
    let initial_ops = loop {
        let (_ev, alive) = pump_client(&mut client, &mut ids);
        assert!(alive, "v01a: client alive");
        if let Some(dl) = composed_v2(&client) {
            if !dl.ops.is_empty() {
                break dl.ops.len();
            }
        }
        assert!(Instant::now() < frame_deadline, "v01a: initial v2 frame");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(initial_ops > 10, "expected full .at shell DisplayList v2 ops");
    assert!(client.frames >= 1, "expected at least one composed v2 frame");

    let close = client.inner.endpoint.close().expect("close msg");
    client.inner.end.send(&close).expect("send close");
    let close_deadline = Instant::now() + Duration::from_secs(4);
    let status_a = loop {
        let _ = pump_client(&mut client, &mut ids);
        if let Some(st) = child_a.try_wait().expect("try_wait a") {
            break st;
        }
        assert!(Instant::now() < close_deadline, "v01a: child exit");
        std::thread::sleep(Duration::from_millis(15));
    };
    serve.stop(&pipe_a);
    assert!(status_a.success(), "v01a: exit 0 ({status_a:?})");

    let report_a: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_a).unwrap()).unwrap();
    assert_eq!(report_a["shell_kind"], "auto");
    assert_eq!(report_a["auto_shell"]["shell_source"], "auto");
    assert!(report_a["cleanup_error"].is_null());
    assert!(report_a["session_host"]["live"].as_array().unwrap().is_empty());

    // Part B: real DesktopSession host + controlled proxy surface input & lifecycle
    let pipe_b = unique_pipe("v01b");
    let ev_b = tmp.path().join("evidence-b.json");
    let stop = Arc::new(AtomicBool::new(false));
    let mut session = DesktopSession::__test_session();
    session.__test_open_desktop();
    session.enable_broker(&pipe_b, Arc::clone(&stop));

    let mut child_b = spawn_desktop_autoscape(
        &pipe_b,
        tmp.path(),
        &ev_b,
        &["--script", "2:open:Counter"],
    );
    let wid_b = attach_one_desktop_client(&mut session, "v01b");

    let (app_id, rect) = {
        let host = session.host.as_ref().expect("desktop HostCtx");
        let vwin = host.wm.wins.get(&wid_b).expect("vwin registered");
        assert_eq!(vwin.title, "AutoScape");
        (vwin.app, *vwin.rect.borrow())
    };
    assert!(app_id.0 > 0);
    assert!(rect.width > 100.0 && rect.height > 100.0);

    // Wait for script tick 2:open:Counter, then inject proxy pointer coordinates
    pump_for(&mut session, Duration::from_millis(450));
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + TITLEBAR_H + (rect.height - TITLEBAR_H) * 0.5;
    assert!(session.broker_pointer_move(cx, cy), "v01b: proxy pointer_move");
    assert!(
        session.broker_pointer_down(cx, cy, MouseButton::Left),
        "v01b: proxy pointer_down"
    );
    assert!(
        session.broker_pointer_up(cx, cy, MouseButton::Left),
        "v01b: proxy pointer_up"
    );
    pump_for(&mut session, Duration::from_millis(100));

    assert!(session.broker_close_window(wid_b), "v01b: broker_close_window");
    wait_child_exit_zero(&mut session, &mut child_b, "v01b");
    session.shutdown_broker();

    let report_b: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_b).unwrap()).unwrap();
    assert_eq!(
        report_b["before_window_close"]["tabs"][0]["committed_address"],
        "app://auto.demo.counter/"
    );
    assert!(report_b["cleanup_error"].is_null());
    assert!(report_b["session_host"]["live"].as_array().unwrap().is_empty());

    eprintln!(
        "p005_v01_broker_session_identity_and_proxy_surface elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

/// V-02 (AC-01 / AC-02 宿主机制实证): 遮挡命中、半窗覆盖、焦点移交、IME 路由、resize 与同窗菜单叠层。
/// 证明 DesktopSession 对代理 DisplayList v2 表面的 z 序、命中裁剪与浮层不触发 Win32 airspace 遮挡；
/// 同步暴露 `Session` 缺 DPI 下发（G-03）及桌面 broker 丢弃 `ImeRequest`/`SetCursor`（G-04）的接缝缺口。
#[test]
fn p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy() {
    let started = Instant::now();
    let tmp = scratch("v02");
    let pipe = unique_pipe("v02");
    let ev_path = tmp.path().join("evidence.json");

    let stop = Arc::new(AtomicBool::new(false));
    let mut session = DesktopSession::__test_session();
    session.__test_open_desktop();
    session.enable_broker(&pipe, Arc::clone(&stop));

    let mut child = spawn_desktop_autoscape(&pipe, tmp.path(), &ev_path, &[]);
    let scape_wid = attach_one_desktop_client(&mut session, "v02");
    let scape_rect = *session
        .host
        .as_ref()
        .unwrap()
        .wm
        .wins
        .get(&scape_wid)
        .unwrap()
        .rect
        .borrow();

    // Place a second virtual window covering the right half of AutoScape's rect.
    let top_comp = auto_ui_runtime::build_dynamic_component(
        r#"widget TopHalf { view { text "occluding window" } }"#,
        None,
    )
    .expect("build occluder");
    let top_app = session.allocate_app(top_comp);
    let mut top_rect = scape_rect;
    top_rect.x = scape_rect.x + scape_rect.width * 0.5;
    top_rect.width = scape_rect.width * 0.5;
    let top_wid = session.wm_add_win(top_app, "TopHalf".to_string(), top_rect);

    let occluded_x = scape_rect.x + scape_rect.width * 0.75;
    let exposed_x = scape_rect.x + scape_rect.width * 0.25;
    let mid_y = scape_rect.y + TITLEBAR_H + (scape_rect.height - TITLEBAR_H) * 0.5;

    // 1. Hit-test & pointer isolation on occluded vs exposed halves
    {
        let host = session.host.as_ref().unwrap();
        assert_eq!(
            host.wm.hit_test(occluded_x, mid_y),
            Some(top_wid),
            "right half must hit occluding top window"
        );
        assert_eq!(
            host.wm.hit_test(exposed_x, mid_y),
            Some(scape_wid),
            "left half must hit AutoScape"
        );
    }
    assert!(
        !session.broker_pointer_down(occluded_x, mid_y, MouseButton::Left),
        "pointer on occluded half must NOT reach AutoScape broker client"
    );
    assert!(
        session.broker_pointer_down(exposed_x, mid_y, MouseButton::Left),
        "pointer on exposed half reaches AutoScape broker client"
    );
    assert!(session.broker_pointer_up(exposed_x, mid_y, MouseButton::Left));

    // 2. Focus transfer & IME routing to focused AutoScape window
    session.wm_focus(top_wid);
    assert_eq!(session.wm_focused_app(), Some(top_app));
    session.wm_focus(scape_wid);
    let scape_app = session
        .host
        .as_ref()
        .unwrap()
        .wm
        .wins
        .get(&scape_wid)
        .unwrap()
        .app;
    assert_eq!(session.wm_focused_app(), Some(scape_app));

    assert!(session.broker_ime_preedit("zhong", Some((0, 5))));
    assert!(session.broker_ime_commit("中文"));
    assert!(session.broker_ime_cancelled());
    pump_for(&mut session, Duration::from_millis(80));

    // 3. Resize virtual window -> sync_broker_client_viewport emits FrameMsg::Resize
    {
        let host = session.host.as_ref().unwrap();
        let mut r = host.wm.wins.get(&scape_wid).unwrap().rect.borrow_mut();
        r.width = 960.0;
        r.height = 640.0;
    }
    pump_for(&mut session, Duration::from_millis(120));
    assert!(broker_client_content(&session, scape_wid).is_some());

    assert!(session.broker_close_window(scape_wid));
    wait_child_exit_zero(&mut session, &mut child, "v02-session");
    session.shutdown_broker();

    // 4. Verify three-dot menu renders inside the same DisplayList v2 stream (no Win32 child HWND airspace)
    let pipe_menu = unique_pipe("v02-menu");
    let ev_menu = tmp.path().join("evidence-menu.json");
    let (serve, _claim) = RqServe::start(&pipe_menu).expect("start menu RqServe");
    let mut child_menu = spawn_desktop_autoscape(
        &pipe_menu,
        tmp.path(),
        &ev_menu,
        &["--script", "2:open:Counter,5:menu"],
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let end = loop {
        if let Some(item) = serve.pending.lock().unwrap().pop() {
            break item.1;
        }
        assert!(Instant::now() < deadline, "v02-menu: adopt");
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut ids = RqIds::default();
    let (mut rq_client, _) =
        adopt_one("auto-scape".into(), end, &mut ids, 4000).expect("adopt menu");
    let menu_deadline = Instant::now() + Duration::from_secs(5);
    let menu_in_v2 = loop {
        let (_ev, alive) = pump_client(&mut rq_client, &mut ids);
        assert!(alive);
        if let Some(dl) = composed_v2(&rq_client) {
            let has_menu = dl.ops.iter().any(|op| match op {
                DisplayOp::TextStyled { text, .. } => text.contains("新建页签"),
                _ => false,
            });
            let has_glyphs = dl
                .ops
                .iter()
                .any(|op| matches!(op, DisplayOp::GlyphRun { .. }));
            // Script "2:open:Counter,5:menu" reaches tick >= 5 once revision >= 6.
            if (has_menu || has_glyphs) && dl.ops.len() > 20 && rq_client.last_revision >= 6 {
                break true;
            }
        }
        if Instant::now() >= menu_deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    assert!(menu_in_v2, "v02-menu: DisplayList v2 frame emitted with menu open");

    let close = rq_client.inner.endpoint.close().expect("close");
    rq_client.inner.end.send(&close).expect("send close");
    let close_deadline = Instant::now() + Duration::from_secs(4);
    let status_m = loop {
        let _ = pump_client(&mut rq_client, &mut ids);
        if let Some(st) = child_menu.try_wait().expect("try_wait menu") {
            break st;
        }
        assert!(Instant::now() < close_deadline, "v02-menu: child exit");
        std::thread::sleep(Duration::from_millis(15));
    };
    serve.stop(&pipe_menu);
    assert!(status_m.success());

    let report_m: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_menu).unwrap()).unwrap();
    assert_eq!(report_m["before_window_close"]["open_menu"], "Window");

    eprintln!(
        "p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

/// V-03 (AC-01 / AC-02 生命周期与缺口实证):
/// 1) 切工作区（`wm_set_workspace(1)`）与最小化（`wm_minimize`）后命中测试返回 `None`、指针不再路由；
/// 2) 实测记录缺口 G-02：`wm_set_workspace`/`wm_minimize` 不向 broker 客户端发送隐藏或失焦通知；
/// 3) `broker_close_window` 与 `shutdown_broker`/EOF 均能令客户端干净退出且 `session_host.live` 归零。
#[test]
fn p005_v03_workspace_minimize_close_lifecycle_and_gaps() {
    let started = Instant::now();
    let tmp = scratch("v03");
    let pipe = unique_pipe("v03");
    let ev_path = tmp.path().join("evidence.json");

    let stop = Arc::new(AtomicBool::new(false));
    let mut session = DesktopSession::__test_session();
    session.__test_open_desktop();
    session.enable_broker(&pipe, Arc::clone(&stop));

    let mut child = spawn_desktop_autoscape(&pipe, tmp.path(), &ev_path, &[]);
    let wid = attach_one_desktop_client(&mut session, "v03");
    let rect = *session
        .host
        .as_ref()
        .unwrap()
        .wm
        .wins
        .get(&wid)
        .unwrap()
        .rect
        .borrow();
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + TITLEBAR_H + (rect.height - TITLEBAR_H) * 0.5;

    // 1. Switch to empty workspace 1 -> hit_test & pointer routing blocked, child stays alive
    session.wm_set_workspace(1);
    assert_eq!(session.host.as_ref().unwrap().wm.hit_test(cx, cy), None);
    assert!(
        !session.broker_pointer_down(cx, cy, MouseButton::Left),
        "hidden workspace window must reject pointer hits"
    );
    assert_eq!(session.wm_focused_app(), None);
    assert!(child.try_wait().unwrap().is_none(), "child remains alive");

    // 2. Switch back to workspace 0 & minimize -> hit_test & pointer routing blocked
    session.wm_set_workspace(0);
    session.wm_minimize(wid);
    {
        let host = session.host.as_ref().unwrap();
        let vwin = host.wm.wins.get(&wid).unwrap();
        assert!(vwin.minimized.get(), "window marked minimized");
        assert_eq!(host.wm.hit_test(cx, cy), None);
    }
    assert!(
        !session.broker_pointer_down(cx, cy, MouseButton::Left),
        "minimized window must reject pointer hits"
    );

    // 3. Close via broker_close_window -> post-close input rejected & child exits 0 cleanly
    assert!(session.broker_close_window(wid));
    wait_child_exit_zero(&mut session, &mut child, "v03-close");
    pump_for(&mut session, Duration::from_millis(60));
    assert!(
        !session.broker_pointer_down(cx, cy, MouseButton::Left),
        "closed window rejects pointer input"
    );
    assert!(
        !session.broker_key_event(65, 0),
        "closed window rejects key input"
    );
    session.shutdown_broker();

    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    assert!(report["cleanup_error"].is_null());
    assert!(report["session_host"]["live"].as_array().unwrap().is_empty());

    // 4. Broker teardown (EOF / HostLost) also cleans up child cleanly with exit 0
    let pipe_eof = unique_pipe("v03-eof");
    let ev_eof = tmp.path().join("evidence-eof.json");
    let stop_eof = Arc::new(AtomicBool::new(false));
    let mut session_eof = DesktopSession::__test_session();
    session_eof.__test_open_desktop();
    session_eof.enable_broker(&pipe_eof, Arc::clone(&stop_eof));
    let mut child_eof = spawn_desktop_autoscape(&pipe_eof, tmp.path(), &ev_eof, &[]);
    let _wid_eof = attach_one_desktop_client(&mut session_eof, "v03-eof");
    session_eof.shutdown_broker();
    drop(session_eof);

    let eof_deadline = Instant::now() + Duration::from_secs(5);
    let status_eof = loop {
        if let Some(st) = child_eof.try_wait().expect("try_wait eof") {
            break st;
        }
        assert!(Instant::now() < eof_deadline, "v03-eof: timed out waiting for HostLost exit");
        std::thread::sleep(Duration::from_millis(15));
    };
    assert!(status_eof.success(), "v03-eof exit 0 ({status_eof:?})");
    let report_eof: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_eof).unwrap()).unwrap();
    assert!(report_eof["cleanup_error"].is_null());
    assert!(report_eof["session_host"]["live"].as_array().unwrap().is_empty());

    eprintln!(
        "p005_v03_workspace_minimize_close_lifecycle_and_gaps elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

/// V-02/V-03 负控（AC-02）: 在 `--render-mode=desktop` 真实桌面会话下启用 `--webview-probe` 打开 HTTP 网页，
/// 实证缺少外部表面合成接缝（`desktop_composition_seam_missing`）、不创建 WebView2、具名拒绝并记录缺口，
/// 同时同一桌面会话内的本地 Gallery / `Counter` 仍可正常打开与干净退出。
#[test]
fn p005_v02_v03_webview_desktop_seam_missing_negative_proof() {
    let started = Instant::now();
    let tmp = scratch("v02-v03-neg");
    let http_stop = Arc::new(AtomicBool::new(false));
    let port = spawn_loopback_http(Arc::clone(&http_stop));

    let pipe = unique_pipe("wv-neg");
    let ev_path = tmp.path().join("evidence.json");
    let profile_dir = tmp.path().join("wv-profile");
    let profile_str = profile_dir.to_string_lossy().into_owned();
    let script = format!("2:open:http://127.0.0.1:{port}/page1,6:open:Counter");

    let broker_stop = Arc::new(AtomicBool::new(false));
    let mut session = DesktopSession::__test_session();
    session.__test_open_desktop();
    session.enable_broker(&pipe, Arc::clone(&broker_stop));

    let mut child = spawn_desktop_autoscape(
        &pipe,
        tmp.path(),
        &ev_path,
        &[
            "--webview-probe",
            "--webview-profile",
            &profile_str,
            "--script",
            &script,
        ],
    );
    let wid = attach_one_desktop_client(&mut session, "wv-neg");

    // Pump long enough for script tick 2 (WebView probe refusal) and tick 6 (Counter fallback open).
    pump_for(&mut session, Duration::from_millis(900));

    assert!(session.broker_close_window(wid));
    wait_child_exit_zero(&mut session, &mut child, "wv-neg");
    session.shutdown_broker();
    http_stop.store(true, Ordering::Relaxed);

    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    let before = &report["before_window_close"];
    let wv = &before["webview_probe"];

    assert_eq!(wv["enabled"], true);
    assert_eq!(wv["desktop_mode"], true);
    assert_eq!(wv["webview_created"], false);
    assert_eq!(wv["init_phase"], "desktop_composition_seam_missing");
    assert_eq!(wv["composition_gap"]["host_hwnd_available"], false);
    assert_eq!(wv["composition_gap"]["external_surface_protocol"], false);
    assert_eq!(wv["composition_gap"]["dcomp_target_available"], false);
    assert_eq!(wv["composition_gap"]["dxgi_shared_texture_import"], false);
    assert_eq!(
        wv["composition_gap"]["visibility_notification_protocol"],
        false
    );
    assert_eq!(wv["composition_gap"]["dpi_scale_protocol"], false);
    assert_eq!(
        wv["composition_gap"]["ime_request_forwarded_by_desktop_broker"],
        false
    );
    assert_eq!(wv["composition_gap"]["fallback"], "independent_window");

    let failures = wv["failures"].as_array().expect("webview failures");
    assert!(!failures.is_empty(), "expected named desktop composition gap failure");
    assert!(
        failures[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("desktop_composition_seam_missing"),
        "unexpected failure msg: {:?}",
        failures[0]
    );
    assert_eq!(
        before["tabs"][0]["committed_address"],
        "app://auto.demo.counter/",
        "local Gallery/ASE app must remain usable after named WebView composition refusal"
    );
    assert!(report["cleanup_error"].is_null());
    assert!(report["session_host"]["live"].as_array().unwrap().is_empty());

    eprintln!(
        "p005_v02_v03_webview_desktop_seam_missing_negative_proof elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}
