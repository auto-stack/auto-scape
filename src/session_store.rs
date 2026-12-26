//! 浏览器会话快照持久化与单写入者配置锁（PLAN-013）。
//!
//! 快照独立于 `bookmarks.json`、WebView2 profile 与 ASE 业务数据目录，
//! 使用 `<config_root>/session.json`（版本化 JSON）与 `<config_root>/session.lock`
//! （Windows 独占文件锁，进程异常退出由内核自动释放）。

use crate::browser_shell::HistoryRoute;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub const SESSION_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub address: String,
    pub title: String,
    pub route: HistoryRoute,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub version: u32,
    pub clean_shutdown: bool,
    pub active_index: usize,
    pub tabs: Vec<SavedTab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_groups: Vec<crate::page_tools::TabGroup>,
}

#[derive(Clone, Debug)]
pub struct SessionRecoveryCandidate {
    pub snapshot: SessionSnapshot,
    pub crashed: bool,
}

#[derive(Debug)]
pub enum SessionLoad {
    Loaded(SessionSnapshot),
    Missing,
    Corrupt(String),
    UnsupportedVersion { version: u32, message: String },
}

/// 单写入者文件锁：Windows 下使用 `share_mode(0)` 独占句柄，
/// 第二进程打开失败时降级为只读浏览（不覆盖活跃写入者的会话文件）。
#[derive(Debug)]
pub struct SessionLock {
    _file: File,
    path: PathBuf,
}

impl SessionLock {
    pub fn try_acquire(root: &Path) -> std::io::Result<Option<Self>> {
        Self::try_acquire_named(root, "session.lock")
    }

    pub(crate) fn try_acquire_named(root: &Path, name: &str) -> std::io::Result<Option<Self>> {
        std::fs::create_dir_all(root)?;
        let path = root.join(name);
        let mut opts = OpenOptions::new();
        opts.create(true).read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        match opts.open(&path) {
            Ok(file) => Ok(Some(Self { _file: file, path })),
            Err(e) if is_lock_conflict(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn is_lock_conflict(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
        matches!(err.raw_os_error(), Some(32 | 33))
    }
    #[cfg(not(windows))]
    {
        err.kind() == std::io::ErrorKind::WouldBlock
    }
}

#[derive(Clone, Debug)]
pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> PathBuf {
        self.root.join("session.json")
    }

    pub fn load(&self) -> SessionLoad {
        let path = self.path();
        match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SessionLoad::Missing,
            Err(e) => SessionLoad::Corrupt(format!("read {}: {e}", path.display())),
            Ok(text) => {
                let value: serde_json::Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        return SessionLoad::Corrupt(format!("parse {}: {e}", path.display()));
                    }
                };
                let Some(ver_u64) = value.get("version").and_then(|v| v.as_u64()) else {
                    return SessionLoad::Corrupt(format!(
                        "parse {}: missing or invalid `version`",
                        path.display()
                    ));
                };
                if ver_u64 != u64::from(SESSION_SCHEMA_VERSION) {
                    let version = u32::try_from(ver_u64).unwrap_or(u32::MAX);
                    return SessionLoad::UnsupportedVersion {
                        version,
                        message: format!(
                            "session {}: unsupported version {version} (expected {SESSION_SCHEMA_VERSION})",
                            path.display()
                        ),
                    };
                }
                match serde_json::from_value::<SessionSnapshot>(value) {
                    Ok(snap) => SessionLoad::Loaded(snap),
                    Err(e) => SessionLoad::Corrupt(format!("decode {}: {e}", path.display())),
                }
            }
        }
    }

    pub fn save(&self, snapshot: &SessionSnapshot) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_string_pretty(snapshot)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        auto_host_runtime::state_file::atomic_write(&self.path(), bytes.as_bytes())
    }
}
