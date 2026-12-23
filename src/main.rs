#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! AutoScape 原生浏览器应用：单真实宿主窗口
//! （标题 AutoScape）承载七区 + guest AutoFrame。应用身份走冻结登记表
//! （`app://auto.demo.counter/` / `app://auto.demo.clock/` /
//! `app://auto.gallery/`）；收藏/配置落宿主用户配置目录（`--config-home`
//! 或 env `AUTOSCAPE_HOME` 可隔离）。外壳脚本（tick:动作）与窗口按钮/
//! 地址栏/菜单同一 on 消息边界；证据 JSON 收口后自动退出（窗口单例纪律）。
//!
//! 用法：auto-scape.exe [--evidence <out.json>]
//!   [--config-home <dir>] [--fixture-root <dir>]
//!   [--todo-project <013 根> --todo-code-root <目录> [--todo-data <既存绝对目录>]]
//!   [--hold-ms 8000] [--min-frames 8] [--await-window-close]
//!   [--script "2:open:app://auto.demo.counter/,5:click:2,9:open:Clock,13:back,
//!              17:forward,21:favadd,25:stop"]
//!   （脚本语法 tick:动作[:arg]；动作 open:<地址或应用名>/back/forward/
//!   refresh/stop/newtab/selecttab:<页签序>/closetab:<页签序>/click:<按钮序>
//!   /favadd/favdel:<收藏序>/bar/panel/hoverin:<地址>/hoverout。
//!   click 的 target=guest 声明序（Counter：0=-、1=Reset、2=+）。
//!   PLAN-1128 追加：filter:<关键词>（目录筛选）、tutorial:<身份>（教程预览）、
//!   source:<身份>:<序号>（只读源码预览）、closepreview、press:<消息>:<序号>
//!   （包视图激活，如 AddTodo）、type:<消息>:<序号>:<文本>（包视图文本输入，
//!   如 SetInput）。todo 身份 = `auto.demo.todo`。预览/目录零 guest。）
//!   窄窗基线：env `AUTO_VM_WINDOW=520x700`（常用档为默认 1280x800）。
//!   --prep-only：预构建 ui980 provider 后即退出（排窗前准备，不开窗）。
//!   --exit-on-script：脚本收口后经窗口主线程执行 close_all（真实资源终态），
//!   写终态证据再退出（真窗档用；不依赖外部关窗）。

use auto_scape::auto_shell::{
    auto_shell_evidence, install_auto_shell, AutoShellRuntime, AutoscapeAutoWindow, ShellKind,
};
use auto_scape::browser_shell::{
    autoscape_config_root, install_shell_host, resolve_fixture_root, with_shell_host,
    AutoscapeHost, AutoscapeWindow, ShellAction, AUTOSCAPE_FRAMES,
};
use auto_ui_runtime::ui::desktop_protocol::{
    client_entry::{run_native_client, ClientOpts, ClientTarget},
    message::FrameMode,
    rqhost::vm_window_size,
};
use auto_ui_runtime::ui::{style::theme, system_theme};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[cfg(windows)]
fn attach_parent_console_if_cli() {
    let wants_console = std::env::args().skip(1).any(|arg| {
        let flag = arg.split_once('=').map_or(arg.as_str(), |(f, _)| f);
        matches!(
            flag,
            "--help"
                | "-h"
                | "--version"
                | "-V"
                | "--mcp-port"
                | "--remote-debugging-port"
                | "--prep-only"
                | "--evidence"
        )
    });
    if wants_console {
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    #[cfg(windows)]
    attach_parent_console_if_cli();
    if std::env::args().skip(1).any(|arg| arg == "--ape-ext-host") {
        if let Err(err) = auto_scape::ape_ext_host::run_ape_ext_host_stdio() {
            eprintln!("auto-scape --ape-ext-host: {err}");
            std::process::exit(1);
        }
        return;
    }
    auto_host_runtime::runtime_globals::set_ui_host_install_hook(
        auto_ui_runtime::install_ui_host_capabilities,
    );
    auto_ui_runtime::install_ui_host_capabilities();
    // A packaged build carries its resources beside the executable.
    let resources = auto_scape::install_layout::install();
    let mut evidence_path: Option<PathBuf> = None;
    let mut config_home: Option<PathBuf> = None;
    let mut fixture_root: Option<PathBuf> = None;
    let mut autoweb_root_ca: Option<Vec<u8>> = None;
    let mut webview_probe = false;
    let mut webview_profile: Option<PathBuf> = None;
    let mut webview_runtime_dir: Option<PathBuf> = None;
    let mut webview_spki_pin: Option<String> = None;
    let mut hold_ms: u64 = 8000;
    let mut min_frames: usize = 8;
    let mut script_spec: Option<String> = None;
    let mut await_window_close = false;
    let mut todo_project: Option<PathBuf> = None;
    let mut todo_code_root: Option<PathBuf> = None;
    let mut todo_data: Option<PathBuf> = None;
    let mut exit_on_script = false;
    let mut desktop = false;
    let mut desktop_endpoint = None;
    let mut shell_kind = ShellKind::Auto;
    let mut headless = false;
    let mut headless_viewport = auto_scape::headless::HeadlessViewport::default();
    let mut resource_block = auto_scape::headless::ResourceBlockPolicy::default();
    let mut remote_debugging_port: Option<u16> = None;
    let mut adp_stdio = false;
    let mut mcp_stdio = false;
    let mut mcp_port: Option<u16> = None;
    let mut startup_url: Option<String> = None;
    let mut in_private = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let (flag, attached) = a
            .split_once('=')
            .map_or((a.as_str(), None), |(flag, value)| (flag, Some(value)));
        match flag {
            "--help" | "-h" => {
                println!(
                    "{}\n\
                     Usage: auto-scape [--config-home <dir>] [--todo-data <dir>]\n\
                     The Gallery opens with Counter, Clock and Todo. Todo starts in memory unless a data root is supplied.\n\
                     Development options: --fixture-root, --todo-project, --todo-code-root, --evidence and --script.",
                    auto_scape::install_layout::version_text()
                );
                return;
            }
            "--version" | "-V" => {
                println!("{}", auto_scape::install_layout::version_text());
                return;
            }
            "--config-home" => config_home = args.next().map(PathBuf::from),
            "--fixture-root" => fixture_root = args.next().map(PathBuf::from),
            // PLAN-1128：原 Gallery 013 登记（轻量；运行闭包延至首次打开）。
            "--todo-project" => todo_project = args.next().map(PathBuf::from),
            "--todo-code-root" => todo_code_root = args.next().map(PathBuf::from),
            "--todo-data" => todo_data = args.next().map(PathBuf::from),
            // PLAN-1119：网络导航附加信任根（真窗档 e2e 注入测试 CA；
            // 信任仅作用于 AutoWeb 导航客户端，不碰 OS 信任库）。
            "--autoweb-root-ca" => {
                let pem_path = args
                    .next()
                    .map(PathBuf::from)
                    .expect("--autoweb-root-ca <pem>");
                autoweb_root_ca = Some(std::fs::read(&pem_path).unwrap_or_else(|e| {
                    eprintln!("auto-scape: read {}: {e}", pem_path.display());
                    std::process::exit(2);
                }));
            }
            // PLAN-004：Windows 系统 WebView2 探针选项（缺省关闭，不改默认启动路径）。
            "--webview-probe" => webview_probe = true,
            "--webview-profile" => webview_profile = args.next().map(PathBuf::from),
            "--webview-runtime-dir" => webview_runtime_dir = args.next().map(PathBuf::from),
            "--webview-spki-pin" => webview_spki_pin = args.next(),
            "--evidence" => evidence_path = args.next().map(PathBuf::from),
            "--hold-ms" => hold_ms = args.next().and_then(|v| v.parse().ok()).unwrap_or(8000),
            "--min-frames" => min_frames = args.next().and_then(|v| v.parse().ok()).unwrap_or(8),
            "--script" => script_spec = args.next(),
            "--await-window-close" => await_window_close = true,
            "--exit-on-script" => exit_on_script = true,
            "--render-mode" => {
                match attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .as_deref()
                {
                    Some("desktop") => desktop = true,
                    Some("independent") => desktop = false,
                    _ => invalid_launch("--render-mode expects independent or desktop"),
                }
            }
            "--desktop-endpoint" => {
                desktop_endpoint = attached.map(str::to_owned).or_else(|| args.next());
            }
            "--shell" => {
                match attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .as_deref()
                {
                    Some("auto") => shell_kind = ShellKind::Auto,
                    Some("rust") => shell_kind = ShellKind::Rust,
                    _ => invalid_launch("--shell expects auto or rust"),
                }
            }
            "--headless" => headless = true,
            "--adp-stdio" => {
                adp_stdio = true;
                headless = true;
            }
            "--mcp-stdio" => {
                mcp_stdio = true;
                headless = true;
            }
            "--mcp-port" => {
                let port_s = attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .unwrap_or_else(|| invalid_launch("--mcp-port expects <port>"));
                let port: u16 = port_s
                    .parse()
                    .unwrap_or_else(|_| invalid_launch("--mcp-port expects valid u16"));
                mcp_port = Some(port);
                headless = true;
            }
            "--viewport" => {
                let spec = attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .unwrap_or_else(|| invalid_launch("--viewport expects <W>x<H>[@<scale>]"));
                headless_viewport = auto_scape::headless::HeadlessViewport::parse(&spec)
                    .unwrap_or_else(|e| invalid_launch(&e));
            }
            "--block-resources" => {
                let csv = attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .unwrap_or_else(|| invalid_launch("--block-resources expects csv list"));
                resource_block = auto_scape::headless::ResourceBlockPolicy::from_cli_csv(&csv)
                    .unwrap_or_else(|e| invalid_launch(&e));
            }
            "--remote-debugging-port" => {
                let port_s = attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .unwrap_or_else(|| invalid_launch("--remote-debugging-port expects <port>"));
                let port: u16 = port_s
                    .parse()
                    .unwrap_or_else(|_| invalid_launch("--remote-debugging-port expects valid u16"));
                remote_debugging_port = Some(port);
            }
            // The AutoOS launcher sends both its current and compatibility flags.
            "--autodesk-incubate" => {}
            "--app386" | "--autodesk-broker" | "--autodesk-render" if attached.is_some() => {}
            "--startup-url" => {
                startup_url = attached.map(str::to_owned).or_else(|| args.next());
            }
            "--inprivate" => in_private = true,
            "--new-window" => {}
            "--prep-only" => {
                auto_ui_runtime::ui::ace_node_desktop::ensure_ui980_provider()
                    .expect("ui980 provider prep");
                return;
            }
            other
                if startup_url.is_none()
                    && (other.starts_with("http://")
                        || other.starts_with("https://")
                        || other.starts_with("app://")
                        || other.starts_with("add://")) =>
            {
                startup_url = Some(other.to_string());
            }
            other => {
                eprintln!("auto-scape: unknown arg `{other}`");
                std::process::exit(2);
            }
        }
    }
    let desktop_endpoint = match (desktop, desktop_endpoint) {
        (true, Some(endpoint)) if !endpoint.trim().is_empty() => Some(endpoint),
        (true, _) => invalid_launch("desktop mode requires --desktop-endpoint"),
        (false, Some(_)) => invalid_launch("--desktop-endpoint requires desktop mode"),
        (false, None) => match std::env::var("AUTO_OS_RQ_ENDPOINT") {
            Ok(env_endpoint) if !env_endpoint.trim().is_empty() => {
                desktop = true;
                Some(env_endpoint)
            }
            _ => None,
        },
    };
    if desktop && exit_on_script {
        invalid_launch("desktop mode closes through the AutoOS window lifecycle");
    }
    if webview_spki_pin.is_some() && !webview_probe {
        invalid_launch("--webview-spki-pin requires --webview-probe");
    }
    if exit_on_script && (script_spec.is_none() || evidence_path.is_none() || await_window_close) {
        eprintln!("auto-scape: --exit-on-script requires --script and --evidence without --await-window-close");
        std::process::exit(2);
    }

    let dark = match std::env::var("AUTO_UI_THEME").as_deref() {
        Ok("dark") => true,
        Ok("light") => false,
        _ => system_theme::system_prefers_dark().unwrap_or_else(theme::dark_mode),
    };
    theme::set_dark_mode(dark);

    let in_private_temp_dir = in_private.then(|| {
        std::env::temp_dir().join(format!("autoscape-inprivate-{}", std::process::id()))
    });
    let config_root = if let Some(ref tmp) = in_private_temp_dir {
        let _ = std::fs::create_dir_all(tmp);
        tmp.clone()
    } else {
        config_home
            .or_else(autoscape_config_root)
            .unwrap_or_else(|| {
                eprintln!("auto-scape: cannot locate the profile. Set --config-home <dir>.");
                std::process::exit(2);
            })
    };
    let fixture_root = auto_scape::install_layout::resolve_fixture_root_precedence(
        fixture_root,
        std::env::var("ASE_M0_TEXT_ROOT").ok(),
        resources.as_deref(),
    )
        .or_else(resolve_fixture_root)
        .unwrap_or_else(|| {
            eprintln!("auto-scape: cannot locate the Gallery samples. Set --fixture-root <dir>.");
            std::process::exit(2);
        });
    let mut host = AutoscapeHost::with_roots(fixture_root, config_root.clone())
        .with_in_private(in_private);
    if std::env::var("AUTO_UI_THEME").is_err() {
        let dark_from_settings = match host.settings().theme {
            auto_scape::settings_store::ThemeMode::Dark => true,
            auto_scape::settings_store::ThemeMode::Light => false,
            auto_scape::settings_store::ThemeMode::System => {
                system_theme::system_prefers_dark().unwrap_or_else(theme::dark_mode)
            }
        };
        theme::set_dark_mode(dark_from_settings);
    }
    if let Some(pem) = autoweb_root_ca {
        let mut options = auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions::default();
        options.extra_root_pem = Some(pem);
        host = host.with_autoweb_options(options);
    }
    #[cfg(windows)]
    if !headless {
        let profile_dir = webview_profile.unwrap_or_else(|| config_root.join("webview2-profile"));
        let proxy_args = host.proxy_manager().webview2_proxy_args();
        host = host.with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: desktop,
            probe_mode: webview_probe,
            profile_dir,
            runtime_dir: webview_runtime_dir,
            spki_pin: if webview_probe { webview_spki_pin } else { None },
            proxy_args,
        });
        if desktop {
            let (w, h) = vm_window_size();
            host.on_desktop_viewport_size(w, h);
        }
    }
    let todo_project = todo_project.unwrap_or_else(|| {
        resources
            .as_deref()
            .map(auto_scape::install_layout::todo_project)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../auto-ui/examples/ui/013-todo"))
    });
    let todo_code_root = todo_code_root.unwrap_or_else(|| config_root.join("cache/todo-code"));
    host = host
        .with_todo_project(todo_project, todo_code_root, todo_data)
        .unwrap_or_else(|error| {
            eprintln!("auto-scape: {error}");
            std::process::exit(2);
        });
    if let Some(spec) = &script_spec {
        host.install_script(parse_script(spec));
    }
    host = host.with_headless(headless);
    host.set_viewport(headless_viewport);
    host.set_resource_block(resource_block);
    if let Some(url) = startup_url.as_deref() {
        if let Err(err) = host.navigate(url) {
            eprintln!("auto-scape: startup-url `{url}` refused: {err}");
        }
    }

    if adp_stdio {
        let mut pool = auto_scape::headless::HeadlessContextPool::from_default_host(host);
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        if let Err(err) = auto_scape::adp_gateway::run_adp_stdio(
            &mut pool,
            stdin.lock(),
            stdout.lock(),
        ) {
            eprintln!("auto-scape --adp-stdio: {err}");
            std::process::exit(1);
        }
        pool.shutdown_all();
        return;
    }

    if mcp_stdio {
        let pool = auto_scape::headless::HeadlessContextPool::from_default_host(host);
        let mut session = auto_scape::mcp_server::McpSession::new(pool);
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        if let Err(err) =
            auto_scape::mcp_server::run_mcp_stdio(&mut session, stdin.lock(), stdout.lock())
        {
            eprintln!("auto-scape --mcp-stdio: {err}");
            std::process::exit(1);
        }
        session.pool.shutdown_all();
        return;
    }

    if let Some(port) = mcp_port {
        let pool = auto_scape::headless::HeadlessContextPool::from_default_host(host);
        let session = std::sync::Arc::new(std::sync::Mutex::new(
            auto_scape::mcp_server::McpSession::new(pool),
        ));
        let mut srv = auto_scape::mcp_server::McpHttpServer::start(port, std::sync::Arc::clone(&session))
            .unwrap_or_else(|e| {
                eprintln!("auto-scape: failed to start MCP HTTP server on 127.0.0.1:{port}: {e}");
                std::process::exit(4);
            });
        println!("MCP_HTTP={}", srv.http_url());
        println!("MCP_SSE={}", srv.sse_url());
        while !srv.should_stop() {
            std::thread::sleep(Duration::from_millis(50));
        }
        srv.shutdown();
        session.lock().unwrap().pool.shutdown_all();
        return;
    }

    if headless {
        let has_script = script_spec.is_some();
        let pool = std::sync::Arc::new(std::sync::Mutex::new(
            auto_scape::headless::HeadlessContextPool::from_default_host(host),
        ));
        let mut gateway = remote_debugging_port.map(|port| {
            let gw = auto_scape::adp_gateway::AdpGatewayServer::start(port, std::sync::Arc::clone(&pool))
                .unwrap_or_else(|e| {
                    eprintln!("auto-scape: failed to start ADP gateway on 127.0.0.1:{port}: {e}");
                    std::process::exit(4);
                });
            println!("ADP_HTTP={}", gw.http_url());
            println!("ADP_WS={}", gw.ws_url());
            gw
        });
        if has_script {
            let deadline = Instant::now() + Duration::from_millis(hold_ms.max(1000));
            loop {
                let done = {
                    let mut guard = pool.lock().unwrap();
                    guard
                        .with_context_mut("default", |ctx| {
                            ctx.host.poll_ape_updates();
                            let _ = ctx.host.step();
                            ctx.host.script_done()
                        })
                        .unwrap_or(true)
                };
                if done || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            let (mut ev, script_completed) = {
                let mut guard = pool.lock().unwrap();
                guard
                    .with_context_mut("default", |ctx| {
                        (ctx.host.evidence(), ctx.host.script_done())
                    })
                    .unwrap_or_else(|_| (serde_json::json!({}), false))
            };
            ev["headless"] = serde_json::json!(true);
            ev["script_completed"] = serde_json::json!(script_completed);
            ev["viewport"] = serde_json::json!(headless_viewport);
            if let Some(gw) = gateway.as_mut() {
                ev["adp_http"] = serde_json::json!(gw.http_url());
                ev["adp_ws"] = serde_json::json!(gw.ws_url());
                gw.shutdown();
            }
            if let Some(path) = evidence_path {
                write_evidence(&path, &ev);
            }
            pool.lock().unwrap().shutdown_all();
            std::process::exit(if script_completed { 0 } else { 9 });
        }
        if let Some(mut gw) = gateway {
            while !gw.should_stop() {
                std::thread::sleep(Duration::from_millis(50));
            }
            gw.shutdown();
        }
        pool.lock().unwrap().shutdown_all();
        return;
    }

    let app = app_identity(&resources);
    let app_for_observer = app.clone();
    if shell_kind == ShellKind::Auto {
        let narrow = theme::window_width() < auto_scape::browser_shell::NARROW_WINDOW_PX;
        let runtime = AutoShellRuntime::from_host(&host, narrow).unwrap_or_else(|error| {
            eprintln!("auto-scape: failed to initialize .at shell: {error}");
            std::process::exit(3);
        });
        install_auto_shell(runtime);
    }
    install_shell_host(host);
    // The download service front end starts with the application, not with the
    // first page: its task list is there before any page is open.
    auto_scape::downloads::platform::start();

    if exit_on_script {
        let observer_path = evidence_path
            .clone()
            .expect("script evidence path was validated");
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(hold_ms.max(1000));
            let script_completed = loop {
                let settled = with_shell_host(|h| h.script_done()).unwrap_or(false);
                let frames = AUTOSCAPE_FRAMES.load(Ordering::Relaxed);
                if settled && frames >= min_frames {
                    break true;
                }
                if Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(40));
            };
            let before = with_shell_host(|h| h.evidence())
                .unwrap_or_else(|| serde_json::json!({"error": "autoscape host gone"}));
            let auto_shell_ev = (shell_kind == ShellKind::Auto).then(auto_shell_evidence);
            // The event loop owns shutdown and the observer only requests it.
            with_shell_host(|host| host.request_shutdown());
            let cleanup_deadline = Instant::now() + Duration::from_secs(15);
            while !with_shell_host(|host| host.shutdown_done()).unwrap_or(true)
                && Instant::now() < cleanup_deadline
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            let (mut json, cleanup) =
                with_shell_host(|host| (host.evidence(), host.shutdown_result().cloned()))
                    .unwrap_or_else(|| (serde_json::json!({}), None));
            json["before_window_close"] = before;
            json["shell_kind"] = serde_json::json!(match shell_kind {
                ShellKind::Auto => "auto",
                ShellKind::Rust => "rust",
            });
            json["app"] = app_for_observer.clone();
            if let Some(ev) = auto_shell_ev {
                json["auto_shell"] = ev;
            }
            json["script_completed"] = serde_json::json!(script_completed);
            json["shutdown"] = serde_json::json!({
                "done": cleanup.is_some(),
                "cleanup_error": cleanup.as_ref().and_then(|result| result.as_ref().err()),
            });
            json["frames_rendered"] = serde_json::json!(AUTOSCAPE_FRAMES.load(Ordering::Relaxed));
            write_evidence(&observer_path, &json);
            std::process::exit(if !matches!(cleanup, Some(Ok(()))) {
                8
            } else if !script_completed {
                9
            } else {
                0
            });
        });
    }

    let window_result = match (shell_kind, desktop_endpoint) {
        (ShellKind::Auto, Some(endpoint)) => {
            let (width, height) = vm_window_size();
            let adopt_name = std::env::var("AUTO_OS_RQ_ROUTE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "auto-scape".to_string());
            let hello_app_name = std::env::var("AUTO_OS_RQ_APP")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "auto-scape".to_string());
            auto_scape::app_link::mark_desktop();
            run_native_client(
                AutoscapeAutoWindow::default(),
                ClientOpts {
                    app_name: hello_app_name,
                    title: "AutoScape".into(),
                    width,
                    height,
                    frame_mode: FrameMode::Commands,
                    auto_downgraded: false,
                    remote: true,
                },
                ClientTarget::Desktop {
                    endpoint,
                    app_name: adopt_name,
                },
            )
        }
        (ShellKind::Auto, None) => {
            auto_ui_runtime::ui::iced::run_app_with_title::<AutoscapeAutoWindow>(Some("AutoScape"))
                .map_err(|error| format!("{error:?}"))
        }
        (ShellKind::Rust, Some(endpoint)) => {
            let (width, height) = vm_window_size();
            let adopt_name = std::env::var("AUTO_OS_RQ_ROUTE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "auto-scape".to_string());
            let hello_app_name = std::env::var("AUTO_OS_RQ_APP")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "auto-scape".to_string());
            run_native_client(
                AutoscapeWindow::default(),
                ClientOpts {
                    app_name: hello_app_name,
                    title: "AutoScape".into(),
                    width,
                    height,
                    frame_mode: FrameMode::Commands,
                    auto_downgraded: false,
                    remote: true,
                },
                ClientTarget::Desktop {
                    endpoint,
                    app_name: adopt_name,
                },
            )
        }
        (ShellKind::Rust, None) => {
            auto_ui_runtime::ui::iced::run_app_with_title::<AutoscapeWindow>(Some("AutoScape"))
                .map_err(|error| format!("{error:?}"))
        }
    };

    let outcome = with_shell_host(|h| {
        let before = h.evidence();
        let cleanup = h.close_all();
        (before, h.evidence(), cleanup)
    });
    let (before, mut json, cleanup) = outcome.expect("AutoScape host available at window shutdown");
    json["before_window_close"] = before;
    json["shell_kind"] = serde_json::json!(match shell_kind {
        ShellKind::Auto => "auto",
        ShellKind::Rust => "rust",
    });
    json["app"] = app;
    if shell_kind == ShellKind::Auto {
        json["auto_shell"] = auto_shell_evidence();
    }
    json["frames_rendered"] = serde_json::json!(AUTOSCAPE_FRAMES.load(Ordering::Relaxed));
    json["cleanup_error"] = serde_json::json!(cleanup.as_ref().err());
    if let Some(path) = evidence_path {
        write_evidence(&path, &json);
    }
    if let Some(ref tmp) = in_private_temp_dir {
        let _ = std::fs::remove_dir_all(tmp);
    }
    if cleanup.is_err() {
        std::process::exit(8);
    }
    if let Err(error) = window_result {
        eprintln!("auto-scape: window run failed: {error}");
        std::process::exit(7);
    }
}

/// Which build ran, and whether it found its resources beside the executable.
fn app_identity(resources: &Option<PathBuf>) -> serde_json::Value {
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "source_rev": auto_scape::install_layout::SOURCE_REV,
        "resources": resources.as_ref().map(|p| p.to_string_lossy().into_owned()),
    })
}

fn invalid_launch(error: &str) -> ! {
    eprintln!("auto-scape: {error}");
    std::process::exit(2);
}

fn write_evidence(path: &std::path::Path, json: &serde_json::Value) {
    let bytes = serde_json::to_vec_pretty(json).expect("serialize AutoScape evidence");
    if let Err(error) = std::fs::write(path, bytes) {
        eprintln!("auto-scape: cannot write {}: {error}", path.display());
        std::process::exit(10);
    }
}

fn parse_script(spec: &str) -> Vec<(usize, ShellAction)> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut fields = part.split(':');
        let Some(tick) = fields.next().and_then(|t| t.parse::<usize>().ok()) else {
            eprintln!("auto-scape: bad script entry `{part}`");
            std::process::exit(2);
        };
        let action = fields.next().unwrap_or("");
        let rest: Vec<&str> = fields.collect();
        let step = match action {
            "open" => {
                if rest.is_empty() {
                    eprintln!("auto-scape: open needs an address: {part}");
                    std::process::exit(2);
                }
                // 地址可含 ":"（app://…）——按原样重组。
                ShellAction::Navigate(rest.join(":"))
            }
            "back" => ShellAction::Back,
            "forward" => ShellAction::Forward,
            "refresh" => ShellAction::Refresh,
            "stop" => ShellAction::Stop,
            "newtab" => ShellAction::NewTab,
            "selecttab" | "closetab" | "click" | "favdel" => {
                let Some(value) = rest.first().and_then(|v| v.parse::<usize>().ok()) else {
                    eprintln!("auto-scape: {action} needs a number: {part}");
                    std::process::exit(2);
                };
                match action {
                    "selecttab" => ShellAction::SelectTab(value),
                    "closetab" => ShellAction::CloseTab(value),
                    "click" => ShellAction::Click(value),
                    _ => ShellAction::FavoriteDelete(value),
                }
            }
            "favadd" => ShellAction::FavoriteAdd,
            "favopen" => {
                let Some(index) = rest.first().and_then(|v| v.parse::<usize>().ok()) else {
                    eprintln!("auto-scape: favopen needs a bookmark index: {part}");
                    std::process::exit(2);
                };
                ShellAction::FavoriteOpen(index)
            }
            "bar" => ShellAction::ToggleBar,
            "panel" => ShellAction::TogglePanel,
            "hoverin" => {
                if rest.is_empty() {
                    eprintln!("auto-scape: hoverin needs an address: {part}");
                    std::process::exit(2);
                }
                ShellAction::HoverIn(rest.join(":"))
            }
            "hoverout" => ShellAction::HoverOut,
            // PLAN-1128：目录筛选 / 教程与只读源码预览 / 包视图输入。
            "filter" => ShellAction::CatalogFilter(rest.join(":")),
            "tutorial" => ShellAction::PreviewTutorial(rest.join(":")),
            "source" => {
                let Some(identity) = rest.first() else {
                    eprintln!("auto-scape: source needs <identity>:<index>: {part}");
                    std::process::exit(2);
                };
                let Some(index) = rest.get(1).and_then(|v| v.parse::<usize>().ok()) else {
                    eprintln!("auto-scape: source needs a source index: {part}");
                    std::process::exit(2);
                };
                ShellAction::PreviewSource((*identity).to_string(), index)
            }
            "closepreview" => ShellAction::ClosePreview,
            "baropen" => ShellAction::BarOpen(rest.join(":")),
            "press" | "type" => {
                let Some(message) = rest.first() else {
                    eprintln!("auto-scape: {action} needs a package message: {part}");
                    std::process::exit(2);
                };
                let Some(occurrence) = rest.get(1).and_then(|v| v.parse::<usize>().ok()) else {
                    eprintln!("auto-scape: {action} needs a zero-based occurrence: {part}");
                    std::process::exit(2);
                };
                let text = (action == "type").then(|| rest[2..].join(":"));
                ShellAction::PackageInput {
                    message: (*message).to_string(),
                    occurrence,
                    text,
                }
            }
            "wvwait" => ShellAction::WebViewWait(if rest.is_empty() {
                "*".to_string()
            } else {
                rest.join(":")
            }),
            "wvwaiterr" => ShellAction::WebViewWaitErr(if rest.is_empty() {
                "*".to_string()
            } else {
                rest.join(":")
            }),
            "wvwaiteval" => {
                let Some(key) = rest.first() else {
                    eprintln!("auto-scape: wvwaiteval needs a key: {part}");
                    std::process::exit(2);
                };
                ShellAction::WebViewWaitEval((*key).to_string())
            }
            "wveval" => {
                let Some(key) = rest.first() else {
                    eprintln!("auto-scape: wveval needs <key>:<preset_or_js>: {part}");
                    std::process::exit(2);
                };
                if rest.len() < 2 {
                    eprintln!("auto-scape: wveval needs <key>:<preset_or_js>: {part}");
                    std::process::exit(2);
                }
                ShellAction::WebViewEval {
                    key: (*key).to_string(),
                    script: rest[1..].join(":"),
                }
            }
            "wvclick" => {
                if rest.is_empty() {
                    eprintln!("auto-scape: wvclick needs <css selector>: {part}");
                    std::process::exit(2);
                }
                ShellAction::WebViewClick(rest.join(":"))
            }
            "dlpanel" => ShellAction::DownloadsPanel(match rest.first().copied() {
                Some("open") => true,
                Some("close") => false,
                _ => {
                    eprintln!("auto-scape: dlpanel needs open|close: {part}");
                    std::process::exit(2);
                }
            }),
            "dlctl" => match (rest.first().copied(), rest.get(1).copied()) {
                (Some("last"), Some(action @ ("pause" | "resume" | "cancel"))) => {
                    ShellAction::DownloadControlLast(action.to_owned())
                }
                (Some(index), Some(action @ ("pause" | "resume" | "cancel"))) => match index.parse::<usize>() {
                    Ok(index) => ShellAction::DownloadControl { index, action: action.to_owned() },
                    Err(_) => {
                        eprintln!("auto-scape: dlctl needs <row>|last pause|resume|cancel: {part}");
                        std::process::exit(2);
                    }
                },
                _ => {
                    eprintln!("auto-scape: dlctl needs <row> pause|resume|cancel: {part}");
                    std::process::exit(2);
                }
            },
            "dlcenter" => ShellAction::DownloadCenter,
            "dlstate" => ShellAction::DownloadState(rest.join(":")),
            "dlpopupwait" => match rest.first().copied() {
                Some(what @ ("visible" | "center" | "pause" | "resume" | "cancel")) => {
                    ShellAction::DownloadPopupWait(what.to_owned())
                }
                _ => {
                    eprintln!("auto-scape: dlpopupwait needs visible|center|pause|resume|cancel: {part}");
                    std::process::exit(2);
                }
            },
            "dlpopup" => match rest.first().copied() {
                Some(what @ ("center" | "pause" | "resume" | "cancel")) => {
                    ShellAction::DownloadPopupClick(what.to_owned())
                }
                _ => {
                    eprintln!("auto-scape: dlpopup needs center|pause|resume|cancel: {part}");
                    std::process::exit(2);
                }
            },
            "browsing" => {
                let sub = rest.first().copied().unwrap_or("");
                match sub {
                    "open" => ShellAction::BrowsingOpen,
                    "wait-report" => ShellAction::BrowsingWaitReport,
                    "cancel" => ShellAction::BrowsingCancel,
                    kind @ ("cookies" | "storage" | "cache") => ShellAction::BrowsingClear(kind.to_owned()),
                    _ => {
                        eprintln!("auto-scape: browsing needs open|cookies|storage|cache|cancel|wait-report: {part}");
                        std::process::exit(2);
                    }
                }
            }
            "dlwait" => {
                let spec = rest.join(":");
                let (step, size) = match spec.split_once(':') {
                    Some((step, size)) => (step.to_owned(), size.parse::<u64>().ok()),
                    None => (spec, None),
                };
                ShellAction::DownloadWait { step, size }
            }
            "focusaddr" => ShellAction::FocusAddressBar,
            "focusweb" => ShellAction::FocusWebView,
            "menu" => ShellAction::ToggleWindowMenu,
            "restoresession" => ShellAction::RestoreSession,
            "dismissrecovery" => ShellAction::DismissSessionRecovery,
            "retry" => ShellAction::RetryFailed,
            "wvcrash" => match rest.first().copied() {
                Some("renderer") => ShellAction::WebViewCrashRenderer,
                Some("gpu") => ShellAction::WebViewCrashGpu,
                Some("browser") => ShellAction::WebViewCrashBrowser,
                _ => {
                    eprintln!("auto-scape: wvcrash needs `renderer`, `gpu` or `browser`: {part}");
                    std::process::exit(2);
                }
            },
            "reopentab" => ShellAction::ReopenClosedTab,
            "find" => ShellAction::FindOpen(rest.join(":")),
            "findnext" => ShellAction::FindNext,
            "findprev" => ShellAction::FindPrev,
            "findclose" => ShellAction::FindClose,
            "zoomin" => ShellAction::ZoomIn,
            "zoomout" => ShellAction::ZoomOut,
            "zoomreset" => ShellAction::ZoomReset,
            "devtools" => ShellAction::OpenDevTools,
            "proxyopen" => ShellAction::OpenProxyPanel,
            "extopen" => ShellAction::OpenExtensionsPanel,
            "pintab" => ShellAction::PinActiveTab,
            "mutetab" => ShellAction::MuteActiveTab,
            "readermode" => ShellAction::EnterReaderMode,
            "exportpage" => ShellAction::ExportPage(rest.join(":")),
            "exportbm" => ShellAction::ExportBookmarksHtml(rest.join(":")),
            "resize" => {
                let dims = rest.join(":");
                let Some((w, h)) = dims.split_once('x') else {
                    eprintln!("auto-scape: resize needs <w>x<h>: {part}");
                    std::process::exit(2);
                };
                let (Ok(width), Ok(height)) = (w.trim().parse::<i32>(), h.trim().parse::<i32>())
                else {
                    eprintln!("auto-scape: invalid resize dimensions: {part}");
                    std::process::exit(2);
                };
                ShellAction::ResizeWindow { width, height }
            }
            other => {
                eprintln!("auto-scape: unknown script action `{other}`");
                std::process::exit(2);
            }
        };
        out.push((tick, step));
    }
    out
}
