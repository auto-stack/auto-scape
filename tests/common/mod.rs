#![allow(dead_code)]

use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

thread_local! {
    static HELD_DEPTH: Cell<usize> = const { Cell::new(0) };
}

pub struct RealWindowLockGuard {
    path: Option<PathBuf>,
}

impl Drop for RealWindowLockGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn real_window_lock() -> RealWindowLockGuard {
    let depth = HELD_DEPTH.with(|d| {
        let next = d.get() + 1;
        d.set(next);
        next
    });
    if depth > 1 {
        return RealWindowLockGuard { path: None };
    }

    let path = std::env::temp_dir().join(format!(
        "autoscape-real-window-tests-{}.lock",
        std::env::var("USERNAME").unwrap_or_else(|_| "user".into())
    ));
    let start = Instant::now();
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return RealWindowLockGuard { path: Some(path) };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(300));
                if stale {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(240),
                    "timed out waiting for real-window WebView test lock at {}",
                    path.display()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => panic!("failed to acquire real-window test lock: {e}"),
        }
    }
}
