---
plan_id: PLAN-032
status: archived
feature_name: 工作区、分屏视图、命令面板 Ctrl+K、智能页签休眠与零警告治理（Wave 1）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-032: 工作区、分屏视图、命令面板 `Ctrl+K`、智能页签休眠与零警告治理（Wave 1）

## 1. 目标

按 [Design 33 · 超越 Chrome 的五波结构性演进设计](../design/autoscape/33-surpass-chrome-evolution.md)，完成 Wave 1：

1. **零警告治理**：清理 `auto-scape` 预存的 2 条编译警告（`browsing_data_platform.rs:149`、`downloads.rs:417`）。
2. **`src/workspace_ux.rs`**：`WorkspaceManager`（持久化 `workspaces.json`）、`SplitViewState`（双栏比例钳制/对调/关闭）、`fuzzy_score` + `build_command_palette`（跨页签/工作区/书签/历史/命令/知识记忆模糊检索）、`TabHibernationManager`（自动保护 active/pinned/audible 页签）。
3. **外壳与快捷键接线**：`src/browser_shell.rs`、`src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs`、`src/webview_probe.rs`（`Ctrl+K` 命令面板、`Ctrl+\` 分屏视图）。

## 2. 验收标准（V-01..V-05）

- **V-01（工作区）**：创建/重命名/切换/删除（页签回落 `default`）并持久化重启恢复。
- **V-02（分屏视图）**：开启双栏、比例钳制 `0.2..=0.8`、主副窗格对调、关闭页签自动收起。
- **V-03（命令面板 `Ctrl+K`）**：跨页签/工作区/书签/历史/内置命令模糊匹配排序。
- **V-04（智能页签休眠）**：正确休眠空闲页签并累计估算节省内存，跳过 active/pinned/audible，支持唤醒恢复。
- **V-05（`.at` UI 联动与零警告回归）**：`auto-scape` 零编译警告，`lib`、`bin`、`plan032`、`plan025`、`plan010` 全绿。

## 3. 任务清单

- [x] T-01 创建 Design 33、`plan-032` 工作树、PLAN-032 文档与路线图
- [x] T-02 清理 `auto-scape` 2 条预存编译警告并实现 `src/workspace_ux.rs`
- [x] T-03 接入 `src/browser_shell.rs`、`src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs`、`src/webview_probe.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan032_workspace_split_palette_hibernation.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-032 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-032`）。
- 2026-12-20 · stage: verification & review · 全部验收通过，**`auto-scape` 达到 0 warnings**：
  - `cargo test --offline --lib`: 45 passed; 0 failed (0.42s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan032_workspace_split_palette_hibernation -- --test-threads=1`: 2 passed; 0 failed (38.75s)
  - `cargo test --offline --test autoscape_plan025_daily_browsing -- --test-threads=1`: 5 passed; 0 failed (52.28s)
  - `cargo test --offline --test autoscape_plan010_omnibox_and_tabs -- --test-threads=1`: 3 passed; 0 failed (59.70s)
