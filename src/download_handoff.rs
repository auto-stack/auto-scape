//! Browser download handoff to AutoGet (AutoScape PLAN-015).
//!
//! A page download that a plain HTTP(S) GET can re-fetch becomes a candidate.
//! While the user decides, the browser keeps its own transfer (a WebView2
//! deferral does not pause it); on acceptance the browser download is
//! cancelled and observed to end before AutoGet is told to confirm. Every
//! step is appended to a journal so a restart can ask AutoGet who owns the
//! transfer. The service contract is AutoGet PLAN-007 (`autoscape.handoff/1`).
//!
//! Platform split: file names, the journal and the client are plain Rust;
//! the WebView2 state machine lives in the Windows block below.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const INTERFACE_VERSION: &str = "downloads.fpack/1";
/// How long the prompt may stay open before the browser download continues.
pub const DECISION_DEADLINE_MS: u64 = 30_000;
/// How long the host waits for the cancelled browser download to report its end.
pub const CANCEL_WAIT_MS: u64 = 2_000;
/// A download event is tied to the request seen shortly before it.
const REQUEST_MATCH_WINDOW_MS: u64 = 5_000;
/// Polling spacing of the worker results, in UI ticks' time.
const POLL_EVERY_MS: u64 = 20;
/// How long a lost confirm answer is retried through `get` before giving up.
const RESOLVE_LIMIT_MS: u64 = 60_000;
/// How long a download handed back to the browser is kept after it was released.
const RELEASE_WAIT_MS: u64 = 10 * 60_000;
const MAX_FILE_NAME_CHARS: usize = 120;

/// Managed configuration delivered to the AutoScape process by the desktop host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffConfig {
    pub daemon_url: String,
    pub cred: String,
    pub dir: PathBuf,
}

impl HandoffConfig {
    /// `None` disables the handoff: downloads stay with the browser untouched.
    pub fn from_env() -> Option<Self> {
        let daemon_url = std::env::var("AUTO_GET_DAEMON")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| is_loopback_daemon_url(v))?;
        let cred = std::env::var("AUTOGET_HANDOFF_CRED")
            .ok()
            .filter(|c| !c.trim().is_empty())?;
        let dir = match std::env::var("AUTOSCAPE_HANDOFF_DIR") {
            Ok(dir) if !dir.trim().is_empty() => PathBuf::from(dir),
            _ => default_dir(),
        };
        Some(Self { daemon_url, cred, dir })
    }

    pub fn target_for(&self, file_name: &str) -> PathBuf {
        self.dir.join(file_name)
    }
}

/// Exactly `http://127.0.0.1:<port>`: no userinfo, host or path that a URL
/// parser could read differently, so the credential never leaves the machine.
fn is_loopback_daemon_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("http://127.0.0.1:") else { return false };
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
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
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
    let marker = if lower.contains("filename*=") { "filename*=" } else { "filename=" };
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

/// One line of the handoff journal. Steps, in order for one download:
/// `seen` → (`released` | `prepared`) → (`browser_cancelled` | `browser_completed`
/// | `cancel_unconfirmed`) → `confirmed` | `closed` | `confirm_unknown`.
/// A restart writes `recovered_confirmed` or `recovered_closed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub handoff_id: String,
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
            path: config_root.join("download-handoff.jsonl"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, entry: &JournalEntry) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let line = serde_json::to_string(entry).unwrap_or_default();
        let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return;
        };
        use std::io::Write;
        // One write: the UI thread and the recovery thread both append here.
        let mut bytes = line.into_bytes();
        bytes.push(b'\n');
        let _ = file.write_all(&bytes);
        let _ = file.flush();
    }

    /// Every readable line, in file order.
    pub fn read_all(&self) -> Vec<JournalEntry> {
        std::fs::read_to_string(&self.path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The newest entry of each handoff, in first-seen order.
    pub fn latest(&self) -> Vec<JournalEntry> {
        let mut order: Vec<String> = Vec::new();
        let mut latest: Vec<JournalEntry> = Vec::new();
        for entry in self.read_all() {
            match order.iter().position(|id| *id == entry.handoff_id) {
                Some(index) => latest[index] = entry,
                None => {
                    order.push(entry.handoff_id.clone());
                    latest.push(entry);
                }
            }
        }
        latest
    }
}

/// The service answered with a 4xx: a named refusal that will not change on retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// Transport failure or a 5xx: the service may or may not have acted.
    Unknown(String),
    /// The service refused by name (`handoff_expired`, `handoff_not_found`, ...).
    Refused(String),
}

pub struct Client {
    daemon_url: String,
    cred: String,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn new(config: &HandoffConfig) -> Result<Self, String> {
        let http = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            daemon_url: config.daemon_url.clone(),
            cred: config.cred.clone(),
            http,
        })
    }

    fn call(&self, op: &str, body: Value) -> Result<Value, CallError> {
        let url = format!("{}/api/handoff/{}", self.daemon_url, op);
        let response = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .map_err(|e| CallError::Unknown(e.to_string()))?;
        let status = response.status().as_u16();
        let data: Value = response
            .json()
            .map_err(|e| CallError::Unknown(e.to_string()))?;
        if status == 200 {
            return Ok(data["handoff"].clone());
        }
        let code = data["error"]
            .as_str()
            .unwrap_or("unknown_error")
            .to_owned();
        if (400..500).contains(&status) {
            Err(CallError::Refused(code))
        } else {
            Err(CallError::Unknown(code))
        }
    }

    fn envelope(&self, handoff_id: &str) -> Value {
        json!({ "interface_version": INTERFACE_VERSION, "cred": self.cred, "handoff_id": handoff_id })
    }

    pub fn prepare(
        &self,
        handoff_id: &str,
        url: &str,
        target: &str,
        known_size: Option<u64>,
    ) -> Result<Value, CallError> {
        let mut body = self.envelope(handoff_id);
        body["url"] = json!(url);
        body["target"] = json!(target);
        if let Some(size) = known_size {
            body["known_size"] = json!(size);
        }
        self.call("prepare", body)
    }

    pub fn confirm(&self, handoff_id: &str) -> Result<Value, CallError> {
        self.call("confirm", self.envelope(handoff_id))
    }

    pub fn get(&self, handoff_id: &str) -> Result<Value, CallError> {
        self.call("get", self.envelope(handoff_id))
    }

    pub fn abandon(&self, handoff_id: &str) -> Result<Value, CallError> {
        self.call("abandon", self.envelope(handoff_id))
    }
}

/// A path spelled with the platform's own separator: WebView2's download
/// target is passed as a literal string and mixed separators are not accepted.
pub fn native_path(path: &Path) -> String {
    use std::path::Component;
    const SEP: char = '\\';
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => parts.push(prefix.as_os_str().to_string_lossy().into_owned()),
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

/// After a restart, the steps whose outcome the host never learned.
pub fn unresolved_steps() -> &'static [&'static str] {
    &["prepared", "browser_cancelled", "confirm_unknown"]
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub mod platform {
    use super::*;

    pub fn install(_tab_id: usize, _host: *mut std::ffi::c_void, _webview: *mut std::ffi::c_void) {}
    pub fn on_tick() {}
    pub fn on_webviews_closing() {}
    pub fn real_click(_selector: &str) {}
    pub fn answer(_accept: bool) -> bool {}
}

/// Script wait: the journal holds `step`, and when `size` is given the file
/// named on that line exists in the handoff directory with exactly that size.
pub fn journal_wait(config_root: &Path, step: &str, size: Option<u64>) -> bool {
    let journal = Journal::open(config_root);
    let latest = journal.latest();
    latest.into_iter().any(|entry| {
        entry.step == step
            && size.is_none_or(|expected| {
                entry.file_name.as_deref().is_some_and(|name| {
                    std::fs::metadata(HandoffConfig::from_env().map(|c| c.target_for(name)).unwrap_or_default())
                        .map(|meta| meta.len() == expected)
                        .unwrap_or(false)
                })
            })
    })
}

/// Settle journal entries a previous process left unresolved. The browser
/// side is gone by then, so only the service can say who owns the task, and
/// only a recorded `browser_cancelled` proves the browser is not still
/// transferring: with that proof a still-prepared intent is confirmed, since
/// AutoGet is then the only party able to finish the download.
pub fn recover(config: &HandoffConfig, journal: &Journal) -> usize {
    let Ok(client) = Client::new(config) else {
        return 0;
    };
    let history = journal.read_all();
    let mut settled = 0;
    for entry in journal.latest() {
        if !unresolved_steps().contains(&entry.step.as_str()) {
            continue;
        }
        let browser_stopped = history
            .iter()
            .any(|e| e.handoff_id == entry.handoff_id && e.step == "browser_cancelled");
        let mut view = match client.get(&entry.handoff_id) {
            Ok(view) => Some(view),
            Err(CallError::Refused(code)) => Some(json!({"state": "closed", "reason": code})),
            Err(CallError::Unknown(_)) => None,
        };
        if view.as_ref().is_some_and(|view| view["state"] == "prepared") {
            view = if !browser_stopped {
                // No proof the browser stopped: nobody may start a second transfer.
                let _ = client.abandon(&entry.handoff_id);
                Some(json!({"state": "closed", "reason": "browser_transfer_unknown"}))
            } else {
                match client.confirm(&entry.handoff_id) {
                    Ok(view) => Some(view),
                    Err(CallError::Refused(code)) => Some(json!({"state": "closed", "reason": code})),
                    Err(CallError::Unknown(_)) => {
                        // The answer is lost again: leave the entry for the next start.
                        None
                    }
                }
            };
        }
        let Some(view) = view else { continue };
        let confirmed = view["state"] == "confirmed";
        journal.append(&JournalEntry {
            handoff_id: entry.handoff_id.clone(),
            step: if confirmed { "recovered_confirmed" } else { "recovered_closed" }.to_owned(),
            url: entry.url.clone(),
            file_name: entry.file_name.clone(),
            task_id: if confirmed { view["task_id"].as_str().map(str::to_owned) } else { None },
            reason: view["reason"].as_str().map(str::to_owned),
            at_ms: now_ms(),
        });
        settled += 1;
    }
    settled
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("p015-unit-").tempdir().unwrap()
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn p015_v05_file_names_carry_no_path_or_reserved_characters() {
        assert_eq!(sanitize_file_name(Some(r#"attachment; filename="a b.zip""#), "http://h/x"), "a b.zip");
        assert_eq!(sanitize_file_name(Some("attachment; filename=report(1).bin; size=9"), "http://h/x"), "report(1).bin");
        assert_eq!(sanitize_file_name(Some(r#"attachment; filename*=UTF-8''%E6%8A%A5%E5%91%8A.bin"#), "http://h/x"), "报告.bin");
        assert_eq!(sanitize_file_name(None, "http://h/dir/tool%20v2.exe?x=1#y"), "tool v2.exe");
        assert_eq!(sanitize_file_name(Some(r#"attachment; filename="..evil: name.""#), "http://h/x"), "evil_ name");
        assert_eq!(sanitize_file_name(None, "http://h/"), "download");
        assert_eq!(sanitize_file_name(None, "http://h/..."), "download");
        let hostile = sanitize_file_name(Some(r#"attachment; filename="..\..\x""#), "http://h/x");
        assert!(!hostile.contains('\\') && !hostile.contains('/'), "{hostile}");
        assert_eq!(sanitize_file_name(None, &format!("http://h/{}", "x".repeat(400))), "x".repeat(MAX_FILE_NAME_CHARS));
    }

    #[test]
    fn p015_v05_daemon_address_must_be_exactly_loopback() {
        assert!(is_loopback_daemon_url("http://127.0.0.1:17854"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:0"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:65536"));
        // A URL parser would read the part after "@" as the host.
        assert!(!is_loopback_daemon_url("http://127.0.0.1:@evil.example:8080"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:8080@evil.example"));
        assert!(!is_loopback_daemon_url("http://127.0.0.1:8080/"));
        assert!(!is_loopback_daemon_url("http://localhost:17854"));
        assert!(!is_loopback_daemon_url("https://127.0.0.1:17854"));
    }

    #[test]
    fn p015_v05_reserved_device_names_are_prefixed() {
        assert_eq!(sanitize_file_name(None, "http://h/CON"), "_CON");
        assert_eq!(sanitize_file_name(None, "http://h/nul.txt"), "_nul.txt");
        assert_eq!(sanitize_file_name(None, "http://h/COM1.zip"), "_COM1.zip");
        assert_eq!(sanitize_file_name(None, "http://h/console.txt"), "console.txt");
    }

    #[test]
    fn p015_v05_only_plain_http_gets_are_eligible() {
        assert!(is_eligible("https://example.invalid/a.bin", Some("GET")));
        assert!(!is_eligible("https://example.invalid/a.bin", Some("POST")));
        assert!(!is_eligible("https://example.invalid/a.bin", None));
        assert!(!is_eligible("blob:http://h/uuid", Some("GET")));
        assert!(!is_eligible("data:application/octet-stream;base64,AA==", Some("GET")));
    }

    #[test]
    fn p015_v05_journal_keeps_the_newest_step_of_each_handoff() {
        let home = temp_home();
        let journal = Journal::open(home.path());
        assert!(journal.latest().is_empty());
        for (id, step) in [("a", "seen"), ("b", "seen"), ("a", "prepared"), ("a", "confirmed"), ("b", "released")] {
            journal.append(&JournalEntry {
                handoff_id: id.to_owned(),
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
            .map(|e| (e.handoff_id, e.step))
            .collect();
        assert_eq!(
            latest,
            [("a".to_owned(), "confirmed".to_owned()), ("b".to_owned(), "released".to_owned())]
        );
        assert_eq!(journal.read_all().len(), 5);
    }

    #[test]
    fn p015_v05_without_managed_configuration_the_handoff_is_off() {
        // Environment variables are process-wide; this test owns them for its duration.
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::remove_var("AUTOGET_HANDOFF_CRED");
        assert_eq!(HandoffConfig::from_env(), None);
        std::env::set_var("AUTO_GET_DAEMON", "http://127.0.0.1:17854");
        assert_eq!(HandoffConfig::from_env(), None, "an address without a credential stays off");
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::set_var("AUTOGET_HANDOFF_CRED", "c".repeat(64));
        assert_eq!(HandoffConfig::from_env(), None, "a credential without a loopback address stays off");
        std::env::set_var("AUTO_GET_DAEMON", "http://192.168.1.9:17854");
        assert_eq!(HandoffConfig::from_env(), None, "non-loopback addresses are refused");
        std::env::set_var("AUTO_GET_DAEMON", "http://127.0.0.1:17854");
        let config = HandoffConfig::from_env().expect("address and credential enable the handoff");
        assert_eq!(config.target_for("a.bin"), default_dir().join("a.bin"));
        std::env::remove_var("AUTO_GET_DAEMON");
        std::env::remove_var("AUTOGET_HANDOFF_CRED");
    }

    /// One-shot HTTP endpoint answering handoff calls like the service.
    /// Each view is `(handoff_id, state)` or `(handoff_id, error_code)`.
    fn service_with(views: Vec<(&'static str, &'static str)>) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = std::thread::spawn(move || {
            for (id, state) in views {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                let (status, body) = match state {
                    "confirmed" => (
                        200,
                        json!({"ok": true, "handoff": {"handoff_id": id, "state": "confirmed", "task_id": "tsk_x"}}),
                    ),
                    "prepared" => (
                        200,
                        json!({"ok": true, "handoff": {"handoff_id": id, "state": "prepared", "task_id": null}}),
                    ),
                    "handoff_not_found" => (404, json!({"error": state})),
                    "internal" => (500, json!({"error": state})),
                    other => (409, json!({"error": other})),
                };
                let body = body.to_string();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (url, handle)
    }

    fn config_for(url: String) -> HandoffConfig {
        HandoffConfig { daemon_url: url, cred: "c".repeat(64), dir: PathBuf::from("out") }
    }

    #[test]
    fn p015_v05_recovery_asks_the_service_and_journals_the_answer() {
        let home = temp_home();
        let journal = Journal::open(home.path());
        for (id, step) in [
            ("done", "confirmed"),
            ("ask1", "prepared"),
            ("ask2", "browser_cancelled"),
            ("ask3", "prepared"),
            ("ask4", "browser_cancelled"),
        ] {
            journal.append(&JournalEntry {
                handoff_id: id.to_owned(),
                step: step.to_owned(),
                url: Some("https://example.invalid/f.bin".to_owned()),
                file_name: Some("f.bin".to_owned()),
                task_id: None,
                reason: None,
                at_ms: 1,
            });
        }
        // One answer per request, in request order:
        // ask1 get · ask2 get · ask2 confirm · ask3 get · ask3 abandon · ask4 get.
        let (url, server) = service_with(vec![
            ("ask1", "confirmed"),
            ("ask2", "prepared"),
            ("ask2", "confirmed"),
            ("ask3", "prepared"),
            ("ask3", "prepared"),
            ("ask4", "handoff_expired"),
        ]);
        assert_eq!(recover(&config_for(url), &journal), 4);
        server.join().unwrap();
        let latest: Vec<(String, String, Option<String>, Option<String>)> = journal
            .latest()
            .into_iter()
            .map(|e| (e.handoff_id, e.step, e.task_id, e.reason))
            .collect();
        assert_eq!(
            latest,
            vec![
                ("done".to_owned(), "confirmed".to_owned(), None, None),
                ("ask1".to_owned(), "recovered_confirmed".to_owned(), Some("tsk_x".to_owned()), None),
                // The browser was seen to stop: AutoGet is the only party left to finish.
                ("ask2".to_owned(), "recovered_confirmed".to_owned(), Some("tsk_x".to_owned()), None),
                // No proof the browser stopped: the intent is closed, nothing starts.
                (
                    "ask3".to_owned(),
                    "recovered_closed".to_owned(),
                    None,
                    Some("browser_transfer_unknown".to_owned()),
                ),
                (
                    "ask4".to_owned(),
                    "recovered_closed".to_owned(),
                    None,
                    Some("handoff_expired".to_owned()),
                ),
            ]
        );
    }

    #[test]
    fn p015_v05_client_separates_named_refusals_from_unknown_outcomes() {
        let (url, server) = service_with(vec![("r1", "handoff_expired"), ("r2", "internal")]);
        let client = Client::new(&config_for(url)).unwrap();
        assert_eq!(client.confirm("r1"), Err(CallError::Refused("handoff_expired".to_owned())));
        assert_eq!(client.confirm("r2"), Err(CallError::Unknown("internal".to_owned())));
        server.join().unwrap();

        let (url, server) = service_with(vec![("p1", "prepared")]);
        let client = Client::new(&config_for(url)).unwrap();
        let view = client.prepare("p1", "https://example.invalid/f.bin", "C:/out/f.bin", Some(7)).unwrap();
        assert_eq!(view["state"], "prepared");
        server.join().unwrap();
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
        DownloadStartingEventHandler, ExecuteScriptCompletedHandler, WebResourceRequestedEventHandler,
        take_pwstr,
    };
    use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect,
        EnumChildWindows, EnumThreadWindows, GetAncestor, GetClassNameW, GetDlgCtrlID, MessageBoxW,
        SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, SetWindowPos, WindowFromPoint, GA_ROOT,
        IDNO, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, HWND_TOPMOST,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
    };

    const BM_CLICK: u32 = 0x00F5;
    const STATE_IN_PROGRESS: i32 = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS.0;
    const STATE_INTERRUPTED: i32 = COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED.0;
    const STATE_COMPLETED: i32 = COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED.0;
    const REASON_USER_CANCELED: i32 = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED.0;

    type Worker = Arc<Mutex<Option<Result<Value, CallError>>>>;
    type PromptThread = Arc<AtomicI32>;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Phase {
        Prompting,
        Preparing,
        Cancelling,
        Confirming,
        Resolving,
        /// Handed back to the browser: kept until its download reaches a final state,
        /// because the event arguments carry the redirected path.
        Released,
    }

    /// One browser download the host is deciding about. `args`, `op` and
    /// `deferral` stay alive until the decision is carried out: dropping a
    /// deferral without `Complete()` cancels the download.
    struct Candidate {
        id: String,
        url: String,
        file_name: String,
        known_size: Option<u64>,
        args: ICoreWebView2DownloadStartingEventArgs,
        op: ICoreWebView2DownloadOperation,
        deferral: ICoreWebView2Deferral,
        phase: Phase,
        phase_since: Instant,
        /// Set when a confirm answer is first lost: resolving ends at this instant.
        resolve_deadline: Option<Instant>,
        prompt_thread: PromptThread,
        decision: Arc<AtomicI32>,
        prompt: Option<std::thread::JoinHandle<()>>,
        worker: Option<Worker>,
    }

    struct State {
        config: HandoffConfig,
        client: Arc<Client>,
        journal: Journal,
        host: HWND,
        requests: VecDeque<(Instant, String, String)>,
        candidates: Vec<Candidate>,
        webviews: BTreeMap<usize, (HWND, ICoreWebView2)>,
        counter: u64,
        next_poll: Instant,
        /// A script answer given before the prompt existed.
        pending_answer: Option<bool>,
        /// A real click in flight: its arrival flag, the request count before it, and the point.
        click: Option<(Arc<AtomicI32>, usize, POINT)>,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
        STATE.with(|cell| cell.borrow_mut().as_mut().map(f))
    }

    /// `AUTOSCAPE_HANDOFF_DEBUG=<file>`: one line per event, for diagnosis only.
    fn debug(line: impl std::fmt::Display) {
        if let Ok(path) = std::env::var("AUTOSCAPE_HANDOFF_DEBUG") {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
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
            state.requests.retain(|(at, _, _)| now.duration_since(*at).as_millis() as u64 <= REQUEST_MATCH_WINDOW_MS * 2);
            if now < state.next_poll {
                return;
            }
            state.next_poll = now + std::time::Duration::from_millis(POLL_EVERY_MS);
            // A finished candidate is not put back, so `index` then names the next one.
            let mut index = 0;
            while index < state.candidates.len() {
                if !step(state, index, now) {
                    index += 1;
                }
            }
        });
    }

    fn record(state: &State, candidate: &Candidate, step: &str, reason: Option<String>, task_id: Option<String>) {
        state.journal.append(&JournalEntry {
            handoff_id: candidate.id.clone(),
            step: step.to_owned(),
            url: Some(candidate.url.clone()),
            file_name: Some(candidate.file_name.clone()),
            task_id,
            reason,
            at_ms: now_ms(),
        });
    }

    fn size_label(size: Option<u64>) -> String {
        match size {
            Some(bytes) if bytes >= 1 << 20 => format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64),
            Some(bytes) if bytes >= 1 << 10 => format!("{:.1} KB", bytes as f64 / (1u64 << 10) as f64),
            Some(bytes) => format!("{bytes} B"),
            None => "大小未知".to_owned(),
        }
    }

    unsafe fn read_string(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
        let mut value = PWSTR::null();
        match get(&mut value) {
            Ok(()) => take_pwstr(value),
            Err(_) => String::new(),
        }
    }

    fn spawn_worker(client: Arc<Client>, job: impl FnOnce(&Client) -> Result<Value, CallError> + Send + 'static) -> Worker {
        let slot: Worker = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&slot);
        std::thread::spawn(move || {
            let result = job(&client);
            if let Ok(mut sink) = sink.lock() {
                *sink = Some(result);
            }
        });
        slot
    }

    fn spawn_prompt(host: HWND, candidate: &mut Candidate) {
        let text = format!(
            "要用 AutoGet 下载这个文件吗？\n\n{}\n{}\n\n「是」由 AutoGet 接管下载，「否」继续浏览器下载。",
            candidate.file_name,
            size_label(candidate.known_size)
        );
        let decision = Arc::clone(&candidate.decision);
        candidate.prompt_thread.store(0, Ordering::SeqCst);
        let thread_id = Arc::clone(&candidate.prompt_thread);
        // HWND is a raw pointer and does not cross threads as-is.
        let host = host.0 as isize;
        candidate.prompt = std::thread::Builder::new()
            .name("autoscape-download-prompt".to_owned())
            .spawn(move || {
                thread_id.store(unsafe { GetCurrentThreadId() } as i32, Ordering::SeqCst);
                let text = HSTRING::from(text);
                let caption = HSTRING::from("AutoScape 下载");
                let answer = unsafe {
                    MessageBoxW(
                        Some(HWND(host as _)),
                        &text,
                        &caption,
                        MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
                    )
                };
                decision.store(if answer == IDYES { 1 } else { 2 }, Ordering::SeqCst);
            })
            .ok();
    }

    unsafe extern "system" fn find_dialog(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let found = &mut *(lparam.0 as *mut Option<HWND>);
        let mut class = [0u16; 32];
        let len = GetClassNameW(hwnd, &mut class) as usize;
        if String::from_utf16_lossy(&class[..len]) == "#32770" {
            *found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    unsafe extern "system" fn press_if_id(child: HWND, lparam: LPARAM) -> BOOL {
        let target = &mut *(lparam.0 as *mut (i32, bool));
        if GetDlgCtrlID(child) == target.0 {
            // Bounded, and without pumping sent messages on the UI thread meanwhile.
            let mut result = 0usize;
            let sent = SendMessageTimeoutW(
                child,
                BM_CLICK,
                WPARAM(0),
                LPARAM(0),
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            );
            target.1 = sent.0 != 0;
            return BOOL(0);
        }
        BOOL(1)
    }

    /// Press a button of the prompt shown by `thread`; `false` if it is already gone.
    fn press(thread: i32, id: i32) -> bool {
        // Thread 0 would enumerate the calling thread; a stale id another dialog.
        if thread == 0 {
            return false;
        }
        let mut dialog: Option<HWND> = None;
        unsafe {
            let _ = EnumThreadWindows(thread as u32, Some(find_dialog), LPARAM(&mut dialog as *mut _ as isize));
            let Some(dialog) = dialog else { return false };
            let mut outcome = (id, false);
            let _ = EnumChildWindows(Some(dialog), Some(press_if_id), LPARAM(&mut outcome as *mut _ as isize));
            outcome.1
        }
    }

    /// Script hook: answer the open prompt, or the next one to appear.
    pub fn answer(accept: bool) -> bool {
        with(|state| {
            let thread = state
                .candidates
                .iter()
                .find(|c| c.phase == Phase::Prompting)
                .map(|c| c.prompt_thread.load(Ordering::SeqCst))
                .unwrap_or(0);
            if thread != 0 && press(thread, if accept { IDYES.0 } else { IDNO.0 }) {
                return true;
            }
            state.pending_answer = Some(accept);
            true
        })
        .unwrap_or(false)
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
                let scale = center.get(2).copied().unwrap_or(1.0).max(unsafe { GetDpiForWindow(host) } as f64 / 96.0);
                let mut point = POINT { x: (x * scale) as i32, y: (y * scale) as i32 };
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
                    for attempt in 0..6 {
                        if signal.load(Ordering::SeqCst) != 0 {
                            break;
                        }
                        unsafe {
                            // A real click lands on whatever is under the cursor.
                            let _ = SetWindowPos(root, Some(HWND_TOPMOST), 1100, 900, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
                            let _ = SetForegroundWindow(root);
                            let mut rect = Default::default();
                            let _ = GetWindowRect(root, &mut rect);
                            point = POINT { x: rect.left + offset.0, y: rect.top + offset.1 };
                            let _ = SetCursorPos(point.x, point.y);
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            let hit = WindowFromPoint(point);
                            if hit != host && GetAncestor(hit, GA_ROOT) != root {
                                // Another window is under the cursor: try again shortly.
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                continue;
                            }
                            let input = |flags| INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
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
            Some(unsafe { webview.ExecuteScript(PCWSTR::from_raw(wide.as_ptr()), &handler) }.is_ok())
        });
        ready.flatten().unwrap_or(false)
    }

    /// The WebView is going away with its transfer; note it and stop tracking.
    pub fn on_webviews_closing() {
        with(|state| {
            for candidate in &state.candidates {
                if !matches!(candidate.phase, Phase::Confirming | Phase::Resolving | Phase::Released) {
                    record(state, candidate, "interrupted", Some("webview_closed".to_owned()), None);
                }
            }
            let thread = std::mem::take(&mut state.candidates);
            for candidate in thread {
                // Only a prompt that is still showing is pressed; `press` refuses thread 0.
                if candidate.decision.load(Ordering::SeqCst) == 0 && candidate.prompt.is_some() {
                    let _ = press(candidate.prompt_thread.load(Ordering::SeqCst), IDNO.0);
                }
            }
            state.webviews.clear();
        });
    }

    fn method_of_request(state: &State, url: &str, now: Instant) -> Option<String> {
        state
            .requests
            .iter()
            .rev()
            .find(|(at, _, uri)| *uri == url && now.duration_since(*at).as_millis() as u64 <= REQUEST_MATCH_WINDOW_MS)
            .map(|(_, method, _)| method.clone())
    }

    /// 128 bits from the operating system generator: not derivable from the
    /// clock or the process id.
    fn mint_id() -> String {
        let mut bytes = [0u8; 16];
        unsafe {
            if BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, 2) != 0 {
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
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, length: u32, flags: u32) -> i32;
    }

    unsafe fn on_download_starting(state: &mut State, tab_id: usize, args: &ICoreWebView2DownloadStartingEventArgs) {
        let Ok(op) = args.DownloadOperation() else { return };
        let uri = read_string(|p| op.Uri(p));
        let now = Instant::now();
        let method = method_of_request(state, &uri, now);
        if !is_eligible(&uri, method.as_deref()) {
            // Not handed over: the browser downloads it into the handoff directory.
            let disposition = read_string(|p| op.ContentDisposition(p));
            let reason = format!("not_a_plain_get:{}", method.as_deref().unwrap_or("no_matching_request"));
            let file_name = sanitize_file_name(Some(disposition.as_str()), &uri);
            let target = state.config.target_for(&file_name);
            let Ok(deferral) = args.GetDeferral() else { return };
            let taken = (|| -> windows::core::Result<()> {
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir).map_err(io_error)?;
                }
                let wide = HSTRING::from(native_path(&target));
                args.SetResultFilePath(PCWSTR::from_raw(wide.as_ptr()))?;
                args.SetHandled(true)
            })();
            if taken.is_err() {
                let _ = args.SetHandled(false);
                let _ = deferral.Complete();
                return;
            }
            let mut candidate = Candidate {
                id: mint_id(),
                url: uri,
                file_name,
                known_size: None,
                args: args.clone(),
                op,
                deferral,
                phase: Phase::Released,
                phase_since: Instant::now(),
                resolve_deadline: None,
            prompt_thread: Arc::new(AtomicI32::new(0)),
                decision: Arc::new(AtomicI32::new(1)),
                prompt: None,
                worker: None,
            };
            state.journal.append(&JournalEntry {
                handoff_id: candidate.id.clone(),
                step: "skipped".to_owned(),
                url: Some(candidate.url.clone()),
                file_name: Some(candidate.file_name.clone()),
                task_id: None,
                reason: Some(reason),
                at_ms: now_ms(),
            });
            unsafe {
                let _ = candidate.deferral.Complete();
            }
            state.candidates.push(candidate);
            return;
        }
        let disposition = read_string(|p| op.ContentDisposition(p));
        let file_name = sanitize_file_name(Some(disposition.as_str()), &uri);
        let mut total = 0i64;
        let _ = op.TotalBytesToReceive(&mut total);
        let known_size = (total > 0).then_some(total as u64);
        let Ok(deferral) = args.GetDeferral() else { return };
        let target = state.config.target_for(&file_name);
        let host = state.host;
        let setup = (|| -> windows::core::Result<()> {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| windows::core::Error::from(io_error(e)))?;
            }
            let wide = HSTRING::from(native_path(&target));
            args.SetResultFilePath(PCWSTR::from_raw(wide.as_ptr()))?;
            args.SetHandled(true)
        })();
        if let Err(error) = setup {
            let _ = args.SetHandled(false);
            let _ = deferral.Complete();
            let _ = error;
            return;
        }
        let mut candidate = Candidate {
            id: mint_id(),
            url: uri,
            file_name,
            known_size,
            args: args.clone(),
            op,
            deferral,
            phase: Phase::Prompting,
            phase_since: Instant::now(),
            resolve_deadline: None,
            prompt_thread: Arc::new(AtomicI32::new(0)),
            decision: Arc::new(AtomicI32::new(0)),
            prompt: None,
            worker: None,
        };
        record(state, &candidate, "seen", None, None);
        let _ = tab_id;
        spawn_prompt(host, &mut candidate);
        state.candidates.push(candidate);
    }

    fn io_error(error: std::io::Error) -> windows::core::Error {
        windows::core::Error::new(windows::core::HRESULT::from_win32(error.raw_os_error().unwrap_or(0) as u32), error.to_string())
    }

    /// Advance one candidate; `true` when it is finished and may be dropped.
    /// It is held apart from the vector so the rest of the state stays usable.
    fn step(state: &mut State, index: usize, now: Instant) -> bool {
        let mut candidate = state.candidates.remove(index);
        let finished = advance(state, &mut candidate, now);
        if !finished {
            state.candidates.push(candidate);
        }
        finished
    }

    fn advance(state: &mut State, candidate: &mut Candidate, now: Instant) -> bool {
        let host = state.host;
        let client = Arc::clone(&state.client);
        let mut finished = false;
        match candidate.phase {
            Phase::Released => {
                let mut state_value = COREWEBVIEW2_DOWNLOAD_STATE(STATE_IN_PROGRESS);
                unsafe {
                    let _ = candidate.op.State(&mut state_value);
                }
                finished = state_value.0 != STATE_IN_PROGRESS
                    || now.duration_since(candidate.phase_since).as_millis() as u64 >= RELEASE_WAIT_MS;
                if finished {
                    let outcome = match state_value.0 {
                        STATE_COMPLETED => "finished",
                        STATE_INTERRUPTED => "browser_interrupted",
                        _ => "browser_unconfirmed",
                    };
                    record(state, candidate, outcome, None, None);
                }
            }
            Phase::Prompting => {
                if candidate.decision.load(Ordering::SeqCst) == 0 {
                    if let Some(accept) = state.pending_answer {
                        let thread = candidate.prompt_thread.load(Ordering::SeqCst);
                        if thread != 0 && press(thread, if accept { IDYES.0 } else { IDNO.0 }) {
                            state.pending_answer = None;
                        }
                    }
                }
                let decision = candidate.decision.load(Ordering::SeqCst);
                let timed_out = now.duration_since(candidate.phase_since).as_millis() as u64 >= DECISION_DEADLINE_MS;
                if decision == 0 && !timed_out {
                    return false;
                }
                let thread = candidate.prompt_thread.load(Ordering::SeqCst);
                let accept = decision == 1;
                if let Some(prompt) = candidate.prompt.take() {
                    if decision == 0 {
                        // The window closed by itself or the deadline passed: keep the browser download.
                        let _ = press(thread, IDNO.0);
                    }
                    let _ = prompt.join();
                }
                if accept {
                    record(state, &candidate, "accepting", None, None);
                    let (id, url, file_name, known_size) = (
                        candidate.id.clone(),
                        candidate.url.clone(),
                        candidate.file_name.clone(),
                        candidate.known_size,
                    );
                    let target = state.config.target_for(&file_name);
                    candidate.worker = Some(spawn_worker(client, move |client| {
                        client.prepare(&id, &url, &target.to_string_lossy(), known_size)
                    }));
                    candidate.phase = Phase::Preparing;
                } else {
                    release(state, candidate, if timed_out && decision == 0 { "timeout" } else { "declined" });
                }
            }
            Phase::Preparing => {
                let Some(result) = take_result(candidate) else { return false };
                match result {
                    Ok(view) => {
                        let reason = (view["state"] == "abandoned").then(|| "closed_by_service".to_owned());
                        if let Some(reason) = reason {
                            release(state, candidate, &reason);
                        } else {
                            record(state, &candidate, "prepared", None, None);
                            unsafe {
                                let _ = candidate.op.Cancel();
                            }
                            candidate.phase = Phase::Cancelling;
                            candidate.phase_since = now;
                        }
                    }
                    Err(CallError::Refused(code)) => {
                        release(state, candidate, &format!("refused:{code}"));
                    }
                    Err(CallError::Unknown(_)) => {
                        release(state, candidate, "service_unavailable");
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
                    record(state, &candidate, "browser_cancelled", None, None);
                    let id = candidate.id.clone();
                    candidate.worker = Some(spawn_worker(client, move |client| client.confirm(&id)));
                    candidate.phase = Phase::Confirming;
                } else if state_value.0 == STATE_COMPLETED || now.duration_since(candidate.phase_since).as_millis() as u64 >= CANCEL_WAIT_MS {
                    // The browser finished first, or never reported its end: AutoGet must not start.
                    let step_name = if state_value.0 == STATE_COMPLETED { "browser_completed" } else { "cancel_unconfirmed" };
                    record(state, &candidate, step_name, None, None);
                    let id = candidate.id.clone();
                    let _ = spawn_worker(client, move |client| client.abandon(&id));
                    unsafe {
                        let _ = candidate.deferral.Complete();
                    }
                    finished = true;
                }
            }
            Phase::Confirming => {
                let Some(result) = take_result(candidate) else { return false };
                match result {
                    Ok(view) => {
                        record(state, &candidate, "confirmed", None, view["task_id"].as_str().map(str::to_owned));
                        unsafe {
                            let _ = candidate.deferral.Complete();
                        }
                        finished = true;
                    }
                    Err(CallError::Refused(code)) => {
                        record(state, &candidate, "closed", Some(code.clone()), None);
                        unsafe {
                            let _ = candidate.deferral.Complete();
                        }
                        finished = true;
                    }
                    Err(CallError::Unknown(_)) => {
                        // The service may have created the task: ask before doing anything else.
                        let id = candidate.id.clone();
                        candidate.resolve_deadline.get_or_insert_with(|| now + std::time::Duration::from_millis(RESOLVE_LIMIT_MS as u64));
                        candidate.worker = Some(spawn_worker(client, move |client| client.get(&id)));
                        candidate.phase = Phase::Resolving;
                        candidate.phase_since = now;
                    }
                }
            }
            Phase::Resolving => {
                if candidate.resolve_deadline.is_some_and(|deadline| now >= deadline) {
                    record(state, &candidate, "confirm_unknown", Some("service_unreachable".to_owned()), None);
                    unsafe {
                        let _ = candidate.deferral.Complete();
                    }
                    return true;
                }
                let Some(result) = take_result(candidate) else { return false };
                let id = candidate.id.clone();
                match &result {
                    Ok(view) if view["state"] == "confirmed" => {
                        record(state, &candidate, "confirmed", Some("after_lost_answer".to_owned()), view["task_id"].as_str().map(str::to_owned));
                        unsafe {
                            let _ = candidate.deferral.Complete();
                        }
                        finished = true;
                    }
                    // The browser was seen to stop before this phase: a still-prepared intent
                    // means the earlier confirm never landed, so it is sent once more.
                    Ok(_) if view_is_prepared(&result) => {
                        candidate.worker = Some(spawn_worker(client, move |client| client.confirm(&id)));
                        candidate.phase = Phase::Confirming;
                    }
                    Ok(_) => {
                        let abandon_id = candidate.id.clone();
                        let _ = spawn_worker(Arc::clone(&state.client), move |client| client.abandon(&abandon_id));
                        record(state, &candidate, "closed", Some("not_confirmed_by_service".to_owned()), None);
                        unsafe {
                            let _ = candidate.deferral.Complete();
                        }
                        finished = true;
                    }
                    Err(CallError::Refused(code)) => {
                        record(state, &candidate, "closed", Some(code.clone()), None);
                        unsafe {
                            let _ = candidate.deferral.Complete();
                        }
                        finished = true;
                    }
                    Err(CallError::Unknown(_)) => {
                        candidate.worker = Some(spawn_worker(client, move |client| client.get(&id)));
                        candidate.next_poll_from(now);
                    }
                }
            }
        }
        let _ = host;
        finished
    }

    impl Candidate {
        fn next_poll_from(&mut self, now: Instant) {
            self.phase_since = now;
        }
    }

    fn view_is_prepared(result: &Result<Value, CallError>) -> bool {
        matches!(result, Ok(view) if view["state"] == "prepared")
    }

    fn take_result(candidate: &mut Candidate) -> Option<Result<Value, CallError>> {
        let worker = candidate.worker.as_ref()?;
        // A poisoned worker never answers: report an unknown outcome instead of waiting forever.
        let mut guard = worker.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    }

    /// Let the browser finish the download itself, into the handoff directory.
    /// The event stays handled: WebView2's own flow would ignore the host path.
    fn release(state: &State, candidate: &mut Candidate, reason: &str) {
        unsafe {
            let _ = candidate.args.SetHandled(true);
            let _ = candidate.deferral.Complete();
        }
        record(state, candidate, "released", Some(reason.to_owned()), None);
        candidate.phase = Phase::Released;
        candidate.phase_since = Instant::now();
    }

    /// Attach the handoff to one WebView. A process without managed
    /// configuration never hooks downloads.
    pub fn install(tab_id: usize, host: HWND, webview_hwnd: HWND, webview: &ICoreWebView2) {
        STATE.with(|cell| {
            let mut guard = cell.borrow_mut();
            if guard.is_none() {
                let Some(config) = HandoffConfig::from_env() else { return };
                let Ok(client) = Client::new(&config) else { return };
                let journal = Journal::open(
                    &crate::browser_shell::autoscape_config_root()
                        .unwrap_or_else(|| std::env::temp_dir()),
                );
                // Recovery speaks to the service: never on the UI thread.
                let (recover_config, recover_journal) = (config.clone(), journal.clone());
                std::thread::spawn(move || {
                    recover(&recover_config, &recover_journal);
                });
                *guard = Some(State {
                    config,
                    client: Arc::new(client),
                    journal,
                    host,
                    requests: VecDeque::new(),
                    candidates: Vec::new(),
                    webviews: BTreeMap::new(),
                    counter: 0,
                    next_poll: Instant::now(),
                    pending_answer: None,
                    click: None,
                });
            }
            let state = guard.as_mut().expect("handoff state initialised");
            state.webviews.insert(tab_id, (webview_hwnd, webview.clone()));
            if let Err(error) = unsafe { attach(webview, tab_id, host) } {
                debug(format!("attach failed: {error}"));
                eprintln!("auto-scape: download handoff not attached: {error}");
            }
        });
    }

    unsafe fn attach(webview: &ICoreWebView2, tab_id: usize, host: HWND) -> windows::core::Result<()> {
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
                    let _ = with(|state| state.requests.push_back((Instant::now(), method, uri)));
                }
            }
            Ok(())
        }));
        webview.add_WebResourceRequested(&requested, &mut token)?;
        let filter = HSTRING::from("*");
        webview.AddWebResourceRequestedFilter(PCWSTR::from_raw(filter.as_ptr()), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;

        let starting = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
            let Some(args) = args else { return Ok(()) };
            let _ = with(|state| on_download_starting(state, tab_id, &args));
            let _ = host;
            Ok(())
        }));
        let webview4 = webview.cast::<ICoreWebView2_4>()?;
        webview4.add_DownloadStarting(&starting, &mut token)?;
        Ok(())
    }

}
