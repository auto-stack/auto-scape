//! Workspace UX, Split View, Fuzzy Command Palette (`Ctrl+K`) & Smart Tab Hibernation
//! (PLAN-032, Wave 1 of Surpass-Chrome Evolution).
//!
//! Zero external crate dependencies.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_WORKSPACE_ID: &str = "default";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ============================================================================
// 1. Workspaces
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedWorkspaces {
    active_workspace_id: String,
    workspaces: Vec<Workspace>,
    tab_assignments: BTreeMap<usize, String>,
}

pub struct WorkspaceManager {
    path: Option<PathBuf>,
    active_id: String,
    workspaces: Vec<Workspace>,
    tab_assignments: BTreeMap<usize, String>,
}

impl Default for WorkspaceManager {
    fn default() -> Self {
        Self::new_in_memory()
    }
}

impl WorkspaceManager {
    pub fn new_in_memory() -> Self {
        Self {
            path: None,
            active_id: DEFAULT_WORKSPACE_ID.into(),
            workspaces: vec![Workspace {
                id: DEFAULT_WORKSPACE_ID.into(),
                name: "Default".into(),
                icon: "globe".into(),
                color: "#4f46e5".into(),
            }],
            tab_assignments: BTreeMap::new(),
        }
    }

    pub fn open(config_home: &Path) -> Self {
        let path = config_home.join("workspaces.json");
        let mut mgr = Self::new_in_memory();
        mgr.path = Some(path.clone());
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(data) = serde_json::from_str::<PersistedWorkspaces>(&raw) {
                if !data.workspaces.is_empty() {
                    mgr.workspaces = data.workspaces;
                }
                if !mgr.workspaces.iter().any(|w| w.id == DEFAULT_WORKSPACE_ID) {
                    mgr.workspaces.insert(
                        0,
                        Workspace {
                            id: DEFAULT_WORKSPACE_ID.into(),
                            name: "Default".into(),
                            icon: "globe".into(),
                            color: "#4f46e5".into(),
                        },
                    );
                }
                mgr.tab_assignments = data.tab_assignments;
                if mgr.workspaces.iter().any(|w| w.id == data.active_workspace_id) {
                    mgr.active_id = data.active_workspace_id;
                }
            }
        }
        mgr
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create workspace dir: {e}"))?;
        }
        let payload = PersistedWorkspaces {
            active_workspace_id: self.active_id.clone(),
            workspaces: self.workspaces.clone(),
            tab_assignments: self.tab_assignments.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, bytes).map_err(|e| format!("write workspaces tmp: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("commit workspaces: {e}"))?;
        Ok(())
    }

    pub fn active_id(&self) -> &str {
        &self.active_id
    }

    pub fn active_workspace(&self) -> &Workspace {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_id)
            .unwrap_or(&self.workspaces[0])
    }

    pub fn list(&self) -> &[Workspace] {
        &self.workspaces
    }

    pub fn create_workspace(
        &mut self,
        id: &str,
        name: &str,
        icon: &str,
        color: &str,
    ) -> Result<Workspace, String> {
        let clean = id.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return Err("workspace id must not be empty".into());
        }
        if self.workspaces.iter().any(|w| w.id == clean) {
            return Err(format!("workspace `{clean}` already exists"));
        }
        let ws = Workspace {
            id: clean,
            name: if name.trim().is_empty() { id.to_string() } else { name.trim().to_string() },
            icon: if icon.trim().is_empty() { "folder".into() } else { icon.trim().to_string() },
            color: if color.trim().is_empty() { "#0ea5e9".into() } else { color.trim().to_string() },
        };
        self.workspaces.push(ws.clone());
        let _ = self.save();
        Ok(ws)
    }

    pub fn rename_workspace(&mut self, id: &str, new_name: &str) -> Result<(), String> {
        let ws = self
            .workspaces
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or_else(|| format!("workspace `{id}` not found"))?;
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("workspace name must not be empty".into());
        }
        ws.name = trimmed.to_string();
        let _ = self.save();
        Ok(())
    }

    pub fn delete_workspace(&mut self, id: &str) -> Result<(), String> {
        if id == DEFAULT_WORKSPACE_ID {
            return Err("cannot delete default workspace".into());
        }
        let before = self.workspaces.len();
        self.workspaces.retain(|w| w.id != id);
        if self.workspaces.len() == before {
            return Err(format!("workspace `{id}` not found"));
        }
        for assigned in self.tab_assignments.values_mut() {
            if assigned == id {
                *assigned = DEFAULT_WORKSPACE_ID.into();
            }
        }
        if self.active_id == id {
            self.active_id = DEFAULT_WORKSPACE_ID.into();
        }
        let _ = self.save();
        Ok(())
    }

    pub fn switch_workspace(&mut self, id: &str) -> Result<Workspace, String> {
        let Some(ws) = self.workspaces.iter().find(|w| w.id == id).cloned() else {
            return Err(format!("workspace `{id}` not found"));
        };
        self.active_id = ws.id.clone();
        let _ = self.save();
        Ok(ws)
    }

    pub fn assign_tab(&mut self, tab_id: usize, workspace_id: &str) -> Result<(), String> {
        if !self.workspaces.iter().any(|w| w.id == workspace_id) {
            return Err(format!("workspace `{workspace_id}` not found"));
        }
        self.tab_assignments.insert(tab_id, workspace_id.to_string());
        let _ = self.save();
        Ok(())
    }

    pub fn tab_workspace(&self, tab_id: usize) -> &str {
        self.tab_assignments
            .get(&tab_id)
            .map(|s| s.as_str())
            .unwrap_or(DEFAULT_WORKSPACE_ID)
    }

    pub fn remove_tab(&mut self, tab_id: usize) {
        self.tab_assignments.remove(&tab_id);
    }

    pub fn tabs_in_workspace(&self, workspace_id: &str, open_tab_ids: &[usize]) -> Vec<usize> {
        open_tab_ids
            .iter()
            .copied()
            .filter(|id| self.tab_workspace(*id) == workspace_id)
            .collect()
    }
}

// ============================================================================
// 2. Split View State
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PaneRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitGeometry {
    pub primary: PaneRect,
    pub divider: PaneRect,
    pub secondary: PaneRect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitViewState {
    pub active: bool,
    pub primary_tab_id: Option<usize>,
    pub secondary_tab_id: Option<usize>,
    pub ratio: f32,
}

impl Default for SplitViewState {
    fn default() -> Self {
        Self {
            active: false,
            primary_tab_id: None,
            secondary_tab_id: None,
            ratio: 0.5,
        }
    }
}

impl SplitViewState {
    pub fn open(&mut self, primary_tab_id: usize, secondary_tab_id: usize) -> Result<(), String> {
        if primary_tab_id == secondary_tab_id {
            return Err("split view requires two distinct tabs".into());
        }
        self.active = true;
        self.primary_tab_id = Some(primary_tab_id);
        self.secondary_tab_id = Some(secondary_tab_id);
        self.ratio = self.ratio.clamp(0.2, 0.8);
        Ok(())
    }

    pub fn set_ratio(&mut self, ratio: f32) {
        self.ratio = ratio.clamp(0.2, 0.8);
    }

    pub fn adjust_ratio(&mut self, delta: f32) {
        self.set_ratio(self.ratio + delta);
    }

    /// Computes pixel rectangles for primary pane, divider bar, and secondary pane.
    /// Returns `None` when inactive or when the container is too narrow to split cleanly.
    pub fn compute_geometry(&self, container: PaneRect, divider_px: i32) -> Option<SplitGeometry> {
        if !self.active {
            return None;
        }
        let div_w = divider_px.max(0);
        let total_w = container.width();
        if total_w < div_w + 20 {
            return None;
        }
        let avail_w = total_w - div_w;
        let ratio = self.ratio.clamp(0.2, 0.8);
        let primary_w = ((avail_w as f32) * ratio).round() as i32;
        let primary_w = primary_w.clamp(10, avail_w - 10);
        let p_right = container.left + primary_w;
        let d_right = p_right + div_w;
        Some(SplitGeometry {
            primary: PaneRect {
                left: container.left,
                top: container.top,
                right: p_right,
                bottom: container.bottom,
            },
            divider: PaneRect {
                left: p_right,
                top: container.top,
                right: d_right,
                bottom: container.bottom,
            },
            secondary: PaneRect {
                left: d_right,
                top: container.top,
                right: container.right,
                bottom: container.bottom,
            },
        })
    }

    pub fn swap(&mut self) {
        if self.active {
            std::mem::swap(&mut self.primary_tab_id, &mut self.secondary_tab_id);
        }
    }

    pub fn close(&mut self) {
        self.active = false;
        self.primary_tab_id = None;
        self.secondary_tab_id = None;
    }

    pub fn on_tab_closed(&mut self, tab_id: usize) {
        if self.primary_tab_id == Some(tab_id) || self.secondary_tab_id == Some(tab_id) {
            self.close();
        }
    }

    pub fn summary(&self) -> String {
        if !self.active {
            String::new()
        } else {
            format!(
                "分屏 #{}/#{} ({}%)",
                self.primary_tab_id.unwrap_or(0),
                self.secondary_tab_id.unwrap_or(0),
                (self.ratio * 100.0).round() as i32
            )
        }
    }
}

// ============================================================================
// 3. Fuzzy Command Palette (`Ctrl+K`)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteEntryKind {
    Tab,
    Workspace,
    Bookmark,
    History,
    Command,
    Knowledge,
    Copilot,
}

impl PaletteEntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tab => "页签",
            Self::Workspace => "工作区",
            Self::Bookmark => "书签",
            Self::History => "历史",
            Self::Command => "命令",
            Self::Knowledge => "记忆",
            Self::Copilot => "AI",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteEntry {
    pub kind: PaletteEntryKind,
    pub title: String,
    pub subtitle: String,
    pub action_id: String,
    pub score: i32,
}

/// Simple subsequence + substring + prefix fuzzy matcher.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let t = text.to_lowercase();
    if t == q {
        return Some(1000);
    }
    if t.starts_with(&q) {
        return Some(800 - (t.len() as i32).min(200));
    }
    if let Some(pos) = t.find(&q) {
        return Some(600 - (pos as i32).min(300));
    }
    // Subsequence match.
    let mut t_chars = t.chars().peekable();
    let mut score = 100i32;
    let mut consecutive = 0i32;
    for qc in q.chars() {
        let mut found = false;
        let mut skipped = 0i32;
        for tc in t_chars.by_ref() {
            if tc == qc {
                found = true;
                if skipped == 0 {
                    consecutive += 1;
                    score += 15 + consecutive * 5;
                } else {
                    consecutive = 0;
                    score += 5 - skipped.min(4);
                }
                break;
            }
            skipped += 1;
        }
        if !found {
            return None;
        }
    }
    Some(score.max(1))
}

pub fn builtin_palette_commands() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        ("New Tab (新建页签)", "Ctrl+T", "cmd:new_tab"),
        ("New Window (新建窗口)", "Ctrl+N", "cmd:new_window"),
        ("New InPrivate Window (新建无痕窗口)", "Ctrl+Shift+N", "cmd:new_inprivate_window"),
        ("Toggle Fullscreen (全屏切换)", "F11", "cmd:toggle_fullscreen"),
        ("Duplicate Tab (复制当前页签)", "Tab", "cmd:duplicate_tab"),
        ("Toggle Split View (分屏视图)", "Ctrl+\\", "cmd:toggle_split"),
        ("Swap Split Panes (对调分屏)", "Split View", "cmd:swap_split"),
        ("Hibernate Idle Tabs (休眠空闲页签)", "Memory Saver", "cmd:hibernate_idle"),
        ("Toggle Privacy Shield (隐私护盾)", "Shield", "cmd:toggle_shield"),
        ("Open AI Copilot (AI 助手侧栏)", "Copilot", "cmd:toggle_copilot"),
        ("Open Vault (零知识凭据库)", "Vault", "cmd:open_vault"),
        ("Open DevTools (开发者工具)", "F12", "cmd:open_devtools"),
        ("Open Settings (浏览器设置)", "Ctrl+,", "cmd:open_settings"),
        ("Open Task Manager (任务管理器)", "Shift+Esc", "cmd:open_task_manager"),
        ("Reader Mode (阅读模式)", "AutoDown", "cmd:reader_mode"),
        ("Toggle Bilingual Translate (双语对照翻译)", "Translate", "cmd:bilingual_translate"),
        ("Capture Full Page (整页长截屏)", "Capture", "cmd:capture_full_page"),
        ("Clip Page Offline (离线剪藏当前页)", "Notes FP", "cmd:clip_page"),
        ("Open Clipper & Highlights (剪藏与批注)", "Notes FP", "cmd:clipper_panel"),
        ("AutoLens Extract Context (结构化提取)", "AutoLens", "cmd:lens_extract"),
        ("Export Page (导出页面)", "PDF / MD", "cmd:export_page"),
        ("Open Proxy Panel (代理设置)", "Proxy", "cmd:open_proxy"),
        ("Open Extensions (扩展管理)", "APE", "cmd:open_extensions"),
        ("Reopen Closed Tab (恢复关闭页签)", "Ctrl+Shift+T", "cmd:reopen_closed"),
    ]
}

#[derive(Clone, Debug)]
pub struct PaletteSourceRow {
    pub title: String,
    pub subtitle: String,
    pub action_id: String,
}

pub fn build_command_palette(
    query: &str,
    tabs: &[PaletteSourceRow],
    workspaces: &[Workspace],
    bookmarks: &[PaletteSourceRow],
    history: &[PaletteSourceRow],
    knowledge: &[PaletteSourceRow],
    limit: usize,
) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    let mut push_if_match = |kind: PaletteEntryKind, title: &str, subtitle: &str, action_id: &str, boost: i32| {
        let best = fuzzy_score(query, title)
            .into_iter()
            .chain(fuzzy_score(query, subtitle).map(|s| s - 40))
            .max();
        if let Some(s) = best {
            entries.push(PaletteEntry {
                kind,
                title: title.to_string(),
                subtitle: subtitle.to_string(),
                action_id: action_id.to_string(),
                score: s + boost,
            });
        }
    };

    for (title, sub, aid) in builtin_palette_commands() {
        push_if_match(PaletteEntryKind::Command, title, sub, aid, 50);
    }
    for t in tabs {
        push_if_match(PaletteEntryKind::Tab, &t.title, &t.subtitle, &t.action_id, 40);
    }
    for w in workspaces {
        push_if_match(
            PaletteEntryKind::Workspace,
            &format!("Switch Workspace: {}", w.name),
            &w.id,
            &format!("workspace:{}", w.id),
            35,
        );
    }
    for b in bookmarks {
        push_if_match(PaletteEntryKind::Bookmark, &b.title, &b.subtitle, &b.action_id, 20);
    }
    for h in history {
        push_if_match(PaletteEntryKind::History, &h.title, &h.subtitle, &h.action_id, 10);
    }
    for (rank, k) in knowledge.iter().enumerate() {
        let bonus = fuzzy_score(query, &k.title)
            .into_iter()
            .chain(fuzzy_score(query, &k.subtitle).map(|s| s - 40))
            .max()
            .unwrap_or(300 - (rank as i32 * 20));
        entries.push(PaletteEntry {
            kind: PaletteEntryKind::Knowledge,
            title: k.title.clone(),
            subtitle: k.subtitle.clone(),
            action_id: k.action_id.clone(),
            score: bonus + 30,
        });
    }

    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.cmp(&b.title)));
    entries.truncate(limit.max(1));
    entries
}

// ============================================================================
// 4. Smart Tab Hibernation
// ============================================================================

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HibernatedTabSnapshot {
    pub tab_id: usize,
    pub url: String,
    pub title: String,
    pub scroll_y: f64,
    pub hibernated_at_ms: u64,
    pub estimated_saved_kb: u64,
}

#[derive(Clone, Debug)]
pub struct HibernationCandidate {
    pub tab_id: usize,
    pub url: String,
    pub title: String,
    pub active: bool,
    pub pinned: bool,
    pub audible: bool,
    pub idle_secs: u64,
    pub estimated_kb: u64,
}

pub struct TabHibernationManager {
    pub idle_threshold_secs: u64,
    snapshots: BTreeMap<usize, HibernatedTabSnapshot>,
}

impl Default for TabHibernationManager {
    fn default() -> Self {
        Self::new(600)
    }
}

impl TabHibernationManager {
    pub fn new(idle_threshold_secs: u64) -> Self {
        Self {
            idle_threshold_secs,
            snapshots: BTreeMap::new(),
        }
    }

    pub fn hibernate_tab(
        &mut self,
        tab_id: usize,
        url: &str,
        title: &str,
        scroll_y: f64,
        estimated_saved_kb: u64,
    ) -> HibernatedTabSnapshot {
        let snap = HibernatedTabSnapshot {
            tab_id,
            url: url.to_string(),
            title: title.to_string(),
            scroll_y,
            hibernated_at_ms: now_ms(),
            estimated_saved_kb,
        };
        self.snapshots.insert(tab_id, snap.clone());
        snap
    }

    /// Hibernates idle tabs while strictly protecting active, pinned, and audible tabs.
    pub fn hibernate_idle_candidates(
        &mut self,
        candidates: &[HibernationCandidate],
    ) -> Vec<HibernatedTabSnapshot> {
        let mut hibernated = Vec::new();
        for c in candidates {
            if c.active || c.pinned || c.audible || self.snapshots.contains_key(&c.tab_id) {
                continue;
            }
            if c.idle_secs >= self.idle_threshold_secs {
                hibernated.push(self.hibernate_tab(
                    c.tab_id,
                    &c.url,
                    &c.title,
                    0.0,
                    c.estimated_kb,
                ));
            }
        }
        hibernated
    }

    pub fn wake_tab(&mut self, tab_id: usize) -> Option<HibernatedTabSnapshot> {
        self.snapshots.remove(&tab_id)
    }

    pub fn is_hibernated(&self, tab_id: usize) -> bool {
        self.snapshots.contains_key(&tab_id)
    }

    pub fn hibernated_count(&self) -> usize {
        self.snapshots.len()
    }

    pub fn total_estimated_saved_kb(&self) -> u64 {
        self.snapshots.values().map(|s| s.estimated_saved_kb).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_persist_and_reassign_on_delete() {
        let tmp = tempfile::TempDir::new().unwrap();
        {
            let mut mgr = WorkspaceManager::open(tmp.path());
            mgr.create_workspace("work", "Work", "briefcase", "#2563eb")
                .unwrap();
            mgr.assign_tab(7, "work").unwrap();
            mgr.switch_workspace("work").unwrap();
            assert_eq!(mgr.tab_workspace(7), "work");
        }
        let mut reloaded = WorkspaceManager::open(tmp.path());
        assert_eq!(reloaded.active_id(), "work");
        assert_eq!(reloaded.tabs_in_workspace("work", &[1, 7]), vec![7]);
        reloaded.delete_workspace("work").unwrap();
        assert_eq!(reloaded.active_id(), DEFAULT_WORKSPACE_ID);
        assert_eq!(reloaded.tab_workspace(7), DEFAULT_WORKSPACE_ID);
    }

    #[test]
    fn split_view_ratio_swap_and_close() {
        let mut sv = SplitViewState::default();
        assert!(sv.open(1, 1).is_err());
        sv.open(1, 2).unwrap();
        sv.set_ratio(0.95);
        assert!((sv.ratio - 0.8).abs() < 1e-6);
        sv.swap();
        assert_eq!(sv.primary_tab_id, Some(2));
        assert_eq!(sv.secondary_tab_id, Some(1));
        sv.on_tab_closed(2);
        assert!(!sv.active);
    }

    #[test]
    fn command_palette_fuzzy_matches_and_ranks() {
        let ws = vec![Workspace {
            id: "research".into(),
            name: "Research".into(),
            icon: "book".into(),
            color: "#10b981".into(),
        }];
        let tabs = vec![PaletteSourceRow {
            title: "Rust Async Book".into(),
            subtitle: "https://rust-lang.github.io/async-book/".into(),
            action_id: "tab:3".into(),
        }];
        let res = build_command_palette("split", &tabs, &ws, &[], &[], &[], 8);
        assert!(res.iter().any(|e| e.action_id == "cmd:toggle_split"));
        let res_sub = build_command_palette("rsch", &tabs, &ws, &[], &[], &[], 8);
        assert!(res_sub.iter().any(|e| e.action_id == "workspace:research"));
    }

    #[test]
    fn hibernation_protects_active_pinned_and_audible() {
        let mut hm = TabHibernationManager::new(300);
        let cands = vec![
            HibernationCandidate {
                tab_id: 1,
                url: "https://active.example".into(),
                title: "Active".into(),
                active: true,
                pinned: false,
                audible: false,
                idle_secs: 999,
                estimated_kb: 100_000,
            },
            HibernationCandidate {
                tab_id: 2,
                url: "https://pinned.example".into(),
                title: "Pinned".into(),
                active: false,
                pinned: true,
                audible: false,
                idle_secs: 999,
                estimated_kb: 80_000,
            },
            HibernationCandidate {
                tab_id: 3,
                url: "https://audio.example".into(),
                title: "Music".into(),
                active: false,
                pinned: false,
                audible: true,
                idle_secs: 999,
                estimated_kb: 90_000,
            },
            HibernationCandidate {
                tab_id: 4,
                url: "https://idle.example".into(),
                title: "Old Doc".into(),
                active: false,
                pinned: false,
                audible: false,
                idle_secs: 450,
                estimated_kb: 64_000,
            },
        ];
        let done = hm.hibernate_idle_candidates(&cands);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].tab_id, 4);
        assert_eq!(hm.total_estimated_saved_kb(), 64_000);
        assert!(hm.is_hibernated(4));
        assert!(hm.wake_tab(4).is_some());
        assert!(!hm.is_hibernated(4));
    }
}
