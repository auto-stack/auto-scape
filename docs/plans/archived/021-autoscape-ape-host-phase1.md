---
plan_id: PLAN-021
status: archived
feature_name: AutoScape APE 宿主接入与双原生工具页签最小切片（APE Phase 1）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 4
total_steps: 4
---

# PLAN-021: AutoScape APE 宿主接入与双原生工具页签最小切片（APE Phase 1）

## 1. 目标

按 [AutoScape 扩展体系（APE 宿主）与双内核 DevTools 设计](../design/autoscape/extensions-and-devtools.md) 与 [ASE 实施路线](../design/strategy/ase-m0-delivery-roadmap.md) §4.7，在 `auto-scape` 中完成 APE Phase 1 落地：

1. 接入 `auto-ape`（`features = ["av"]`）与 `ExtensionRegistry::autoscape_default()`（`host_id = "autoscape"`）。
2. 落地 **Plugin Package / Execution Session / View Instance** 三层解耦与 **Tier 1** 同进程受控 AV 沙箱 + 后台工作线程异步执行，主 UI 线程零阻塞、零裸指针共享。
3. 将 `ui.editor_tab/v1` 接入 `AutoscapeHost` 与 `ShellAppKind::ApeToolTab`，支持**同一插件打开多个原生工具页签**：状态独立、插件设置共享、单页关闭只回收该实例、过期代次丢弃、超预算/异常故障隔离并保留上一正常帧（`last_good_view`）。

## 2. 验收标准（V-01..V-05）

- **V-01（分宿主准入与权限边界）**：`ExtensionRegistry::autoscape_default()` 拒绝 `host = "autoedit"` 插件；`ui.editor_tab/v1` 拒绝缺 `ui.render`、`.abc` 缺 `code.abc` 及第三方 `source` 载荷。
- **V-02（双原生工具页签状态独立与设置共享）**：同一 `ui.editor_tab/v1` AV 插件打开两个 `ShellTab`（`tab_a`、`tab_b`），各自事件更新各自独立状态与视图；修改共享插件设置后两端同步感知；AV 执行线程 ID 不同于 UI/测试主线程。
- **V-03（过期代次丢弃与单页回收）**：关闭 `tab_a` 仅回收该实例（`open_tab_count` 2 → 1），延迟到达或被取代的 `request_gen` 结果自动丢弃，`tab_b` 正常响应后续事件。
- **V-04（超预算故障隔离与保留上一正常帧）**：`tab_a` 触发死循环超过 `EditorTabExecConfig` 预算后仅自身进入 `Faulted` 且保留 `last_good_view`；`tab_b` 与 `AutoscapeHost` 保持 `Active` 且正常更新。
- **V-05（撤权/卸载同步清理）**：`revoke` / `uninstall` 触发 `reconcile_catalog`，取消在途任务并将活跃工具页签置为 `Faulted`。

## 3. 任务清单

- [x] T-01 接入 `auto-ape` 依赖与 `src/ape_host.rs`（`AutoscapeApeHost` + 后台工作线程 + `UiNode` 受检投影）
- [x] T-02 将 `ShellAppKind::ApeToolTab` 与 `ape_host` 接入 `src/browser_shell.rs` 及 `src/auto_shell.rs`
- [x] T-03 编写并运行 `tests/autoscape_ape_host_phase1.rs`（V-01..V-05）及现有 MVP/恢复/下载回归
- [x] T-04 独立复审、合并、归档 `docs/plans/archived/021-autoscape-ape-host-phase1.md`、更新路线文档并清理 `scape-021` worktree

## 4. 复审记录

- 2026-12-08 · stage: new · PLAN-021 r1 · 启动实施。
- 2026-12-08 · stage: review & merge · PLAN-021 r1 · outcome: pass：
  1. **实现交付**：`Cargo.toml` 接入 `auto-ape`（`features = ["av"]`）；新增 `src/ape_host.rs`（`AutoscapeApeHost`、`ExtensionRegistry::autoscape_default()`、后台 AV 工作线程、`EditorTabManager` 三层解耦、`PluginStorage` 设置持久化、`project_ui_node_to_view` 受检 AutoUI 投影）；`src/browser_shell.rs` 与 `src/auto_shell.rs` 接入 `ShellAppKind::ApeToolTab`、`open_ape_tool_tab`、`dispatch_ape_tab_event`、`poll_ape_updates` 与 `ShellMsg::ApeTabAction`。
  2. **V-01..V-05 验证（`tests/autoscape_ape_host_phase1.rs`）**：5/5 PASS（`p021_v01_host_isolation_and_admission`、`p021_v02_dual_tool_tabs_independent_state_and_shared_settings`、`p021_v03_stale_generation_drop_and_single_tab_reclamation`、`p021_v04_over_budget_fault_isolation_and_last_good_view`、`p021_v05_revoke_and_uninstall_reconciliation`）。
  3. **回归门禁**：`cargo build --offline -j 4 --bin auto-scape` 通过；`autoscape_downloads_view`（8/8 PASS，`46.92s`）、`autoscape_session_recovery`（5/5 PASS，`26.79s`）、`autoscape_windows_browser_mvp`（7/7 PASS，`48.62s`）。
  4. **独立复审**：UI 线程零阻塞执行 AV、无裸指针跨线程共享、无 workaround；Phase 2（`browser.proxy`）与 Phase 3（ADP）前置条件均已就绪。
