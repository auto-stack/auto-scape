#![cfg(windows)]

use auto_scape::browser_shell::{
    install_shell_host, resolve_fixture_root, AutoscapeHost, AutoscapeWindow, SHELL_TICK_FAST_MS,
    SHELL_TICK_IDLE_MS,
};
use auto_ui_runtime::ui::Component;

#[test]
fn rust_window_tick_interval_follows_host_idle_and_busy_state() {
    let fixture_root = resolve_fixture_root().expect("fixture root");
    let tmp = tempfile::tempdir().unwrap();
    let host = AutoscapeHost::with_roots(fixture_root, tmp.path().join("cfg"));
    install_shell_host(host);

    let window = AutoscapeWindow;
    assert_eq!(
        window.tick_interval_ms(),
        Some(SHELL_TICK_IDLE_MS),
        "idle Rust-shell window must use idle tick interval instead of fixed 20ms"
    );

    let mut busy_host = AutoscapeHost::with_roots(
        resolve_fixture_root().expect("fixture root"),
        tmp.path().join("cfg2"),
    );
    busy_host
        .navigate("app://auto.demo.counter/")
        .expect("start native navigation");
    install_shell_host(busy_host);
    assert_eq!(
        window.tick_interval_ms(),
        Some(SHELL_TICK_FAST_MS),
        "pending navigation must still step at fast tick interval"
    );

    let _ = auto_scape::browser_shell::with_shell_host(|h| {
        let _ = h.close_all();
    });
}
