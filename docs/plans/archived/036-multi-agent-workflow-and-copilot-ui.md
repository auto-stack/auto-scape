---
plan_id: PLAN-036
status: archived
feature_name: 多 Agent 并发工作流编排器、实时 AI Copilot 侧栏 UI 与全量回归收口（Wave 5）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-036: 多 Agent 并发工作流编排器、实时 AI Copilot 侧栏 UI 与全量回归收口（Wave 5）

## 1. 目标

按 [Design 33 · 超越 Chrome 的五波结构性演进设计](../design/autoscape/33-surpass-chrome-evolution.md)，完成 Wave 5 收官（零新增外部 crate、保持 `auto-scape` 零警告）：

1. **`src/agent_orchestrator.rs`**：`WorkflowTaskSpec`、`WorkflowAction`、`WorkflowRunConfig`、`TaskExecutionReport`、`WorkflowRunReport`、`AgentOrchestrator::run_workflow` —— 有界并发工作线程各自构造无 COM 探针的隔离 headless `AutoscapeHost`，执行护栏/HITL 暂停检查、AutoDown 蒸馏压缩率统计与可选自动写入 `PageMemoryIndex`。
2. **实时 AI Copilot 侧栏 UI**：在 `src/browser_shell.rs`、`src/front/app.at`、`src/auto_shell.rs` 增加 `ToggleCopilotSidebar`、`EditCopilotPrompt(str)`、`SubmitCopilotPrompt`、`SyncCopilotSidebar(bool, str, str, int)`（仅在展开时渲染右侧浮层，零破坏既有布局），联动 `copilot_plugin::build_copilot_bundle` 与 `page_memory`，并打通 `cmd:toggle_copilot`。
3. **MCP 工具扩展**：在 `src/mcp_server.rs` 增加 `agent_run_workflow` 与 `workspace_manage`（总计 **33** 个 MCP 工具）。

## 2. 验收标准（V-01..V-05）

- **V-01（有界并发多 Agent 工作流）**：同时执行 `app://` Counter 交互与脏 HTML AutoDown 蒸馏，输出完整压缩率与汇总报告。
- **V-02（护栏阻断与 HITL 暂停）**：工作流中遇禁止域名被拦截、遇活跃 HITL 暂停标记 `paused_for_hitl`。
- **V-03（自动记忆入库）**：`index_to_memory: true` 自动写入 `PageMemoryIndex` 并可检索。
- **V-04（实时 AI Copilot 侧栏 `.at` UI）**：开关/输入/提交产生加固 `UntrustedContentEnvelope` 提示响应并同步状态。
- **V-05（MCP 33 工具与全量零警告回归）**：`lib`、`bin`（0 warnings）及 `plan028`..`plan036` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-036` 工作树、PLAN-036 文档与路线图
- [x] T-02 实现 `src/agent_orchestrator.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 AI Copilot 侧栏（`browser_shell.rs`、`front/app.at`、`auto_shell.rs`）与 MCP 2 新工具
- [x] T-04 编写并运行 `tests/autoscape_plan036_agent_workflow_and_e2e.rs` 与全量跨计划回归
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-036 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-036`）。
- 2026-12-20 · stage: verification & review · 全部验收与全量跨计划回归一次通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 50 passed; 0 failed (0.42s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `autoscape_plan036_agent_workflow_and_e2e`: 2 passed; 0 failed (39.95s)
  - `autoscape_plan035_page_memory_and_rag`: 2 passed; 0 failed (0.01s)
  - `autoscape_plan034_vault_totp_and_encrypted_sync`: 2 passed; 0 failed (1.03s)
  - `autoscape_plan033_privacy_shield_and_live_netrequest`: 2 passed; 0 failed (0.01s)
  - `autoscape_plan032_workspace_split_palette_hibernation`: 2 passed; 0 failed (22.09s)
  - `autoscape_plan031_net_request_profiles_backend`: 4 passed; 0 failed (0.00s)
  - `autoscape_plan030_app_sandbox_and_services`: 6 passed; 0 failed (0.05s)
  - `autoscape_plan029_guardrails_hitl_copilot`: 2 passed; 0 failed (0.31s)
  - `autoscape_plan028_mcp_semantic_som_trace`: 3 passed; 0 failed (1.54s)
