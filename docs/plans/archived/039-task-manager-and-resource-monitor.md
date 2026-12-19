---
plan_id: PLAN-039
status: archived
feature_name: 内置任务管理器（Shift+Esc）与统一资源监控（第二批）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-039: 内置任务管理器（`Shift+Esc`）与统一资源监控（第二批）

## 1. 目标

按 [Design 34 · 第二批演进设计](../design/autoscape/34-batch2-daily-chrome-replacement.md)，完成内置任务管理器与统一资源监控（零新增外部 crate、保持 `auto-scape` 0 warnings）：

1. **`src/task_manager.rs`**：`TaskCategory`、`TaskProcessRow`、`TaskManagerSnapshot`、`capture_task_manager_snapshot`（聚合主进程、三内核页签、APE 扩展进程及 Tier-2 Worker PID、AI headless 上下文）、`task_manager_hibernate_row`、`task_manager_terminate_row`（严格拒绝终止 `shell:main`，保护 active/pinned/audible 页签免于休眠）。
2. **快捷键与 UI 接线**：`webview_probe.rs` 优先转发 `Shift+Esc`（`open_task_manager`）；`front/types.at` 新增 `TaskRowItem`；`front/app.at` 新增 `Shift+Escape` 绑定与任务管理器浮层（仅展开时渲染）；`auto_shell.rs` 与 `browser_shell.rs` 完整联动；`Ctrl+K` 增加 `cmd:open_task_manager`。
3. **MCP 工具**：新增 `task_manager_list`。

## 2. 验收标准（V-01..V-05）

- **V-01（统一快照）**：同时反映主进程、多内核页签、APE 插件与 AI 上下文，统计总估算内存与休眠节省。
- **V-02（安全护栏）**：严禁终止 `shell:main`；休眠跳过 active/pinned/audible 页签。
- **V-03（休眠与结束动作）**：支持从任务管理器休眠空闲页签及关闭目标页签。
- **V-04（`.at` UI 与 `Shift+Esc`）**：`OpenTaskManager` / `TaskManagerHibernate` / `TaskManagerEnd` 派发同步正确。
- **V-05（MCP 工具与回归）**：`task_manager_list` 可用；`lib`、`bin`（0 warnings）、`plan039`、`plan032`、`plan010` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-039` 工作树、PLAN-039 文档与路线图
- [x] T-02 实现 `src/task_manager.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `workspace_ux.rs`、`browser_shell.rs`、`webview_probe.rs`、`front/types.at`、`front/app.at`、`auto_shell.rs`、`mcp_server.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan039_task_manager_monitor.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-039 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-039`）。
- 2026-12-20 · stage: verification & review · 全部验收一次通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 53 passed; 0 failed (0.41s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan039_task_manager_monitor -- --test-threads=1`: 2 passed; 0 failed (18.74s)
  - `cargo test --offline --test autoscape_plan032_workspace_split_palette_hibernation -- --test-threads=1`: 2 passed; 0 failed (21.22s)
  - `cargo test --offline --test autoscape_plan010_omnibox_and_tabs -- --test-threads=1`: 3 passed; 0 failed (41.01s)
