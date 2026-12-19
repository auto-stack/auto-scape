//! Built-in Task Manager (`Shift+Esc`) & Unified Resource Monitor (PLAN-039, Batch 2C).
//!
//! Aggregates the browser shell process, all multi-kernel tabs (`app://`, `add://`, WebView2,
//! APE tool tabs), installed APE extensions (including Tier-2 worker PID when running), and
//! headless AI agent contexts with safe hibernate/terminate controls.
//!
//! Zero external crate dependencies.

use crate::browser_shell::{AutoscapeHost, ShellAppKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskCategory {
    BrowserShell,
    WebViewTab,
    NativeAppSession,
    AutoDownDoc,
    ApeExtension,
    AiAgentContext,
}

impl TaskCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::BrowserShell => "主进程",
            Self::WebViewTab => "网页",
            Self::NativeAppSession => "原生应用",
            Self::AutoDownDoc => "文档",
            Self::ApeExtension => "扩展",
            Self::AiAgentContext => "AI 上下文",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskProcessRow {
    pub row_id: String,
    pub category: TaskCategory,
    pub title: String,
    pub detail: String,
    pub tab_index: Option<usize>,
    pub plugin_id: Option<String>,
    pub os_pid: Option<u32>,
    pub memory_kb: u64,
    pub status: String,
    pub can_hibernate: bool,
    pub can_terminate: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskManagerSnapshot {
    pub total_rows: usize,
    pub total_estimated_kb: u64,
    pub hibernated_saved_kb: u64,
    pub rows: Vec<TaskProcessRow>,
}

impl TaskManagerSnapshot {
    pub fn summary(&self) -> String {
        format!(
            "{} 项 · 估算 {:.1} MB · 已省 {:.1} MB",
            self.total_rows,
            self.total_estimated_kb as f64 / 1024.0,
            self.hibernated_saved_kb as f64 / 1024.0
        )
    }
}

pub fn format_kb(kb: u64) -> String {
    if kb >= 1024 {
        format!("{:.1} MB", kb as f64 / 1024.0)
    } else {
        format!("{kb} KB")
    }
}

pub fn capture_task_manager_snapshot(
    host: &AutoscapeHost,
    ai_context_ids: &[String],
) -> TaskManagerSnapshot {
    let mut rows = Vec::new();
    let hibernated_saved_kb = host.hibernation().total_estimated_saved_kb();

    // 1. Browser shell main process (cannot be terminated).
    rows.push(TaskProcessRow {
        row_id: "shell:main".into(),
        category: TaskCategory::BrowserShell,
        title: "AutoScape 浏览器主进程".into(),
        detail: format!("PID {}", std::process::id()),
        tab_index: None,
        plugin_id: None,
        os_pid: Some(std::process::id()),
        memory_kb: 42_000,
        status: "运行中".into(),
        can_hibernate: false,
        can_terminate: false,
    });

    // 2. Open tabs across all kernels.
    let active_idx = host.active_index();
    for (idx, tab) in host.tabs().iter().enumerate() {
        let is_hib = host.hibernation().is_hibernated(tab.id);
        let is_active = idx == active_idx;
        let is_audible = tab.playing_audio && !tab.muted;
        let (cat, base_kb) = match tab.committed.as_ref().map(|p| &p.target.kind) {
            Some(ShellAppKind::WebView) => (TaskCategory::WebViewTab, 96_000u64),
            Some(ShellAppKind::Node { .. }) => (TaskCategory::NativeAppSession, 18_000u64),
            Some(ShellAppKind::WebDoc) => (TaskCategory::AutoDownDoc, 8_000u64),
            Some(ShellAppKind::ApeToolTab { .. }) => (TaskCategory::ApeExtension, 12_000u64),
            _ => (TaskCategory::AutoDownDoc, 4_000u64),
        };
        let memory_kb = if is_hib { 1_024 } else { base_kb };
        let mut flags = Vec::new();
        if is_active {
            flags.push("当前");
        }
        if tab.pinned {
            flags.push("固定");
        }
        if is_audible {
            flags.push("播放中");
        }
        if is_hib {
            flags.push("已休眠");
        }
        if flags.is_empty() {
            flags.push("后台");
        }
        let can_hibernate = !is_active && !tab.pinned && !is_audible && !is_hib;
        rows.push(TaskProcessRow {
            row_id: format!("tab:{idx}"),
            category: cat,
            title: tab.title().to_string(),
            detail: tab.committed_address().unwrap_or("about:blank").to_string(),
            tab_index: Some(idx),
            plugin_id: None,
            os_pid: None,
            memory_kb,
            status: flags.join("·"),
            can_hibernate,
            can_terminate: host.tabs().len() > 1,
        });
    }

    // 3. Installed/running APE extensions (deduped by plugin_id).
    let ext_pid = host.ape_host().ext_host_pid();
    let mut seen_plugins = BTreeSet::new();
    for snap in host.ape_host().list_tab_snapshots() {
        if !seen_plugins.insert(snap.plugin_id.clone()) {
            continue;
        }
        rows.push(TaskProcessRow {
            row_id: format!("ape:{}", snap.plugin_id),
            category: TaskCategory::ApeExtension,
            title: format!("扩展: {}", snap.plugin_id),
            detail: ext_pid
                .map(|p| format!("Tier-2 PID {p}"))
                .unwrap_or_else(|| "Tier-1 沙箱线程".into()),
            tab_index: None,
            plugin_id: Some(snap.plugin_id),
            os_pid: ext_pid,
            memory_kb: if ext_pid.is_some() { 14_000 } else { 6_000 },
            status: if snap.err.is_empty() { "活跃".into() } else { "故障隔离".into() },
            can_hibernate: false,
            can_terminate: true,
        });
    }

    // 4. Headless AI agent contexts.
    for cid in ai_context_ids {
        rows.push(TaskProcessRow {
            row_id: format!("ai:{cid}"),
            category: TaskCategory::AiAgentContext,
            title: format!("AI 上下文: {cid}"),
            detail: "Headless 隔离上下文".into(),
            tab_index: None,
            plugin_id: None,
            os_pid: None,
            memory_kb: 16_000,
            status: "就绪".into(),
            can_hibernate: false,
            can_terminate: false,
        });
    }

    let total_estimated_kb = rows.iter().map(|r| r.memory_kb).sum();
    TaskManagerSnapshot {
        total_rows: rows.len(),
        total_estimated_kb,
        hibernated_saved_kb,
        rows,
    }
}

pub fn task_manager_hibernate_row(host: &mut AutoscapeHost, row_id: &str) -> Result<(), String> {
    let Some(idx_s) = row_id.strip_prefix("tab:") else {
        return Err(format!("row `{row_id}` cannot be hibernated"));
    };
    let idx = idx_s
        .parse::<usize>()
        .map_err(|_| format!("invalid tab row `{row_id}`"))?;
    host.hibernate_tab(idx, 64_000)
}

pub fn task_manager_terminate_row(host: &mut AutoscapeHost, row_id: &str) -> Result<(), String> {
    if row_id == "shell:main" {
        return Err("cannot terminate the main browser shell process".into());
    }
    if let Some(idx_s) = row_id.strip_prefix("tab:") {
        let idx = idx_s
            .parse::<usize>()
            .map_err(|_| format!("invalid tab row `{row_id}`"))?;
        return host.close_tab(idx);
    }
    if let Some(plugin_id) = row_id.strip_prefix("ape:") {
        host.ape_host_mut()
            .revoke(plugin_id)
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    Err(format!("row `{row_id}` cannot be terminated"))
}
