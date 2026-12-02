//! Opening another AutoOS application from this one.
//!
//! A link such as "在 AutoGet 中查看" is a request to the desktop: start the
//! named application, or bring its window forward when it already runs. The
//! request travels on the desktop bus. An application hands records to its
//! window component through [`Component::drain_desktop_commands`]; the desktop
//! client carries them to the host, which runs them like its own. The record
//! is `activate` plus the application's id in the desktop's manifest:
//! `activate` focuses a running instance and starts one only when there is
//! none, where `launch` would start a second.
//!
//! Outside the desktop (a stand-alone window) there is nobody to ask, and
//! [`open_app`] says so instead of pretending.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static ON_DESKTOP: AtomicBool = AtomicBool::new(false);

fn pending() -> &'static Mutex<Vec<String>> {
    static PENDING: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

/// Called once the application runs as a client of the desktop.
pub fn mark_desktop() {
    ON_DESKTOP.store(true, Ordering::SeqCst);
}

/// Whether another application can be asked for at all.
pub fn on_desktop() -> bool {
    ON_DESKTOP.load(Ordering::SeqCst)
}

/// Start `app`, an id in the desktop's application manifest, or focus it.
/// Lower-case letters, digits and hyphens only: the record is one line of
/// text, and nothing else may be spelled into it.
pub fn open_app(app: &str) -> Result<(), String> {
    let app = app.trim();
    if app.is_empty()
        || app.len() > 64
        || !app
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(format!("不是有效的应用标识：{app}"));
    }
    if !on_desktop() {
        return Err("当前运行方式不支持打开其他应用".to_owned());
    }
    pending()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(format!("activate\t{app}"));
    Ok(())
}

/// The records waiting for the desktop bus, oldest first.
pub fn take() -> Vec<String> {
    std::mem::take(
        &mut *pending()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Environment-wide state: one test owns it for its duration.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn p017_opening_another_app_is_a_bus_record_for_the_desktop_only() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = take();
        ON_DESKTOP.store(false, Ordering::SeqCst);
        assert!(
            open_app("auto-get").is_err(),
            "a stand-alone window has nobody to ask"
        );
        assert!(take().is_empty());

        ON_DESKTOP.store(true, Ordering::SeqCst);
        assert_eq!(open_app("auto-get"), Ok(()));
        assert_eq!(
            take(),
            ["activate\tauto-get"],
            "focus it, or start it when it is not running"
        );
        assert!(take().is_empty(), "each record is handed over once");

        for bad in ["auto get", "Auto-Get", "auto/get", "auto\tget", "x\ny"] {
            assert!(open_app(bad).is_err(), "{bad:?} is refused");
        }
        assert!(take().is_empty(), "a refused name leaves nothing behind");
        ON_DESKTOP.store(false, Ordering::SeqCst);
    }
}
