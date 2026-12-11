//! 浏览历史持久化与查询（PLAN-014）。
//!
//! 历史独立于 `bookmarks.json`、`session.json` 与 WebView2 profile，使用
//! `<config_root>/history.json`（版本化 JSON，原子写）。单写入者由
//! `SessionLock`（`session.lock`）判定：第二实例只读浏览，不写历史文件。
//! 追加/删除先落内存并置 dirty，由宿主在 `step()` 节流合并 flush、
//! `close_all()` 强制 flush；写失败保留盘上最后一份有效历史。

use crate::browser_shell::HistoryRoute;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const HISTORY_SCHEMA_VERSION: u32 = 1;
/// 内存与盘上记录上限；超限截断最旧记录。
pub const HISTORY_MEMORY_CAP: usize = 5000;
/// 历史页初次加载与翻页大小。
pub const HISTORY_PAGE_SIZE: usize = 100;

/// 一条全局访问记录。`id` 为稳定行身份（持久单调 `next_id` 分配），
/// 排序键为 `(visited_ms, id)` 倒序。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub id: u64,
    pub visited_ms: u64,
    pub title: String,
    pub address: String,
    pub route: HistoryRoute,
    /// 展示类型（`app` / `webdoc` / `webview` / `adddoc` 等），与重开路由正交。
    pub display: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryData {
    pub version: u32,
    pub next_id: u64,
    pub entries: Vec<HistoryRecord>,
}

impl Default for HistoryData {
    fn default() -> Self {
        Self {
            version: HISTORY_SCHEMA_VERSION,
            next_id: 1,
            entries: Vec::new(),
        }
    }
}

impl HistoryData {
    /// 追加一条访问记录；返回稳定行 id。超限截断最旧记录。
    pub fn push(&mut self, record: HistoryRecord) -> u64 {
        let id = record.id;
        self.entries.push(record);
        if self.entries.len() > HISTORY_MEMORY_CAP {
            let overflow = self.entries.len() - HISTORY_MEMORY_CAP;
            self.entries.drain(..overflow);
        }
        id
    }

    /// 按 `(visited_ms, id)` 倒序、标题/地址小写包含过滤后的游标分页。
    /// `before` 为上一页最后一条的 `(visited_ms, id)`；返回本页记录与
    /// 是否还有更早记录。
    pub fn page(
        &self,
        filter: &str,
        before: Option<(u64, u64)>,
        limit: usize,
    ) -> (Vec<HistoryRecord>, bool) {
        let needle = filter.trim().to_lowercase();
        let mut matched: Vec<&HistoryRecord> = self
            .entries
            .iter()
            .filter(|e| {
                needle.is_empty()
                    || e.title.to_lowercase().contains(&needle)
                    || e.address.to_lowercase().contains(&needle)
            })
            .collect();
        matched.sort_by(|a, b| (b.visited_ms, b.id).cmp(&(a.visited_ms, a.id)));
        let after_cursor: Vec<&HistoryRecord> = match before {
            None => matched,
            Some(cursor) => matched
                .into_iter()
                .filter(|e| (e.visited_ms, e.id) < cursor)
                .collect(),
        };
        let has_more = after_cursor.len() > limit;
        let page = after_cursor.into_iter().take(limit).cloned().collect();
        (page, has_more)
    }
}

/// 访问时间的本地显示（`YYYY-MM-DD HH:MM`；非 Windows 回退为原始毫秒）。
pub fn format_visited_ms(ms: u64) -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
        const EPOCH_DIFF_MS: u64 = 11_644_473_600_000;
        let ticks = ms.saturating_add(EPOCH_DIFF_MS).saturating_mul(10_000);
        let ft = FILETIME {
            dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        unsafe {
            if FileTimeToSystemTime(&ft, &mut utc).is_ok()
                && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
            {
                return format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}",
                    local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
                );
            }
        }
    }
    format!("{ms}")
}

#[derive(Debug)]
pub enum HistoryLoad {    Loaded(HistoryData),
    Missing,
    Corrupt(String),
    UnsupportedVersion { version: u32, message: String },
}

#[derive(Clone, Debug)]
pub struct HistoryStore {
    root: PathBuf,
}

impl HistoryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> PathBuf {
        self.root.join("history.json")
    }

    pub fn load(&self) -> HistoryLoad {
        let path = self.path();
        match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HistoryLoad::Missing,
            Err(e) => HistoryLoad::Corrupt(format!("read {}: {e}", path.display())),
            Ok(text) => {
                let value: serde_json::Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        return HistoryLoad::Corrupt(format!("parse {}: {e}", path.display()));
                    }
                };
                let Some(ver_u64) = value.get("version").and_then(|v| v.as_u64()) else {
                    return HistoryLoad::Corrupt(format!(
                        "parse {}: missing or invalid `version`",
                        path.display()
                    ));
                };
                if ver_u64 != u64::from(HISTORY_SCHEMA_VERSION) {
                    let version = u32::try_from(ver_u64).unwrap_or(u32::MAX);
                    return HistoryLoad::UnsupportedVersion {
                        version,
                        message: format!(
                            "history {}: unsupported version {version} (expected {HISTORY_SCHEMA_VERSION})",
                            path.display()
                        ),
                    };
                }
                match serde_json::from_value::<HistoryData>(value) {
                    Ok(data) => HistoryLoad::Loaded(data),
                    Err(e) => HistoryLoad::Corrupt(format!("decode {}: {e}", path.display())),
                }
            }
        }
    }

    /// 原子写（tempfile 同目录 + rename；失败保留盘上旧内容）。
    pub fn save(&self, data: &HistoryData) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_string_pretty(data)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        auto_host_runtime::state_file::atomic_write(&self.path(), bytes.as_bytes())
    }
}
