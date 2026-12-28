//! AutoScape as a front end of the one AutoOS download system (PLAN-017 r2).
//!
//! A download started in the browser is a task of the download service, like
//! any other app's. The browser neither asks nor transfers: on the download
//! event it cancels its own transfer and submits the task to the service, with
//! the request context (cookies, referrer, user agent) the page had. The same
//! task then shows in AutoScape's panel and in AutoGet's download center.
//!
//! Nothing here trusts an address: the credential is only sent to the process
//! the desktop host vouched for (`AUTO_GET_DAEMON_PID`). Otherwise, or when the
//! service cannot be reached, the download stays with the browser and the
//! reason is named in the journal.
//!
//! Platform split: file names, the journal, the client and the task view are
//! plain Rust; the WebView2 wiring lives in the Windows block below.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const INTERFACE_VERSION: &str = "downloads.fpack/1";
/// How long one call to the service may take.
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
/// How long a lost submit answer is retried before the browser keeps the download.
const RESOLVE_LIMIT_MS: u64 = 60_000;
const REQUEST_MATCH_WINDOW_MS: u64 = 5_000;
const POLL_EVERY_MS: u64 = 20;
const MAX_FILE_NAME_CHARS: usize = 120;
/// How long a download handed back to the browser is kept after it was released.
const RELEASE_WAIT_MS: u64 = 10 * 60_000;

/// The download service as the desktop host delivers it to this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceConfig {
    pub daemon_url: String,
    pub cred: String,
    pub dir: PathBuf,
    /// The process the host vouches for as the downloads service. The
    /// credential is only ever sent to a listener owned by it.
    pub service_pid: u32,
}

impl ServiceConfig {
    /// `None` leaves downloads with the browser untouched.
    pub fn from_env() -> Option<Self> {
        let daemon_url = std::env::var("AUTO_GET_DAEMON")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| is_loopback_daemon_url(v))?;
        let cred = std::env::var("AUTOGET_HANDOFF_CRED")
            .ok()
            .filter(|c| !c.trim().is_empty())?;
        let service_pid = std::env::var("AUTO_GET_DAEMON_PID")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|pid| *pid != 0)?;
        let dir = match std::env::var("AUTOSCAPE_DOWNLOAD_DIR") {
            Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
            _ => default_dir(),
        };
        Some(Self {
            daemon_url,
            cred,
            dir,
            service_pid,
        })
    }

    pub fn target_for(&self, file_name: &str) -> PathBuf {
        self.dir.join(file_name)
    }

    /// The TCP port of the daemon address, which is exactly `http://127.0.0.1:<port>`.
    fn port(&self) -> u16 {
        self.daemon_url
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .unwrap_or_default()
    }

    /// Whether the loopback port is listened on by the vouched process.
    pub fn service_identity_matches(&self) -> bool {
        listener_is(self.port(), self.service_pid)
    }
}

/// Whether `127.0.0.1:<port>` is listened on by `pid`.
#[cfg(windows)]
pub fn listener_is(port: u16, pid: u32) -> bool {
    listener_pid(port) == Some(pid)
}

/// No managed downloads service exists on other platforms.
#[cfg(not(windows))]
pub fn listener_is(_port: u16, _pid: u32) -> bool {
    true
}

/// The process listening on `127.0.0.1:<port>`, per the system's TCP table.
#[cfg(windows)]
fn listener_pid(port: u16) -> Option<u32> {
    use std::ffi::c_void;
    const AF_INET: u32 = 2;
    const OWNER_PID_LISTENER: u32 = 3;
    const INSUFFICIENT_BUFFER: u32 = 122;
    #[repr(C)]
    struct Row {
        state: u32,
        local_addr: u32,
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        pid: u32,
    }
    #[repr(C)]
    struct Table {
        count: u32,
        rows: [Row; 1],
    }
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(
            table: *mut c_void,
            size: *mut u32,
            order: i32,
            family: u32,
            class: u32,
            reserved: u32,
        ) -> u32;
    }
    let mut size = 0u32;
    let status = unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            AF_INET,
            OWNER_PID_LISTENER,
            0,
        )
    };
    if status != INSUFFICIENT_BUFFER || (size as usize) < std::mem::size_of::<u32>() {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    let status = unsafe {
        GetExtendedTcpTable(
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
            0,
            AF_INET,
            OWNER_PID_LISTENER,
            0,
        )
    };
    if status != 0 {
        return None;
    }
    let table = unsafe { &*buffer.as_ptr().cast::<Table>() };
    (0..table.count as usize).find_map(|index| {
        let row = unsafe { &*table.rows.as_ptr().add(index) };
        // The port is in network byte order in the low half of the field.
        let local_port = ((row.local_port & 0xFF) << 8 | (row.local_port >> 8) & 0xFF) as u16;
        (local_port == port && row.local_addr == u32::from_ne_bytes([127, 0, 0, 1]))
            .then_some(row.pid)
    })
}

/// Exactly `http://127.0.0.1:<port>`: no userinfo, host or path that a URL
/// parser could read differently, so the credential never leaves the machine.
fn is_loopback_daemon_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 5
        && rest.bytes().all(|b| b.is_ascii_digit())
        && rest.parse::<u16>().is_ok_and(|port| port != 0)
}

fn default_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|profile| PathBuf::from(profile).join("Downloads").join("AutoScape"))
        .unwrap_or_else(|| PathBuf::from("downloads"))
}

/// The name the download lands under: the disposition file name, else the
/// last URL segment. Path separators, reserved characters and controls are
/// replaced; the result never carries a path or trailing dots.
pub fn sanitize_file_name(disposition: Option<&str>, url: &str) -> String {
    let raw = disposition
        .and_then(disposition_file_name)
        .or_else(|| last_url_segment(url))
        .unwrap_or_else(|| "download".to_owned());
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == ' ');
    let mut name: String = trimmed.chars().take(MAX_FILE_NAME_CHARS).collect();
    // A reserved device name cannot be a file: keep the extension, prefix the stem.
    let (stem, dot, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (name[..at].to_owned(), ".", name[at + 1..].to_owned()),
        _ => (name.clone(), "", String::new()),
    };
    if matches!(
        stem.trim_end().to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        name = format!("_{stem}{dot}{extension}");
    }
    while name.ends_with('.') || name.ends_with(' ') {
        name.pop();
    }
    if name.is_empty() {
        "download".to_owned()
    } else {
        name
    }
}

/// `filename=` of a Content-Disposition value, quoted or plain.
fn disposition_file_name(disposition: &str) -> Option<String> {
    let lower = disposition.to_ascii_lowercase();
    let marker = if lower.contains("filename*=") {
        "filename*="
    } else {
        "filename="
    };
    let start = lower.find(marker)? + marker.len();
    if marker == "filename*=" {
        // RFC 5987 `filename*=UTF-8''name`: take what follows the charset'delang'.
        let rest = &disposition[start..];
        let mut parts = rest.splitn(3, '\'');
        let _charset = parts.next()?;
        let _language = parts.next()?;
        // The value is percent-encoded UTF-8.
        return parts.next().map(|value| percent_decode_lossy(value));
    }
    let rest = &disposition[start..];
    let rest = rest.split(';').next().unwrap_or(rest).trim();
    let name = rest.trim_matches('"').trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn last_url_segment(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let segment = path.rsplit('/').next()?;
    let decoded = percent_decode_lossy(segment);
    (!decoded.is_empty() && decoded != "/").then_some(decoded)
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &input[i + 1..i + 3];
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One task as the service reports it. Only what the panel shows is read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub task_id: String,
    /// The service's own state word: `queued`, `running`, `paused`, ...
    pub state: String,
    #[serde(default)]
    pub bytes_written: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub managed_target: String,
    #[serde(default)]
    pub updated_at: i64,
}

impl Task {
    /// The name of the file the task lands as.
    pub fn file_name(&self) -> String {
        Path::new(&self.managed_target)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.managed_target.clone())
    }

    /// Still able to change on its own: the reason to keep reading the list.
    pub fn in_progress(&self) -> bool {
        matches!(
            self.state.as_str(),
            "queued" | "resolving" | "running" | "verifying"
        )
    }

    /// Whether the service has nothing left to do for this task.
    pub fn is_final(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "failed" | "canceled")
    }

    /// Paused by request: the one state a "继续" can change.
    pub fn can_resume(&self) -> bool {
        self.state == "paused"
    }

    /// The panel's state word.
    pub fn label(&self) -> &'static str {
        match self.state.as_str() {
            "queued" => "等待",
            "resolving" => "解析",
            "awaiting_selection" => "等待选择",
            "running" | "verifying" => "下载中",
            "paused" => "已暂停",
            "completed" => "已完成",
            "failed" => "失败",
            "canceled" => "已取消",
            _ => "未知",
        }
    }
}

/// A panel as plain data, for evidence.
pub fn panel_evidence(panel: &Panel) -> Value {
    json!({
        "available": panel.available,
        "open": panel.open,
        "error": panel.error,
        "active": panel.active(),
        "unread": panel.unread,
        "tasks": panel.tasks.iter().map(|task| json!({
            "task_id": task.task_id,
            "state": task.state,
            "file_name": task.file_name(),
            "bytes_written": task.bytes_written,
            "total_bytes": task.total_bytes,
        })).collect::<Vec<_>>(),
    })
}

/// The second line of a panel row: state, percentage and sizes.
pub fn progress_label(task: &Task) -> String {
    let percent = task
        .total_bytes
        .filter(|total| *total > 0)
        .map(|total| (task.bytes_written as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as u64);
    let size = match task.total_bytes {
        Some(total) => format!(
            "{} / {}",
            size_label(Some(task.bytes_written)),
            size_label(Some(total))
        ),
        None => size_label(Some(task.bytes_written)),
    };
    match (task.is_final(), percent) {
        (true, _) => size,
        (false, Some(percent)) => format!("{percent}% · {size}"),
        (false, None) => size,
    }
}

/// The width style for the `.at` inline panel's progress bar fill (0..=280px).
pub fn progress_bar_style(task: &Task) -> String {
    let ratio = if task.state == "completed" {
        1.0
    } else if let Some(total) = task.total_bytes.filter(|total| *total > 0) {
        (task.bytes_written as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let width = (ratio * 280.0).round() as u32;
    if width == 0 {
        String::from("h-1 rounded bg-transparent w-0")
    } else {
        format!("h-1 rounded bg-primary w-[{width}px]")
    }
}

/// Visits every element in `items` once in original order, keeping those for
/// which `step` returns `false` and preserving any items pushed while stepping.
#[cfg(test)]
fn step_all_in_order<T>(items: &mut Vec<T>, mut step: impl FnMut(&mut T) -> bool) {
    let current = std::mem::take(items);
    let mut kept = Vec::with_capacity(current.len());
    for mut item in current {
        if !step(&mut item) {
            kept.push(item);
        }
    }
    kept.append(items);
    *items = kept;
}

/// `B`, `KB`, `MB` or `GB`, with one decimal from KB up.
pub fn size_label(size: Option<u64>) -> String {
    let Some(size) = size else {
        return String::from("大小未知");
    };
    const KB: f64 = 1024.0;
    let size = size as f64;
    if size < KB {
        format!("{} B", size as u64)
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else if size < KB * KB * KB {
        format!("{:.1} MB", size / (KB * KB))
    } else {
        format!("{:.1} GB", size / (KB * KB * KB))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// Transport failure or a 5xx: the service may or may not have acted.
    Unknown(String),
    /// The service refused by name (`permission_denied`, `invalid_request`, ...).
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnknownTimeoutDecision {
    /// Service already wrote a fresh, non-empty regular file at `target_path`; cancel browser transfer.
    CancelBrowserTargetExists,
    /// Final `/api/list` probe confirmed an active/fresh-completed service task owns `target_path`; cancel browser transfer.
    CancelBrowserTaskConfirmed(Task),
    /// Neither fresh target file nor active/fresh service task was observed; safe to fall back to browser download.
    ReleaseToBrowser,
}

fn canonicalize_target_for_match(raw_path: &Path) -> String {
    let raw_str = raw_path.to_string_lossy();
    let stripped = raw_str
        .strip_prefix(r"\\?\")
        .or_else(|| raw_str.strip_prefix("//?/"))
        .unwrap_or(&raw_str);
    let p = Path::new(stripped);
    let resolved = if let Ok(c) = std::fs::canonicalize(p) {
        c
    } else if let (Some(parent), Some(fname)) = (p.parent(), p.file_name()) {
        let base = if parent.as_os_str().is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            std::fs::canonicalize(parent).unwrap_or_else(|_| {
                if parent.is_relative() {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(parent))
                        .unwrap_or_else(|_| parent.to_path_buf())
                } else {
                    parent.to_path_buf()
                }
            })
        };
        base.join(fname)
    } else {
        p.to_path_buf()
    };
    let s = resolved.to_string_lossy().replace('\\', "/");
    let stripped_res = s.strip_prefix("//?/").unwrap_or(&s);
    // Collapse redundant slashes
    let mut collapsed = String::with_capacity(stripped_res.len());
    let mut prev_slash = false;
    for ch in stripped_res.chars() {
        if ch == '/' {
            if !prev_slash {
                collapsed.push('/');
                prev_slash = true;
            }
        } else {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    #[cfg(windows)]
    {
        collapsed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        collapsed
    }
}

fn normalized_target_match(managed_target: &str, target_path: &Path) -> bool {
    if managed_target.trim().is_empty() {
        return false;
    }
    let mt = Path::new(managed_target);
    if mt == target_path {
        return true;
    }
    canonicalize_target_for_match(mt) == canonicalize_target_for_match(target_path)
}

/// Fast, non-blocking local check: returns `true` iff `target_path` is a non-symlink regular file
/// with `len > 0` whose mtime is at or after `started_at_secs` (preventing 0-byte placeholders
/// or stale files from an earlier download from falsely cancelling today's transfer).
pub fn local_target_freshly_landed(target_path: &Path, started_at_secs: i64) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(target_path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    if started_at_secs <= 0 {
        return true;
    }
    match meta.modified() {
        Ok(mtime) => {
            let mtime_secs = mtime
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            // Allow 2s filesystem timestamp granularity skew
            mtime_secs + 2 >= started_at_secs
        }
        Err(_) => false,
    }
}

/// Decides how to handle a `submit_unknown` timeout (`RESOLVE_LIMIT_MS` elapsed) before
/// releasing a download back to the browser (`ACS-DOWNLOADS-UNKNOWN-FALLBACK-DUP`).
///
/// Safe to execute off the UI thread inside a background worker.
pub fn decide_unknown_timeout_fallback_since(
    target_path: &Path,
    client: &Client,
    started_at_secs: i64,
) -> UnknownTimeoutDecision {
    // 1. Fresh, non-empty regular file already landed on disk?
    if local_target_freshly_landed(target_path, started_at_secs) {
        return UnknownTimeoutDecision::CancelBrowserTargetExists;
    }
    // 2. Final probe of `/api/list` covering all active states (matching Task::in_progress)
    //    plus freshly completed tasks (`updated_at >= started_at_secs`).
    if let Ok(tasks) = client.list() {
        for task in tasks {
            if !normalized_target_match(&task.managed_target, target_path) {
                continue;
            }
            let is_active = matches!(
                task.state.as_str(),
                "queued"
                    | "resolving"
                    | "running"
                    | "verifying"
                    | "paused"
                    | "awaiting_selection"
            );
            let is_fresh_completed = matches!(
                task.state.as_str(),
                "completed" | "finished" | "done"
            ) && (started_at_secs <= 0 || task.updated_at + 2 >= started_at_secs);
            if is_active || is_fresh_completed {
                return UnknownTimeoutDecision::CancelBrowserTaskConfirmed(task);
            }
        }
    }
    UnknownTimeoutDecision::ReleaseToBrowser
}

/// Convenience wrapper for callers without an explicit start timestamp (uses `0` = accept any fresh task/file).
pub fn decide_unknown_timeout_fallback(
    target_path: &Path,
    client: &Client,
) -> UnknownTimeoutDecision {
    decide_unknown_timeout_fallback_since(target_path, client, 0)
}

pub struct Client {
    daemon_url: String,
    cred: String,
    port: u16,
    service_pid: u32,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn new(config: &ServiceConfig) -> Result<Self, String> {
        let http = reqwest::blocking::Client::builder()
            .timeout(CALL_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            daemon_url: config.daemon_url.clone(),
            cred: config.cred.clone(),
            port: config.port(),
            service_pid: config.service_pid,
            http,
        })
    }

    /// Whether the address is answered by the vouched process right now.
    pub fn service_identity_matches(&self) -> bool {
        listener_is(self.port, self.service_pid)
    }

    fn call(&self, path: &str, body: Value) -> Result<Value, CallError> {
        // The credential goes only to the process the host vouched for. A
        // listener with the right interface version but the wrong process is
        // refused by name, like any other refusal that will not change.
        if !self.service_identity_matches() {
            return Err(CallError::Refused("service_identity_mismatch".to_owned()));
        }
        let response = self
            .http
            .post(format!("{}/api/{path}", self.daemon_url))
            .json(&body)
            .send()
            .map_err(|e| CallError::Unknown(e.to_string()))?;
        let status = response.status().as_u16();
        let data: Value = response
            .json()
            .map_err(|e| CallError::Unknown(e.to_string()))?;
        if status == 200 {
            return Ok(data);
        }
        let code = data["error"].as_str().unwrap_or("unknown_error").to_owned();
        if (400..500).contains(&status) {
            Err(CallError::Refused(code))
        } else {
            Err(CallError::Unknown(code))
        }
    }

    fn envelope(&self) -> Value {
        json!({ "interface_version": INTERFACE_VERSION, "cred": self.cred })
    }

    /// Submit one download. `request_id` makes a repeated call return the
    /// same task instead of a second one.
    pub fn submit(
        &self,
        request_id: &str,
        url: &str,
        target: &str,
        headers: &[(String, String)],
    ) -> Result<Task, CallError> {
        let mut body = self.envelope();
        body["request_id"] = json!(request_id);
        body["url"] = json!(url);
        body["target"] = json!(target);
        if !headers.is_empty() {
            body["headers"] = json!(headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect::<std::collections::BTreeMap<_, _>>());
        }
        task_of(self.call("submit", body)?)
    }

    /// The tasks this app owns, oldest first. The service pages through them
    /// in that order, so every page is read: stopping after the first would
    /// miss the newest ones once more than a page exists.
    pub fn list(&self) -> Result<Vec<Task>, CallError> {
        const PAGES: usize = 5;
        let mut tasks = Vec::new();
        let mut cursor = None;
        for _ in 0..PAGES {
            let mut body = self.envelope();
            body["limit"] = json!(200);
            if let Some(cursor) = cursor {
                body["cursor"] = json!(cursor);
            }
            let data = self.call("list", body)?;
            let page: Vec<Task> = serde_json::from_value(data["tasks"].clone())
                .map_err(|e| CallError::Unknown(format!("unreadable task list: {e}")))?;
            tasks.extend(page);
            cursor = data["next_cursor"].as_i64();
            if cursor.is_none() {
                break;
            }
        }
        Ok(tasks)
    }

    pub fn pause(&self, task_id: &str) -> Result<Task, CallError> {
        self.on_task("pause", task_id)
    }

    pub fn resume(&self, task_id: &str) -> Result<Task, CallError> {
        self.on_task("resume", task_id)
    }

    pub fn cancel(&self, task_id: &str) -> Result<Task, CallError> {
        self.on_task("cancel", task_id)
    }

    fn on_task(&self, path: &str, task_id: &str) -> Result<Task, CallError> {
        let mut body = self.envelope();
        body["task_id"] = json!(task_id);
        task_of(self.call(path, body)?)
    }
}

fn task_of(data: Value) -> Result<Task, CallError> {
    serde_json::from_value(data["task"].clone())
        .map_err(|e| CallError::Unknown(format!("unreadable task: {e}")))
}

pub fn native_path(path: &Path) -> String {
    use std::path::Component;
    const SEP: char = '\\';
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                parts.push(prefix.as_os_str().to_string_lossy().into_owned())
            }
            Component::RootDir => {}
            Component::CurDir => {}
            Component::ParentDir => parts.push("..".to_owned()),
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
        }
    }
    parts.join(&SEP.to_string())
}

/// Whether a download event can be re-fetched by a plain GET: the resource is
/// HTTP(S) and the request that produced it was a GET seen just before.
pub fn is_eligible(url: &str, method_of_request: Option<&str>) -> bool {
    let scheme = url.split("://").next().unwrap_or_default();
    (scheme == "http" || scheme == "https") && method_of_request == Some("GET")
}
fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

/// One line of `downloads.jsonl`: what happened to one browser download.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JournalEntry {
    /// The host's id for the download; it is also the submit's `request_id`.
    pub download_id: String,
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at_ms: u128,
}

#[derive(Debug, Clone)]
pub struct Journal {
    path: PathBuf,
}

impl Journal {
    pub fn open(config_root: &Path) -> Self {
        Self {
            path: config_root.join("downloads.jsonl"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, entry: &JournalEntry) {
        use std::io::Write;
        let Ok(line) = serde_json::to_string(entry) else {
            return;
        };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Some(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok()
        else {
            return;
        };
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }

    pub fn read_all(&self) -> Vec<JournalEntry> {
        std::fs::read_to_string(&self.path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The newest entry for each download, in first-seen order.
    pub fn latest(&self) -> Vec<JournalEntry> {
        let mut order: Vec<String> = Vec::new();
        let mut newest: std::collections::HashMap<String, JournalEntry> =
            std::collections::HashMap::new();
        for entry in self.read_all() {
            if !newest.contains_key(&entry.download_id) {
                order.push(entry.download_id.clone());
            }
            newest.insert(entry.download_id.clone(), entry);
        }
        order
            .into_iter()
            .filter_map(|id| newest.remove(&id))
            .collect()
    }
}

/// What the shell shows in the toolbar button and the quick panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    /// The service answered the last request made of it.
    pub available: bool,
    pub open: bool,
    /// A task finished while the panel was closed; cleared when the user opens it.
    pub unread: bool,
    /// Newest first.
    pub tasks: Vec<Task>,
    pub error: String,
}

impl Panel {
    /// Whether any task still changes on its own.
    pub fn active(&self) -> bool {
        self.tasks.iter().any(|task| !task.is_final())
    }
}

/// Tracks whether a task finished while the panel was closed. Historical final
/// tasks already present on the first read do not raise the unread dot.
#[derive(Default)]
pub struct UnreadTracker {
    initialized: bool,
    session_tasks: std::collections::HashSet<String>,
    acknowledged_final: std::collections::HashSet<String>,
    unread: bool,
}

impl UnreadTracker {
    pub fn note_submitted(&mut self, task_id: &str) {
        self.session_tasks.insert(task_id.to_owned());
    }

    pub fn on_panel_opened(&mut self, tasks: &[Task]) {
        self.unread = false;
        for task in tasks {
            if task.is_final() {
                self.acknowledged_final.insert(task.task_id.clone());
            }
        }
    }

    pub fn on_list(&mut self, tasks: &[Task], panel_open: bool) {
        for task in tasks {
            if !task.is_final() {
                self.session_tasks.insert(task.task_id.clone());
            }
        }
        if panel_open {
            self.on_panel_opened(tasks);
        } else {
            if !self.initialized {
                for task in tasks {
                    if task.is_final() && !self.session_tasks.contains(&task.task_id) {
                        self.acknowledged_final.insert(task.task_id.clone());
                    }
                }
            }
            if tasks
                .iter()
                .any(|task| task.is_final() && !self.acknowledged_final.contains(&task.task_id))
            {
                self.unread = true;
            }
        }
        self.initialized = true;
    }

    pub fn unread(&self) -> bool {
        self.unread
    }
}

/// Script wait: the journal holds `step` for some download, and when `size` is
/// given the file named on that line exists with exactly that size.
pub fn journal_wait(config_root: &Path, step: &str, size: Option<u64>) -> bool {
    let journal = Journal::open(config_root);
    journal.latest().into_iter().any(|entry| {
        entry.step == step
            && size.is_none_or(|expected| {
                entry.file_name.as_deref().is_some_and(|name| {
                    landed_file(name)
                        .map(|meta| meta.len() == expected)
                        .unwrap_or(false)
                })
            })
    })
}

fn landed_file(name: &str) -> Result<std::fs::Metadata, std::io::Error> {
    let dir = match std::env::var("AUTOSCAPE_DOWNLOAD_DIR") {
        Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
        _ => default_dir(),
    };
    std::fs::metadata(dir.join(name))
}

#[cfg(not(windows))]
pub mod platform {
    use super::*;
    pub fn install(_tab_id: usize, _host: *mut std::ffi::c_void, _webview: *mut std::ffi::c_void) {}
    pub fn on_tick() {}
    pub fn on_webviews_closing() {}
    pub fn forget_tab(_tab_id: usize) {}
    pub fn real_click(_selector: &str) -> bool {
        false
    }
    pub fn snapshot() -> Panel {
        Panel {
            available: false,
            open: false,
            unread: false,
            tasks: Vec::new(),
            error: String::from("当前平台不支持"),
        }
    }
    pub fn set_panel_open(_open: bool) {}
    pub fn control(_task_id: &str, _action: &str) -> bool {
        false
    }
    pub fn refresh() {}
    pub fn start() {}
    pub fn control_last(_action: &str) {}
    pub fn last_task() -> Option<(String, Option<String>)> {
        None
    }
    pub fn open_app(app: &str) -> Result<(), String> {
        crate::app_link::open_app(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn temp_home() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("p017-unit-")
            .tempdir()
            .unwrap()
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn p017_file_names_carry_no_path_or_reserved_characters() {
        assert_eq!(
            sanitize_file_name(Some(r#"attachment; filename="a b.zip""#), "http://h/x"),
            "a b.zip"
        );
        assert_eq!(
            sanitize_file_name(
                Some("attachment; filename=report(1).bin; size=9"),
                "http://h/x"
            ),
            "report(1).bin"
        );
        assert_eq!(
            sanitize_file_name(
                Some(r#"attachment; filename*=UTF-8''%E6%8A%A5%E5%91%8A.bin"#),
                "http://h/x"
            ),
            "报告.bin"
        );
        assert_eq!(
            sanitize_file_name(None, "http://h/dir/tool%20v2.exe?x=1#y"),
            "tool v2.exe"
        );
        assert_eq!(
            sanitize_file_name(
                Some(r#"attachment; filename="..evil: name.""#),
                "http://h/x"
            ),
            "evil_ name"
        );
        assert_eq!(sanitize_file_name(None, "http://h/"), "download");
        assert_eq!(sanitize_file_name(None, "http://h/..."), "download");
        let hostile = sanitize_file_name(Some(r#"attachment; filename="..\..\x""#), "http://h/x");
        assert!(
            !hostile.contains('\\') && !hostile.contains('/'),
            "{hostile}"
        );
        assert_eq!(
            sanitize_file_name(None, &format!("http://h/{}", "x".repeat(400))),
            "x".repeat(MAX_FILE_NAME_CHARS)
        );
    }

    #[test]
    fn p017_daemon_address_must_be_exactly_loopback() {
        assert!(is_loopback_daemon_url("http://127.0.0.1:17854"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:0"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:65536"));
        // A URL parser would read the part after "@" as the host.
        assert!(!is_loopback_daemon_url(
            "http://127.0.0.1:@evil.example:8080"
        ));
        assert!(!is_loopback_daemon_url(
            "http://127.0.0.1:8080@evil.example"
        ));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:8080/"));
        assert!(!is_loopback_daemon_url("http://localhost:17854"));
        assert!(!is_loopback_daemon_url("https://127.0.0.1:17854"));
    }

    #[test]
    fn p017_reserved_device_names_are_prefixed() {
        assert_eq!(sanitize_file_name(None, "http://h/CON"), "_CON");
        assert_eq!(sanitize_file_name(None, "http://h/nul.txt"), "_nul.txt");
        assert_eq!(sanitize_file_name(None, "http://h/COM1.zip"), "_COM1.zip");
        assert_eq!(
            sanitize_file_name(None, "http://h/console.txt"),
            "console.txt"
        );
    }

    #[test]
    fn p017_only_plain_http_gets_are_submitted() {
        assert!(is_eligible("https://example.invalid/a.bin", Some("GET")));
        assert!(!is_eligible("https://example.invalid/a.bin", Some("POST")));
        assert!(!is_eligible("https://example.invalid/a.bin", None));
        assert!(!is_eligible("blob:http://h/uuid", Some("GET")));
        assert!(!is_eligible(
            "data:application/octet-stream;base64,AA==",
            Some("GET")
        ));
    }

    #[test]
    fn p017_journal_keeps_the_newest_step_of_each_download() {
        let home = temp_home();
        let journal = Journal::open(home.path());
        assert!(journal.latest().is_empty());
        for (id, step) in [
            ("a", "seen"),
            ("b", "seen"),
            ("a", "submitted"),
            ("a", "browser_cancelled"),
            ("b", "released"),
        ] {
            journal.append(&JournalEntry {
                download_id: id.to_owned(),
                step: step.to_owned(),
                url: None,
                file_name: Some("f.bin".to_owned()),
                task_id: None,
                reason: None,
                at_ms: 1,
            });
        }
        let latest: Vec<(String, String)> = journal
            .latest()
            .into_iter()
            .map(|e| (e.download_id, e.step))
            .collect();
        assert_eq!(
            latest,
            [
                ("a".to_owned(), "browser_cancelled".to_owned()),
                ("b".to_owned(), "released".to_owned())
            ]
        );
        assert_eq!(journal.read_all().len(), 5);
    }

    #[test]
    fn p017_configuration_needs_the_vouched_process() {
        // Environment variables are process-wide; this test owns them for its duration.
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::remove_var("AUTOGET_HANDOFF_CRED");
        std::env::remove_var("AUTO_GET_DAEMON_PID");
        std::env::remove_var("AUTOSCAPE_DOWNLOAD_DIR");
        assert_eq!(ServiceConfig::from_env(), None);
        std::env::set_var("AUTO_GET_DAEMON", "http://127.0.0.1:17854");
        assert_eq!(
            ServiceConfig::from_env(),
            None,
            "an address without a credential stays off"
        );
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::set_var("AUTOGET_HANDOFF_CRED", "c".repeat(64));
        assert_eq!(
            ServiceConfig::from_env(),
            None,
            "a credential without a loopback address stays off"
        );
        std::env::set_var("AUTO_GET_DAEMON", "http://192.168.1.9:17854");
        assert_eq!(
            ServiceConfig::from_env(),
            None,
            "non-loopback addresses are refused"
        );
        std::env::set_var("AUTO_GET_DAEMON", "http://127.0.0.1:17854");
        assert_eq!(
            ServiceConfig::from_env(),
            None,
            "no vouched process: the service cannot be told from another listener"
        );
        std::env::set_var("AUTO_GET_DAEMON_PID", "0");
        assert_eq!(
            ServiceConfig::from_env(),
            None,
            "process 0 vouches for nobody"
        );
        std::env::set_var("AUTO_GET_DAEMON_PID", "4312");
        let config = ServiceConfig::from_env()
            .expect("address, credential and vouched process enable the service");
        assert_eq!(config.service_pid, 4312);
        assert_eq!(config.port(), 17854);
        assert_eq!(config.target_for("a.bin"), default_dir().join("a.bin"));
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::remove_var("AUTOGET_HANDOFF_CRED");
        std::env::remove_var("AUTO_GET_DAEMON_PID");
    }

    #[test]
    fn p017_task_view_names_states_and_progress() {
        let running = Task {
            task_id: "t1".to_owned(),
            state: "running".to_owned(),
            bytes_written: 2_048,
            total_bytes: Some(1_200_000),
            managed_target: "C:\\Users\\u\\Downloads\\AutoScape\\a b.bin".to_owned(),
            updated_at: 7,
        };
        assert_eq!(running.file_name(), "a b.bin");
        assert!(running.in_progress() && !running.is_final());
        assert_eq!(running.label(), "下载中");
        assert_eq!(size_label(None), "大小未知");
        assert_eq!(size_label(Some(1_200_000)), "1.1 MB");
        assert_eq!(size_label(Some(2_048)), "2.0 KB");
        assert_eq!(size_label(Some(7)), "7 B");
        let done = Task {
            state: "completed".to_owned(),
            ..running.clone()
        };
        assert!(done.is_final() && !done.in_progress());
        assert_eq!(done.label(), "已完成");
        let paused = Task {
            state: "paused".to_owned(),
            ..running.clone()
        };
        assert!(
            !paused.is_final() && !paused.in_progress(),
            "a paused task changes only on request"
        );
    }

    /// A listener nobody vouched for: records whether any request reached it.
    fn foreign_listener() -> (u16, std::sync::mpsc::Receiver<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                drop(stream);
                let _ = sent.send(());
            }
        });
        (port, seen)
    }

    fn config_for(url: String, service_pid: u32) -> ServiceConfig {
        ServiceConfig {
            daemon_url: url,
            cred: "c".repeat(64),
            dir: PathBuf::from("out"),
            service_pid,
        }
    }

    #[test]
    fn p017_credential_never_reaches_a_listener_the_host_did_not_vouch_for() {
        let (port, seen) = foreign_listener();
        // The stand-in listens in this process, but the host vouched for another one.
        let client = Client::new(&config_for(
            format!("http://127.0.0.1:{port}"),
            std::process::id().wrapping_add(1),
        ))
        .unwrap();
        assert!(!client.service_identity_matches());
        assert_eq!(
            client.submit("x1", "https://example.invalid/f.bin", "C:/out/f.bin", &[]),
            Err(CallError::Refused("service_identity_mismatch".to_owned()))
        );
        assert!(
            seen.recv_timeout(std::time::Duration::from_millis(400))
                .is_err(),
            "the refused call must not open a connection"
        );
    }

    /// A stand-in answering one service call; it records the request line and
    /// body and replies with `(status, body)`.
    fn service_answering(
        status: u16,
        body: Value,
    ) -> (String, std::sync::mpsc::Receiver<(String, Value)>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (sent, seen) = std::sync::mpsc::channel();
        let body = body.to_string();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = vec![0u8; 16_384];
            let n = stream.read(&mut buf).unwrap_or(0);
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let request_line = text.lines().next().unwrap_or_default().to_owned();
            let json_body = text
                .split("\r\n\r\n")
                .nth(1)
                .and_then(|b| serde_json::from_str(b).ok());
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(reply.as_bytes());
            if let Some(json_body) = json_body {
                let _ = sent.send((request_line, json_body));
            }
        });
        (url, seen)
    }

    #[test]
    fn p017_submit_sends_the_request_context_and_returns_the_task() {
        let task = json!({"task_id": "tsk_1", "state": "queued", "bytes_written": 0, "total_bytes": null, "managed_target": "C:/out/f.bin", "updated_at": 1});
        let (url, seen) =
            service_answering(200, json!({"ok": true, "created": true, "task": task}));
        let client = Client::new(&config_for(url, std::process::id())).unwrap();
        let headers = vec![
            ("cookie".to_owned(), "session=ticket-1".to_owned()),
            ("referer".to_owned(), "http://h/page".to_owned()),
        ];
        let submitted = client
            .submit(
                "req-1",
                "https://example.invalid/f.bin",
                "C:/out/f.bin",
                &headers,
            )
            .unwrap();
        assert_eq!(submitted.task_id, "tsk_1");
        assert_eq!(submitted.label(), "等待");
        let (line, body) = seen.recv().unwrap();
        assert_eq!(line, "POST /api/submit HTTP/1.1");
        assert_eq!(body["interface_version"], INTERFACE_VERSION);
        assert_eq!(body["cred"], "c".repeat(64));
        assert_eq!(body["request_id"], "req-1");
        assert_eq!(body["url"], "https://example.invalid/f.bin");
        assert_eq!(body["headers"]["cookie"], "session=ticket-1");
        assert_eq!(body["headers"]["referer"], "http://h/page");
        // Without request context the field is left out entirely.
        let (url, seen) = service_answering(200, json!({"ok": true, "task": task}));
        let client = Client::new(&config_for(url, std::process::id())).unwrap();
        client
            .submit(
                "req-2",
                "https://example.invalid/f.bin",
                "C:/out/f.bin",
                &[],
            )
            .unwrap();
        let (_, body) = seen.recv().unwrap();
        assert!(body.get("headers").is_none(), "{body}");
    }

    #[test]
    fn p017_client_separates_named_refusals_from_unknown_outcomes() {
        let (url, seen) = service_answering(403, json!({"error": "permission_denied"}));
        let client = Client::new(&config_for(url, std::process::id())).unwrap();
        assert_eq!(
            client.pause("t1"),
            Err(CallError::Refused("permission_denied".to_owned()))
        );
        let (line, body) = seen.recv().unwrap();
        assert_eq!(line, "POST /api/pause HTTP/1.1");
        assert_eq!(body["task_id"], "t1");

        let (url, seen) = service_answering(500, json!({"error": "internal"}));
        let client = Client::new(&config_for(url, std::process::id())).unwrap();
        assert!(matches!(client.cancel("t1"), Err(CallError::Unknown(code)) if code == "internal"));
        seen.recv().unwrap();

        let (url, _seen) = service_answering(
            200,
            json!({"ok": true, "tasks": [{"task_id": "t9", "state": "paused"}], "next_cursor": null}),
        );
        let client = Client::new(&config_for(url, std::process::id())).unwrap();
        let tasks = client.list().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].label(), "已暂停");
    }

    #[test]
    fn p017_unread_dot_appears_for_newly_finished_tasks_and_clears_on_open() {
        let mk = |id: &str, state: &str| Task {
            task_id: id.to_owned(),
            state: state.to_owned(),
            bytes_written: 10,
            total_bytes: Some(10),
            managed_target: format!("C:\\Downloads\\{id}.bin"),
            updated_at: 1,
        };
        let mut tracker = UnreadTracker::default();
        // Historical finished tasks already present at startup stay quiet.
        tracker.on_list(&[mk("old", "completed")], false);
        assert!(!tracker.unread());

        // A running task that completes while the panel is closed raises unread.
        tracker.note_submitted("t1");
        tracker.on_list(&[mk("t1", "running"), mk("old", "completed")], false);
        assert!(!tracker.unread());
        tracker.on_list(&[mk("t1", "completed"), mk("old", "completed")], false);
        assert!(tracker.unread());

        // Opening the panel clears the unread dot and acknowledges the finished task.
        tracker.on_panel_opened(&[mk("t1", "completed"), mk("old", "completed")]);
        assert!(!tracker.unread());
        tracker.on_list(&[mk("t1", "completed"), mk("old", "completed")], false);
        assert!(!tracker.unread());

        // A task that finishes while the panel is open never raises the dot.
        tracker.note_submitted("t2");
        tracker.on_list(&[mk("t2", "completed"), mk("t1", "completed")], true);
        assert!(!tracker.unread());
        tracker.on_list(&[mk("t2", "completed"), mk("t1", "completed")], false);
        assert!(!tracker.unread());
    }

    #[test]
    fn p017_stepping_candidates_visits_each_once_in_order() {
        let mut items = vec![("a", false), ("b", true), ("c", false)];
        let mut visited = Vec::new();
        step_all_in_order(&mut items, |item| {
            visited.push(item.0);
            item.1
        });
        assert_eq!(visited, ["a", "b", "c"]);
        let remaining: Vec<&str> = items.into_iter().map(|(name, _)| name).collect();
        assert_eq!(remaining, ["a", "c"]);
    }
}

#[cfg(windows)]
pub mod platform {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        take_pwstr, DownloadStartingEventHandler, ExecuteScriptCompletedHandler,
        WebResourceRequestedEventHandler,
    };
    use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetWindowRect, SetCursorPos, SetForegroundWindow, SetWindowPos,
        WindowFromPoint, GA_ROOT, HWND_TOPMOST, SWP_NOSIZE, SWP_SHOWWINDOW,
    };

    /// How long the browser has to report that its transfer stopped.
    pub const CANCEL_WAIT_MS: u64 = 2_000;
    /// List reads while the panel is open, and while it is closed but tasks run.
    const LIST_POLL_OPEN_MS: u64 = 1_000;
    const LIST_POLL_CLOSED_MS: u64 = 2_000;
    /// Tasks kept for the panel, newest first.
    const TASKS_KEPT: usize = 20;
    const STATE_IN_PROGRESS: i32 = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS.0;
    const STATE_INTERRUPTED: i32 = COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED.0;
    const STATE_COMPLETED: i32 = COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED.0;
    const REASON_USER_CANCELED: i32 = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED.0;
    const SERVICE_UNAVAILABLE: &str = "下载服务不可用";

    type Worker<T> = Arc<Mutex<Option<Result<T, CallError>>>>;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Phase {
        /// The submit call is in flight; the browser still holds its transfer.
        Submitting,
        /// The submit answer was lost: the same `request_id` is sent again.
        Resolving,
        /// Deadline expired; probing `/api/list` off the UI thread before deciding to cancel or release.
        ProbingTimeout,
        /// The service owns the task; the browser is being seen to stop.
        Cancelling,
        /// Handed back to the browser: kept until its download reaches a final state,
        /// because the event arguments carry the redirected path.
        Released,
    }

    /// One browser download. `args`, `op` and `deferral` stay alive until the
    /// outcome is carried out: dropping a deferral without `Complete()` cancels
    /// the download.
    struct Candidate {
        id: String,
        tab_id: usize,
        url: String,
        file_name: String,
        headers: Vec<(String, String)>,
        args: ICoreWebView2DownloadStartingEventArgs,
        op: ICoreWebView2DownloadOperation,
        deferral: ICoreWebView2Deferral,
        phase: Phase,
        phase_since: Instant,
        /// Unix timestamp (seconds) when this download candidate started, for freshness checks.
        started_at_secs: i64,
        /// Set when a submit answer is first lost: resolving ends at this instant.
        resolve_deadline: Option<Instant>,
        task_id: Option<String>,
        worker: Option<Worker<Task>>,
        timeout_probe: Option<Arc<Mutex<Option<UnknownTimeoutDecision>>>>,
    }

    /// A document request the page made just now, with the context it carried.
    #[derive(Clone)]
    struct PageRequest {
        at: Instant,
        method: String,
        uri: String,
        cookie: String,
        referer: String,
    }

    struct State {
        config: ServiceConfig,
        client: Arc<Client>,
        journal: Journal,
        requests: VecDeque<PageRequest>,
        candidates: Vec<Candidate>,
        webviews: BTreeMap<usize, (HWND, ICoreWebView2)>,
        next_poll: Instant,
        /// A real click in flight: its arrival flag and the request count before it.
        click: Option<(Arc<AtomicI32>, usize, POINT)>,
        tasks: Vec<Task>,
        /// The service answered a list call at least once.
        tasks_known: bool,
        available: bool,
        error: String,
        list_worker: Option<Worker<Vec<Task>>>,
        next_list_poll: Instant,
        /// Stopped after the service was unreachable; resumed on open, refresh or new submit.
        poll_stopped: bool,
        panel_open: bool,
        unread: UnreadTracker,
        user_agent: String,
        /// The task this process submitted most recently, for scripts that
        /// mean "the download I just started" rather than a panel row.
        last_task: Option<String>,
        /// A pause, resume or cancel asked for "the download I just started"
        /// before there was one; it is carried out when the next one is submitted.
        pending_control: Option<String>,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    /// Set by worker threads when a control call ended: the list is read again.
    static REFRESH: AtomicI32 = AtomicI32::new(0);

    fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
        STATE.with(|cell| cell.borrow_mut().as_mut().map(f))
    }

    /// What the toolbar button and the quick panel show right now.
    pub fn snapshot() -> Panel {
        with(|state| Panel {
            available: state.available,
            open: state.panel_open,
            unread: state.unread.unread(),
            tasks: state.tasks.clone(),
            error: state.error.clone(),
        })
        .unwrap_or_else(|| Panel {
            available: false,
            open: false,
            unread: false,
            tasks: Vec::new(),
            error: String::new(),
        })
    }

    /// The same, as evidence for tests.
    pub fn evidence() -> Value {
        panel_evidence(&snapshot())
    }

    pub fn set_panel_open(open: bool) {
        with(|state| {
            state.panel_open = open;
            if open {
                state.unread.on_panel_opened(&state.tasks);
                state.poll_stopped = false;
                state.next_list_poll = Instant::now();
            }
        });
    }

    /// The task this process submitted most recently, and its state as the
    /// panel knows it.
    pub fn last_task() -> Option<(String, Option<String>)> {
        with(|state| {
            let id = state.last_task.clone()?;
            let known = state
                .tasks
                .iter()
                .find(|task| task.task_id == id)
                .map(|task| task.state.clone());
            Some((id, known))
        })
        .flatten()
    }

    /// Pause, resume or cancel a task the panel shows.
    pub fn control(task_id: &str, action: &str) -> bool {
        if !matches!(action, "pause" | "resume" | "cancel") {
            return false;
        }
        with(|state| {
            if !state.tasks.iter().any(|task| task.task_id == task_id) {
                return false;
            }
            start_control(state, task_id, action);
            true
        })
        .unwrap_or(false)
    }

    /// The same for the download this process submitted last; asked for before
    /// there is one, it waits for the next submission.
    pub fn control_last(action: &str) {
        if !matches!(action, "pause" | "resume" | "cancel") {
            return;
        }
        with(|state| match &state.last_task {
            Some(task_id) if state.tasks.iter().any(|task| &task.task_id == task_id) => {
                let task_id = task_id.clone();
                start_control(state, &task_id, action);
            }
            _ => state.pending_control = Some(action.to_owned()),
        });
    }

    fn start_control(state: &State, task_id: &str, action: &str) {
        state.journal.append(&JournalEntry {
            download_id: task_id.to_owned(),
            step: "control".to_owned(),
            url: None,
            file_name: None,
            task_id: Some(task_id.to_owned()),
            reason: Some(action.to_owned()),
            at_ms: now_ms(),
        });
        let client = Arc::clone(&state.client);
        let (task_id, action) = (task_id.to_owned(), action.to_owned());
        std::thread::spawn(move || {
            let result = match action.as_str() {
                "pause" => client.pause(&task_id),
                "resume" => client.resume(&task_id),
                _ => client.cancel(&task_id),
            };
            if let Err(error) = &result {
                eprintln!(
                    "auto-scape: download {action} of {task_id} was not carried out: {error:?}"
                );
            }
            REFRESH.store(1, Ordering::SeqCst);
        });
    }

    /// Read the list again on the next tick.
    pub fn refresh() {
        REFRESH.store(1, Ordering::SeqCst);
    }

    /// Ask the desktop host to start an application, or to bring its window
    /// forward when it already runs.
    pub fn open_app(app: &str) -> Result<(), String> {
        crate::app_link::open_app(app)
    }

    /// `AUTOSCAPE_DOWNLOAD_DEBUG=<file>`: one line per event, for diagnosis only.
    fn debug(line: impl std::fmt::Display) {
        if let Ok(path) = std::env::var("AUTOSCAPE_DOWNLOAD_DEBUG") {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(file, "{} {line}", now_ms());
            }
        }
    }

    /// Called from every WebView sync on the UI thread.
    pub fn on_tick() {
        with(|state| {
            let now = Instant::now();
            if let Some((signal, before, _)) = &state.click {
                if state.requests.len() > *before {
                    signal.store(1, Ordering::SeqCst);
                    state.click = None;
                }
            }
            state.requests.retain(|r| {
                now.duration_since(r.at).as_millis() as u64 <= REQUEST_MATCH_WINDOW_MS * 2
            });
            poll_list(state, now);
            if now < state.next_poll {
                return;
            }
            state.next_poll = now + std::time::Duration::from_millis(POLL_EVERY_MS);
            // Drain once so every candidate is stepped once in original order,
            // and any new download added re-entrantly stays at the back.
            let candidates = std::mem::take(&mut state.candidates);
            let mut kept = Vec::with_capacity(candidates.len());
            for mut candidate in candidates {
                if !advance(state, &mut candidate, now) {
                    kept.push(candidate);
                }
            }
            kept.append(&mut state.candidates);
            state.candidates = kept;
        });
    }

    /// Read the task list as often as the panel and the running tasks need it.
    fn poll_list(state: &mut State, now: Instant) {
        let finished = state.list_worker.take();
        if let Some(worker) = finished {
            let result = worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(result) = result {
                match result {
                    Ok(tasks) => {
                        let mut tasks: Vec<Task> = tasks;
                        tasks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                        tasks.truncate(TASKS_KEPT);
                        state.unread.on_list(&tasks, state.panel_open);
                        state.tasks = tasks;
                        state.tasks_known = true;
                        state.available = true;
                        state.poll_stopped = false;
                        state.error.clear();
                    }
                    Err(error) => {
                        state.available = false;
                        state.poll_stopped = true;
                        state.error = match error {
                            CallError::Refused(code) if code != "service_identity_mismatch" => {
                                format!("{SERVICE_UNAVAILABLE}（{code}）")
                            }
                            CallError::Refused(_) => SERVICE_UNAVAILABLE.to_owned(),
                            CallError::Unknown(_) => SERVICE_UNAVAILABLE.to_owned(),
                        };
                    }
                }
            } else {
                // Not answered yet: keep waiting on it.
                state.list_worker = Some(worker);
            }
        }
        if REFRESH.swap(0, Ordering::SeqCst) != 0 {
            state.poll_stopped = false;
            state.next_list_poll = now;
        }
        if state.poll_stopped || state.list_worker.is_some() || now < state.next_list_poll {
            return;
        }
        // Asking the system who listens on the port is not free: it happens
        // when a list read is due, never on every tick.
        let running = state.tasks.iter().any(|task| !task.is_final());
        if !(state.panel_open || running || !state.tasks_known) {
            state.next_list_poll = now + std::time::Duration::from_millis(LIST_POLL_CLOSED_MS);
            return;
        }
        let every = if state.panel_open {
            LIST_POLL_OPEN_MS
        } else {
            LIST_POLL_CLOSED_MS
        };
        state.next_list_poll = now + std::time::Duration::from_millis(every);
        if !state.client.service_identity_matches() {
            state.available = false;
            state.poll_stopped = true;
            state.error = SERVICE_UNAVAILABLE.to_owned();
            return;
        }
        let client = Arc::clone(&state.client);
        state.list_worker = Some(spawn_worker(client, |client| client.list()));
    }

    fn record(state: &State, candidate: &Candidate, step: &str, reason: Option<String>) {
        state.journal.append(&JournalEntry {
            download_id: candidate.id.clone(),
            step: step.to_owned(),
            url: Some(candidate.url.clone()),
            file_name: Some(candidate.file_name.clone()),
            task_id: candidate.task_id.clone(),
            reason,
            at_ms: now_ms(),
        });
    }

    /// Put a task in front of the panel before the next list read confirms it.
    fn show_task(state: &mut State, task: Task) {
        state.unread.note_submitted(&task.task_id);
        state.tasks.retain(|known| known.task_id != task.task_id);
        state.tasks.insert(0, task);
        state.tasks.truncate(TASKS_KEPT);
        state.poll_stopped = false;
        state.next_list_poll = Instant::now();
    }

    unsafe fn read_string(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
        let mut value = PWSTR::null();
        match get(&mut value) {
            Ok(()) => take_pwstr(value),
            Err(_) => String::new(),
        }
    }

    unsafe fn header_of(headers: &ICoreWebView2HttpRequestHeaders, name: &str) -> String {
        let wide = HSTRING::from(name);
        let mut value = PWSTR::null();
        match headers.GetHeader(PCWSTR::from_raw(wide.as_ptr()), &mut value) {
            Ok(()) => take_pwstr(value),
            Err(_) => String::new(),
        }
    }

    fn spawn_worker<T: Send + 'static>(
        client: Arc<Client>,
        job: impl FnOnce(&Client) -> Result<T, CallError> + Send + 'static,
    ) -> Worker<T> {
        let slot: Worker<T> = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&slot);
        std::thread::spawn(move || {
            let result = job(&client);
            if let Ok(mut sink) = sink.lock() {
                *sink = Some(result);
            }
        });
        slot
    }

    fn advance(state: &mut State, candidate: &mut Candidate, now: Instant) -> bool {
        let client = Arc::clone(&state.client);
        let mut finished = false;
        match candidate.phase {
            Phase::Released => {
                let mut state_value = COREWEBVIEW2_DOWNLOAD_STATE(STATE_IN_PROGRESS);
                unsafe {
                    let _ = candidate.op.State(&mut state_value);
                }
                finished = state_value.0 != STATE_IN_PROGRESS
                    || now.duration_since(candidate.phase_since).as_millis() as u64
                        >= RELEASE_WAIT_MS;
                if finished {
                    let outcome = match state_value.0 {
                        STATE_COMPLETED => "finished",
                        STATE_INTERRUPTED => "browser_interrupted",
                        _ => "browser_unconfirmed",
                    };
                    record(state, candidate, outcome, None);
                }
            }
            Phase::Submitting | Phase::Resolving => {
                // Check whether a submit answer already arrived BEFORE enforcing resolve_deadline.
                if let Some(result) = take_result(candidate) {
                    match result {
                        Ok(task) => {
                            candidate.task_id = Some(task.task_id.clone());
                            state.last_task = Some(task.task_id.clone());
                            let pending = state.pending_control.take();
                            record(state, candidate, "submitted", None);
                            show_task(state, task);
                            if let Some(action) = pending {
                                start_control(
                                    state,
                                    &candidate.task_id.clone().unwrap_or_default(),
                                    &action,
                                );
                            }
                            unsafe {
                                let _ = candidate.op.Cancel();
                            }
                            candidate.worker = None;
                            candidate.resolve_deadline = None;
                            candidate.phase = Phase::Cancelling;
                            candidate.phase_since = now;
                            return false;
                        }
                        Err(CallError::Refused(code)) => {
                            candidate.worker = None;
                            release(state, candidate, &format!("refused:{code}"));
                            return false;
                        }
                        Err(CallError::Unknown(_)) => {
                            let deadline = *candidate.resolve_deadline.get_or_insert_with(|| {
                                now + std::time::Duration::from_millis(RESOLVE_LIMIT_MS)
                            });
                            candidate.phase = Phase::Resolving;
                            if now < deadline {
                                let (id, url, target, headers) = submit_parts(state, candidate);
                                candidate.worker = Some(spawn_worker(client, move |client| {
                                    client.submit(&id, &url, &target, &headers)
                                }));
                                candidate.phase_since = now;
                                return false;
                            }
                            // Deadline already reached on fast-failing Err(Unknown): fall through to timeout probe!
                        }
                    }
                }
                if candidate.phase == Phase::Resolving
                    && candidate
                        .resolve_deadline
                        .is_some_and(|deadline| now >= deadline)
                {
                    let target_path = state.config.target_for(&candidate.file_name);
                    // Fast non-blocking local file check first
                    if local_target_freshly_landed(&target_path, candidate.started_at_secs) {
                        record(state, candidate, "submit_unknown_target_exists", None);
                        unsafe {
                            let _ = candidate.op.Cancel();
                        }
                        candidate.worker = None;
                        candidate.resolve_deadline = None;
                        candidate.phase = Phase::Cancelling;
                        candidate.phase_since = now;
                        return false;
                    }
                    // Offload final `/api/list` probe to a background thread (never block UI thread!)
                    let started_at = candidate.started_at_secs;
                    let slot: Arc<Mutex<Option<UnknownTimeoutDecision>>> =
                        Arc::new(Mutex::new(None));
                    let sink = Arc::clone(&slot);
                    let probe_client = Arc::clone(&client);
                    std::thread::spawn(move || {
                        let decision = decide_unknown_timeout_fallback_since(
                            &target_path,
                            &probe_client,
                            started_at,
                        );
                        if let Ok(mut guard) = sink.lock() {
                            *guard = Some(decision);
                        }
                    });
                    candidate.worker = None;
                    candidate.resolve_deadline = None;
                    candidate.timeout_probe = Some(slot);
                    candidate.phase = Phase::ProbingTimeout;
                    candidate.phase_since = now;
                    return false;
                }
                return false;
            }
            Phase::ProbingTimeout => {
                let decision = candidate.timeout_probe.as_ref().and_then(|slot| {
                    slot.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .take()
                });
                let Some(decision) = decision else {
                    return false;
                };
                candidate.timeout_probe = None;
                match decision {
                    UnknownTimeoutDecision::CancelBrowserTargetExists => {
                        record(state, candidate, "submit_unknown_target_exists", None);
                        unsafe {
                            let _ = candidate.op.Cancel();
                        }
                        candidate.phase = Phase::Cancelling;
                        candidate.phase_since = now;
                    }
                    UnknownTimeoutDecision::CancelBrowserTaskConfirmed(task) => {
                        candidate.task_id = Some(task.task_id.clone());
                        state.last_task = Some(task.task_id.clone());
                        let pending = state.pending_control.take();
                        record(state, candidate, "submit_unknown_confirmed_via_list", None);
                        show_task(state, task);
                        if let Some(action) = pending {
                            start_control(
                                state,
                                &candidate.task_id.clone().unwrap_or_default(),
                                &action,
                            );
                        }
                        unsafe {
                            let _ = candidate.op.Cancel();
                        }
                        candidate.phase = Phase::Cancelling;
                        candidate.phase_since = now;
                    }
                    UnknownTimeoutDecision::ReleaseToBrowser => {
                        record(
                            state,
                            candidate,
                            "submit_unknown",
                            Some("service_unreachable".to_owned()),
                        );
                        release(state, candidate, "service_unavailable");
                        return true;
                    }
                }
            }
            Phase::Cancelling => {
                let mut state_value = COREWEBVIEW2_DOWNLOAD_STATE(STATE_IN_PROGRESS);
                let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON(0);
                unsafe {
                    let _ = candidate.op.State(&mut state_value);
                    let _ = candidate.op.InterruptReason(&mut reason);
                }
                if state_value.0 == STATE_INTERRUPTED && reason.0 == REASON_USER_CANCELED {
                    record(state, candidate, "browser_cancelled", None);
                    unsafe {
                        let _ = candidate.deferral.Complete();
                    }
                    finished = true;
                } else if state_value.0 == STATE_COMPLETED
                    || now.duration_since(candidate.phase_since).as_millis() as u64
                        >= CANCEL_WAIT_MS
                {
                    // The browser finished first, or never reported its end.
                    let browser_finished = state_value.0 == STATE_COMPLETED;
                    record(
                        state,
                        candidate,
                        if browser_finished {
                            "browser_completed"
                        } else {
                            "cancel_unconfirmed"
                        },
                        None,
                    );
                    if browser_finished {
                        // The file is on disk twice over unless the service stops.
                        if let Some(task_id) = candidate.task_id.clone() {
                            spawn_worker(client, move |client| client.cancel(&task_id).map(|_| ()));
                        }
                    }
                    unsafe {
                        let _ = candidate.deferral.Complete();
                    }
                    finished = true;
                }
            }
        }
        finished
    }

    fn submit_parts(
        state: &State,
        candidate: &Candidate,
    ) -> (String, String, String, Vec<(String, String)>) {
        let mut headers = candidate.headers.clone();
        if !headers.iter().any(|(name, _)| name == "user-agent") && !state.user_agent.is_empty() {
            headers.push(("user-agent".to_owned(), state.user_agent.clone()));
        }
        (
            candidate.id.clone(),
            candidate.url.clone(),
            state
                .config
                .target_for(&candidate.file_name)
                .to_string_lossy()
                .into_owned(),
            headers,
        )
    }

    fn take_result(candidate: &mut Candidate) -> Option<Result<Task, CallError>> {
        let worker = candidate.worker.as_ref()?;
        // A poisoned worker never answers: report an unknown outcome instead of waiting forever.
        let mut guard = worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    }

    /// Let the browser finish the download itself, into the download directory.
    /// The event stays handled: WebView2's own flow would ignore the host path.
    fn release(state: &mut State, candidate: &mut Candidate, reason: &str) {
        unsafe {
            let _ = candidate.args.SetHandled(true);
            let _ = candidate.deferral.Complete();
        }
        record(state, candidate, "released", Some(reason.to_owned()));
        candidate.phase = Phase::Released;
        candidate.phase_since = Instant::now();
    }

    /// One tab's WebView is going away with its transfer: its undecided
    /// downloads end here, the others keep theirs.
    pub fn forget_tab(tab_id: usize) {
        let removed: Vec<Candidate> = with(|state| {
            let mut kept = Vec::new();
            let mut removed = Vec::new();
            for candidate in state.candidates.drain(..) {
                if candidate.tab_id == tab_id {
                    removed.push(candidate);
                } else {
                    kept.push(candidate);
                }
            }
            state.candidates = kept;
            state.webviews.remove(&tab_id);
            removed
        })
        .unwrap_or_default();
        with(|state| {
            for candidate in &removed {
                if candidate.phase != Phase::Released {
                    record(
                        state,
                        candidate,
                        "interrupted",
                        Some("webview_closed".to_owned()),
                    );
                }
            }
        });
        // Dropping a deferral without `Complete()` cancels its transfer. A task
        // the service already took over keeps running there, as any task would.
        drop(removed);
    }

    /// The WebView is going away with its transfer; note it and stop tracking.
    pub fn on_webviews_closing() {
        with(|state| {
            for candidate in &state.candidates {
                if candidate.phase != Phase::Released {
                    record(
                        state,
                        candidate,
                        "interrupted",
                        Some("webview_closed".to_owned()),
                    );
                }
            }
            // Dropping a deferral without `Complete()` cancels its transfer.
            state.candidates.clear();
            state.webviews.clear();
        });
    }

    /// The document request that produced the download, with its context.
    fn request_of(state: &State, url: &str, now: Instant) -> Option<PageRequest> {
        state
            .requests
            .iter()
            .rev()
            .find(|r| {
                r.uri == url
                    && now.duration_since(r.at).as_millis() as u64 <= REQUEST_MATCH_WINDOW_MS
            })
            .cloned()
    }

    /// 128 bits from the operating system generator: not derivable from the
    /// clock or the process id.
    fn mint_id() -> String {
        let mut bytes = [0u8; 16];
        unsafe {
            if BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                2,
            ) != 0
            {
                // Unreachable in practice; keep ids unpredictable rather than empty.
                use std::hash::{BuildHasher, Hasher};
                let keys = std::collections::hash_map::RandomState::new();
                for (index, slot) in bytes.chunks_mut(8).enumerate() {
                    let mut hasher = keys.build_hasher();
                    hasher.write_u64(index as u64);
                    slot.copy_from_slice(&hasher.finish().to_le_bytes());
                }
            }
        }
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    fn io_error(error: std::io::Error) -> windows::core::Error {
        windows::core::Error::new(
            windows::core::HRESULT::from_win32(error.raw_os_error().unwrap_or(0) as u32),
            error.to_string(),
        )
    }

    unsafe fn on_download_starting(
        state: &mut State,
        tab_id: usize,
        args: &ICoreWebView2DownloadStartingEventArgs,
    ) {
        let Ok(op) = args.DownloadOperation() else {
            return;
        };
        let uri = read_string(|p| op.Uri(p));
        let now = Instant::now();
        let request = request_of(state, &uri, now);
        let method = request.as_ref().map(|r| r.method.as_str());
        let disposition = read_string(|p| op.ContentDisposition(p));
        let file_name = sanitize_file_name(Some(disposition.as_str()), &uri);
        let target = state.config.target_for(&file_name);
        let Ok(deferral) = args.GetDeferral() else {
            return;
        };
        // The browser writes into the download directory, and WebView2's own
        // download UI stays out of it: the host path decides what happens.
        let setup = (|| -> windows::core::Result<()> {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(io_error)?;
            }
            let wide = HSTRING::from(native_path(&target));
            args.SetResultFilePath(PCWSTR::from_raw(wide.as_ptr()))?;
            args.SetHandled(true)
        })();
        if setup.is_err() {
            let _ = args.SetHandled(false);
            let _ = deferral.Complete();
            return;
        }
        let headers = match &request {
            Some(r) if r.cookie.is_empty() && r.referer.is_empty() => Vec::new(),
            Some(r) => {
                let mut headers = Vec::new();
                if !r.cookie.is_empty() {
                    headers.push(("cookie".to_owned(), r.cookie.clone()));
                }
                if !r.referer.is_empty() {
                    headers.push(("referer".to_owned(), r.referer.clone()));
                }
                headers
            }
            None => Vec::new(),
        };
        let started_at_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut candidate = Candidate {
            id: mint_id(),
            tab_id,
            url: uri.clone(),
            file_name: file_name.clone(),
            headers,
            args: args.clone(),
            op,
            deferral,
            phase: Phase::Submitting,
            phase_since: now,
            started_at_secs,
            resolve_deadline: None,
            task_id: None,
            worker: None,
            timeout_probe: None,
        };
        state.journal.append(&JournalEntry {
            download_id: candidate.id.clone(),
            step: "seen".to_owned(),
            url: Some(uri.clone()),
            file_name: Some(file_name.clone()),
            task_id: None,
            reason: Some(format!(
                "context:cookie={}",
                candidate.headers.iter().any(|(name, _)| name == "cookie")
            )),
            at_ms: now_ms(),
        });
        if !is_eligible(&uri, method) {
            // Not a plain GET the service could repeat: the browser keeps it.
            state.journal.append(&JournalEntry {
                download_id: candidate.id.clone(),
                step: "skipped".to_owned(),
                url: Some(uri),
                file_name: Some(file_name),
                task_id: None,
                reason: Some(format!(
                    "not_a_plain_get:{}",
                    method.unwrap_or("no_matching_request")
                )),
                at_ms: now_ms(),
            });
            unsafe {
                let _ = candidate.deferral.Complete();
            }
            candidate.phase = Phase::Released;
            candidate.phase_since = Instant::now();
            state.candidates.push(candidate);
            return;
        }
        // The service at the address is not the one the host vouched for: it
        // would only be refused, so the browser keeps the download.
        if !state.client.service_identity_matches() {
            release(state, &mut candidate, "service_identity_mismatch");
        } else {
            let client = Arc::clone(&state.client);
            let (id, url, target, headers) = submit_parts(state, &candidate);
            candidate.worker = Some(spawn_worker(client, move |client| {
                client.submit(&id, &url, &target, &headers)
            }));
        }
        state.candidates.push(candidate);
    }

    /// Bring the front end up when the application starts, before any page
    /// exists: the task list does not depend on a web view.
    pub fn start() {
        STATE.with(|cell| {
            let mut guard = cell.borrow_mut();
            if guard.is_none() {
                let Some(config) = ServiceConfig::from_env() else {
                    return;
                };
                let Ok(client) = Client::new(&config) else {
                    return;
                };
                let journal = Journal::open(
                    &crate::browser_shell::autoscape_config_root()
                        .unwrap_or_else(|| std::env::temp_dir()),
                );
                if std::env::var("AUTOSCAPE_DOWNLOAD_DEBUG").is_ok() {
                    debug(format!(
                        "service {} pid {}",
                        config.daemon_url, config.service_pid
                    ));
                }
                *guard = Some(State {
                    config,
                    client: Arc::new(client),
                    journal,
                    requests: VecDeque::new(),
                    candidates: Vec::new(),
                    webviews: BTreeMap::new(),
                    next_poll: Instant::now(),
                    click: None,
                    tasks: Vec::new(),
                    tasks_known: false,
                    available: true,
                    error: String::new(),
                    list_worker: None,
                    next_list_poll: Instant::now(),
                    poll_stopped: false,
                    panel_open: false,
                    unread: UnreadTracker::default(),
                    user_agent: String::new(),
                    last_task: None,
                    pending_control: None,
                });
            }
        });
    }

    /// Attach the download events of one web view.
    pub fn install(tab_id: usize, _host: HWND, webview_hwnd: HWND, webview: &ICoreWebView2) {
        start();
        STATE.with(|cell| {
            let mut guard = cell.borrow_mut();
            let Some(state) = guard.as_mut() else { return };
            state
                .webviews
                .insert(tab_id, (webview_hwnd, webview.clone()));
            if let Err(error) = unsafe { attach(webview, tab_id) } {
                debug(format!("attach failed: {error}"));
                eprintln!("auto-scape: downloads not attached: {error}");
            }
        });
    }

    unsafe fn attach(webview: &ICoreWebView2, tab_id: usize) -> windows::core::Result<()> {
        let mut token = 0i64;
        let requested = WebResourceRequestedEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            unsafe {
                let request = args.Request()?;
                let method = read_string(|p| request.Method(p));
                let uri = read_string(|p| request.Uri(p));
                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
                args.ResourceContext(&mut context)?;
                // Only the document request itself qualifies a download.
                if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                    let (cookie, referer) = match request.Headers() {
                        Ok(headers) => (
                            header_of(&headers, "Cookie"),
                            header_of(&headers, "Referer"),
                        ),
                        Err(_) => (String::new(), String::new()),
                    };
                    with(|state| {
                        state.requests.push_back(PageRequest {
                            at: Instant::now(),
                            method: method.clone(),
                            uri: uri.clone(),
                            cookie,
                            referer,
                        });
                        // Bounded like the match window.
                        while state.requests.len() > 64 {
                            state.requests.pop_front();
                        }
                    });
                }
                Ok(())
            }
        }));
        webview.add_WebResourceRequested(&requested, &mut token)?;
        let filter = HSTRING::from("*");
        webview.AddWebResourceRequestedFilter(
            PCWSTR::from_raw(filter.as_ptr()),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;

        let starting = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            let _ = with(|state| on_download_starting(state, tab_id, &args));
            Ok(())
        }));
        let webview4 = webview.cast::<ICoreWebView2_4>()?;
        webview4.add_DownloadStarting(&starting, &mut token)?;

        // The browser's own user agent, for the service to fetch as the page did.
        let wide = HSTRING::from("navigator.userAgent");
        let agent = ExecuteScriptCompletedHandler::create(Box::new(|hr, out| {
            if hr.is_err() {
                return Ok(());
            }
            let raw = out.to_string();
            let agent = serde_json::from_str::<String>(&raw).unwrap_or_default();
            if !agent.is_empty() {
                with(|state| state.user_agent = agent);
            }
            Ok(())
        }));
        let _ = webview.ExecuteScript(PCWSTR::from_raw(wide.as_ptr()), &agent);
        Ok(())
    }

    /// Script hook: a real mouse click on the centre of `selector`.
    pub fn real_click(selector: &str) -> bool {
        let selector_json = serde_json::to_string(selector).unwrap_or_else(|_| "null".to_owned());
        let script = format!(
            "(()=>{{const e=document.querySelector({selector_json});if(!e)return null;const r=e.getBoundingClientRect();const x=r.left+r.width/2,y=r.top+r.height/2;const at=document.elementFromPoint(x,y);return [x,y,window.devicePixelRatio,at?1:0]}})()"
        );
        let ready = with(|state| {
            let (host, webview) = state.webviews.values().next()?.clone();
            let handler = ExecuteScriptCompletedHandler::create(Box::new(move |hr, out| {
                if hr.is_err() {
                    return Ok(());
                }
                let raw = out.to_string();
                let center: Vec<f64> = serde_json::from_str(&raw).unwrap_or_default();
                let (Some(x), Some(y)) = (center.first().copied(), center.get(1).copied()) else {
                    return Ok(());
                };
                if center.last() == Some(&0.0) {
                    // Nothing is at that point: the element is covered or scrolled out.
                    return Ok(());
                }
                let root = unsafe { GetAncestor(host, GA_ROOT) };
                // CSS pixels of the page, scaled like the host window's own coordinates.
                let scale = center
                    .get(2)
                    .copied()
                    .unwrap_or(1.0)
                    .max(unsafe { GetDpiForWindow(host) } as f64 / 96.0);
                let mut point = POINT {
                    x: (x * scale) as i32,
                    y: (y * scale) as i32,
                };
                unsafe {
                    let _ = ClientToScreen(host, &mut point);
                }
                // Keep the click point relative to the top-level window, which is
                // moved away from shell surfaces that sit in the screen's corner.
                let offset = unsafe {
                    let mut rect = Default::default();
                    let _ = GetWindowRect(root, &mut rect);
                    (point.x - rect.left, point.y - rect.top)
                };
                // The clicks and the waits run off the UI thread: WebView2 cannot
                // process input while this callback blocks the message loop.
                let arrived = Arc::new(AtomicI32::new(0));
                with(|state| {
                    state.click = Some((Arc::clone(&arrived), state.requests.len(), point));
                });
                let signal = Arc::clone(&arrived);
                let host_raw = host.0 as isize;
                let root_raw = root.0 as isize;
                std::thread::spawn(move || {
                    let (host, root) = (HWND(host_raw as _), HWND(root_raw as _));
                    for _attempt in 0..6 {
                        if signal.load(Ordering::SeqCst) != 0 {
                            break;
                        }
                        unsafe {
                            // A real click lands on whatever is under the cursor.
                            let _ = SetWindowPos(
                                root,
                                Some(HWND_TOPMOST),
                                1100,
                                900,
                                0,
                                0,
                                SWP_NOSIZE | SWP_SHOWWINDOW,
                            );
                            let _ = SetForegroundWindow(root);
                            let mut rect = Default::default();
                            let _ = GetWindowRect(root, &mut rect);
                            let target = POINT {
                                x: rect.left + offset.0,
                                y: rect.top + offset.1,
                            };
                            let _ = SetCursorPos(target.x, target.y);
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            let hit = WindowFromPoint(target);
                            if hit != host && GetAncestor(hit, GA_ROOT) != root {
                                // Another window is under the cursor: try again shortly.
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                continue;
                            }
                            let input = |flags| INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx: 0,
                                        dy: 0,
                                        mouseData: 0,
                                        dwFlags: flags,
                                        time: 0,
                                        dwExtraInfo: 0,
                                    },
                                },
                            };
                            let down = input(MOUSEEVENTF_LEFTDOWN);
                            let _ = SendInput(&[down], std::mem::size_of::<INPUT>() as i32);
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            let up = input(MOUSEEVENTF_LEFTUP);
                            let _ = SendInput(&[up], std::mem::size_of::<INPUT>() as i32);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(900));
                    }
                });
                Ok(())
            }));
            let wide = HSTRING::from(script.as_str());
            Some(
                unsafe { webview.ExecuteScript(PCWSTR::from_raw(wide.as_ptr()), &handler) }.is_ok(),
            )
        });
        ready.flatten().unwrap_or(false)
    }
}
