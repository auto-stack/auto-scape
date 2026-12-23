//! 浏览历史持久化与查询（PLAN-014）。
//!
//! 历史独立于 `bookmarks.json`、`session.json` 与 WebView2 profile，使用
//! `<config_root>/history.json`（版本化 JSON，原子写）。单写入者由
//! `SessionLock`（`session.lock`）判定：第二实例只读浏览，不写历史文件。
//! 追加/删除先落内存并置 dirty，由宿主在 `step()` 节流合并 flush、
//! `close_all()` 强制 flush；写失败保留盘上最后一份有效历史。

use crate::browser_shell::HistoryRoute;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const HISTORY_SCHEMA_VERSION: u32 = 1;
pub const TOP_SITES_SCHEMA_VERSION: u32 = 1;
const DAY_MS: u64 = 86_400_000;
const HOUR_MS: u64 = 3_600_000;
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

    /// Removes entries within the specified time range (relative to `now_ms`).
    /// Returns the count of removed records.
    pub fn clear_range(&mut self, range: HistoryClearRange, now_ms: u64) -> usize {
        let before = self.entries.len();
        match range.window_ms() {
            None => self.entries.clear(),
            Some(win) => {
                let cutoff = now_ms.saturating_sub(win);
                self.entries.retain(|e| e.visited_ms < cutoff);
            }
        }
        before - self.entries.len()
    }

    /// Computes Chrome-style Top Sites ordered by pinned shortcuts first,
    /// then descending frecency (`sum(1 / (1 + age_days / 7))`).
    pub fn compute_top_sites(
        &self,
        prefs: &TopSitesPrefs,
        now_ms: u64,
        limit: usize,
    ) -> Vec<TopSiteEntry> {
        let is_internal = |addr: &str| {
            let trimmed = addr.trim();
            trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("about:start")
                || trimmed.eq_ignore_ascii_case("about:blank")
                || trimmed.eq_ignore_ascii_case("app://auto.gallery/")
                || trimmed.eq_ignore_ascii_case("app://auto.history/")
                || trimmed.to_ascii_lowercase().starts_with("app://auto.settings")
        };
        let is_dismissed = |addr: &str| {
            let lower = addr.trim().to_ascii_lowercase();
            prefs
                .dismissed_addresses
                .iter()
                .any(|d| d.trim().to_ascii_lowercase() == lower)
        };

        struct Agg {
            title: String,
            address: String,
            visit_count: usize,
            last_visited_ms: u64,
            frecency_score: f64,
        }
        let mut by_addr: BTreeMap<String, Agg> = BTreeMap::new();
        for e in &self.entries {
            let key = e.address.trim().to_ascii_lowercase();
            if is_internal(&e.address) || is_dismissed(&e.address) {
                continue;
            }
            let age_days = now_ms.saturating_sub(e.visited_ms) as f64 / (DAY_MS as f64);
            let weight = 1.0 / (1.0 + age_days / 7.0);
            let agg = by_addr.entry(key).or_insert_with(|| Agg {
                title: e.title.clone(),
                address: e.address.trim().to_string(),
                visit_count: 0,
                last_visited_ms: 0,
                frecency_score: 0.0,
            });
            agg.visit_count += 1;
            agg.frecency_score += weight;
            if e.visited_ms >= agg.last_visited_ms {
                agg.last_visited_ms = e.visited_ms;
                if !e.title.trim().is_empty() {
                    agg.title = e.title.clone();
                }
            }
        }

        let mut out = Vec::new();
        let mut seen_pinned = std::collections::BTreeSet::new();
        for p in &prefs.pinned {
            let key = p.address.trim().to_ascii_lowercase();
            if key.is_empty() || is_dismissed(&p.address) || !seen_pinned.insert(key.clone()) {
                continue;
            }
            if let Some(agg) = by_addr.get(&key) {
                out.push(TopSiteEntry {
                    title: if p.title.trim().is_empty() {
                        agg.title.clone()
                    } else {
                        p.title.clone()
                    },
                    address: p.address.trim().to_string(),
                    visit_count: agg.visit_count,
                    last_visited_ms: agg.last_visited_ms,
                    frecency_score: agg.frecency_score,
                    pinned: true,
                });
            } else {
                out.push(TopSiteEntry {
                    title: if p.title.trim().is_empty() {
                        p.address.trim().to_string()
                    } else {
                        p.title.clone()
                    },
                    address: p.address.trim().to_string(),
                    visit_count: 0,
                    last_visited_ms: p.pinned_at_ms,
                    frecency_score: 0.0,
                    pinned: true,
                });
            }
        }

        let mut unpinned: Vec<Agg> = by_addr
            .into_iter()
            .filter(|(k, _)| !seen_pinned.contains(k))
            .map(|(_, v)| v)
            .collect();
        unpinned.sort_by(|a, b| {
            b.frecency_score
                .partial_cmp(&a.frecency_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.visit_count.cmp(&a.visit_count))
                .then_with(|| b.last_visited_ms.cmp(&a.last_visited_ms))
                .then_with(|| a.address.cmp(&b.address))
        });
        for agg in unpinned {
            out.push(TopSiteEntry {
                title: if agg.title.trim().is_empty() {
                    agg.address.clone()
                } else {
                    agg.title
                },
                address: agg.address,
                visit_count: agg.visit_count,
                last_visited_ms: agg.last_visited_ms,
                frecency_score: agg.frecency_score,
                pinned: false,
            });
        }
        out.truncate(limit.max(1));
        out
    }
}

/// Time-range clear selector matching Chrome's Clear Browsing History windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryClearRange {
    LastHour,
    Last24Hours,
    Last7Days,
    AllTime,
}

impl HistoryClearRange {
    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "hour" | "last_hour" => Some(Self::LastHour),
            "day" | "24h" | "last_24_hours" => Some(Self::Last24Hours),
            "week" | "7d" | "last_7_days" => Some(Self::Last7Days),
            "all" | "all_time" => Some(Self::AllTime),
            _ => None,
        }
    }

    pub fn window_ms(self) -> Option<u64> {
        match self {
            Self::LastHour => Some(HOUR_MS),
            Self::Last24Hours => Some(DAY_MS),
            Self::Last7Days => Some(7 * DAY_MS),
            Self::AllTime => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryDateBucket {
    Today,
    Yesterday,
    Last7Days,
    Older,
}

impl HistoryDateBucket {
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "今天",
            Self::Yesterday => "昨天",
            Self::Last7Days => "过去 7 天",
            Self::Older => "更早",
        }
    }
}

pub fn classify_date_bucket(visited_ms: u64, now_ms: u64) -> HistoryDateBucket {
    let v_day = visited_ms / DAY_MS;
    let n_day = now_ms / DAY_MS;
    if v_day >= n_day {
        HistoryDateBucket::Today
    } else if n_day == v_day + 1 {
        HistoryDateBucket::Yesterday
    } else if n_day <= v_day + 7 {
        HistoryDateBucket::Last7Days
    } else {
        HistoryDateBucket::Older
    }
}

pub fn format_visited_with_bucket(visited_ms: u64, now_ms: u64) -> String {
    format!(
        "{} · {}",
        classify_date_bucket(visited_ms, now_ms).label(),
        format_visited_ms(visited_ms)
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedShortcut {
    pub title: String,
    pub address: String,
    pub pinned_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopSitesPrefs {
    pub version: u32,
    #[serde(default)]
    pub pinned: Vec<PinnedShortcut>,
    #[serde(default)]
    pub dismissed_addresses: Vec<String>,
}

impl Default for TopSitesPrefs {
    fn default() -> Self {
        Self {
            version: TOP_SITES_SCHEMA_VERSION,
            pinned: Vec::new(),
            dismissed_addresses: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopSiteEntry {
    pub title: String,
    pub address: String,
    pub visit_count: usize,
    pub last_visited_ms: u64,
    pub frecency_score: f64,
    pub pinned: bool,
}

#[derive(Clone, Debug)]
pub struct TopSitesStore {
    root: PathBuf,
}

impl TopSitesStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn path(&self) -> PathBuf {
        self.root.join("top-sites.json")
    }

    pub fn load(&self) -> TopSitesPrefs {
        match std::fs::read_to_string(self.path()) {
            Ok(raw) => serde_json::from_str::<TopSitesPrefs>(&raw).unwrap_or_default(),
            Err(_) => TopSitesPrefs::default(),
        }
    }

    pub fn save(&self, prefs: &TopSitesPrefs) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_string_pretty(prefs)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        auto_host_runtime::state_file::atomic_write(&self.path(), bytes.as_bytes())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: u64, title: &str, address: &str, visited_ms: u64) -> HistoryRecord {
        HistoryRecord {
            id,
            visited_ms,
            title: title.into(),
            address: address.into(),
            route: HistoryRoute::WebView,
            display: "web".into(),
        }
    }

    #[test]
    fn frecency_top_sites_pins_dismissed_and_internal_filter() {
        let now = 20 * DAY_MS + 10 * HOUR_MS;
        let mut data = HistoryData::default();
        // Internal pages excluded.
        data.push(mk(1, "Gallery", "app://auto.gallery/", now));
        data.push(mk(2, "History", "app://auto.history/", now));
        data.push(mk(3, "Blank", "about:blank", now));
        // Old frequent site (3 visits 14 days ago -> 3 * (1/3) = 1.0)
        for i in 0..3 {
            data.push(mk(10 + i, "Old Site", "https://old.example.com/", now - 14 * DAY_MS));
        }
        // Recent frequent site (2 visits today -> 2 * 1.0 = 2.0)
        data.push(mk(20, "Recent A", "https://recent.example.com/", now - HOUR_MS));
        data.push(mk(21, "Recent A Latest", "https://recent.example.com/", now - 1_000));
        // Dismissed site
        data.push(mk(30, "Hidden", "https://hidden.example.com/", now));

        let prefs = TopSitesPrefs {
            version: TOP_SITES_SCHEMA_VERSION,
            pinned: vec![PinnedShortcut {
                title: "Pinned Docs".into(),
                address: "https://docs.example.com/".into(),
                pinned_at_ms: now - 5 * DAY_MS,
            }],
            dismissed_addresses: vec!["https://hidden.example.com/".into()],
        };
        let top = data.compute_top_sites(&prefs, now, 8);
        assert_eq!(top.len(), 3);
        assert_eq!(top[0].address, "https://docs.example.com/");
        assert!(top[0].pinned);
        assert_eq!(top[1].address, "https://recent.example.com/");
        assert_eq!(top[1].title, "Recent A Latest");
        assert_eq!(top[1].visit_count, 2);
        assert_eq!(top[2].address, "https://old.example.com/");
    }

    #[test]
    fn clear_range_and_date_buckets() {
        let now = 30 * DAY_MS + 12 * HOUR_MS;
        let mut data = HistoryData::default();
        data.push(mk(1, "30m ago", "https://a.example/", now - 30 * 60_000));
        data.push(mk(2, "6h ago", "https://b.example/", now - 6 * HOUR_MS));
        data.push(mk(3, "yesterday", "https://c.example/", now - DAY_MS));
        data.push(mk(4, "5d ago", "https://d.example/", now - 5 * DAY_MS));
        data.push(mk(5, "20d ago", "https://e.example/", now - 20 * DAY_MS));

        assert_eq!(classify_date_bucket(now - 30 * 60_000, now), HistoryDateBucket::Today);
        assert_eq!(classify_date_bucket(now - DAY_MS, now), HistoryDateBucket::Yesterday);
        assert_eq!(classify_date_bucket(now - 5 * DAY_MS, now), HistoryDateBucket::Last7Days);
        assert_eq!(classify_date_bucket(now - 20 * DAY_MS, now), HistoryDateBucket::Older);

        assert_eq!(data.clear_range(HistoryClearRange::LastHour, now), 1);
        assert_eq!(data.entries.len(), 4);
        assert_eq!(data.clear_range(HistoryClearRange::Last24Hours, now), 2);
        assert_eq!(data.entries.len(), 2);
        assert_eq!(data.clear_range(HistoryClearRange::Last7Days, now), 1);
        assert_eq!(data.entries.len(), 1);
        assert_eq!(data.clear_range(HistoryClearRange::AllTime, now), 1);
        assert!(data.entries.is_empty());
    }
}
