---
plan_id: PLAN-029
status: archived
feature_name: AI 安全护栏、人机协同接管（HITL）、官方 Copilot APE 插件与操作录制回放（Tier 2C）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-029: AI 安全护栏、人机协同接管（HITL）、官方 Copilot APE 插件与操作录制回放（Tier 2C）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 2C 交付（零新增外部 crate）：

1. **`src/ai_guardrails.rs`**：域名白名单/黑名单、只读模式、高危动作人工审批闸门、间接提示词注入隔离包装（`UntrustedContentEnvelope` + 注入信号检测）与默认脱敏 `storageState` 导出/导入。
2. **`src/hitl_handoff.rs`**：HITL Live Handoff 会话管理器——遇到登录/2FA/CAPTCHA/支付确认时立即暂停 Agent、发出可见页签人工接管请求（绝不绕过），并在人工完成后无缝回交恢复。
3. **`src/action_recorder.rs`**：用户/Agent 操作录制、字段参数化、回放计划解析与 APE 插件清单 JSON 导出。
4. **`src/copilot_plugin.rs`**：官方内置 AI Copilot 侧边栏 APE 插件元数据与受控指令路由（总结页面、提问、录制控制、发起接管）。
5. **`src/mcp_server.rs`**：集成护栏校验、HITL 暂停闸门、自动录制与 7 个新工具（总计 25 个工具），并为 `extract_autodown` 附带隔离边界封装。

## 2. 验收标准（V-01..V-06）

- **V-01（护栏策略）**：域名白名单/黑名单（含 `*.example.com`）、只读模式拦截、高危动作生成 `approval_id` 审批后再放行且审批一次性消耗。
- **V-02（提示词注入隔离与脱敏存储态）**：页面内容中的闭合标签逃逸被中和、注入特征被标记；`storageState` 中的 token/session/JWT/password/Bearer 字段默认脱敏为 `[REDACTED]`。
- **V-03（HITL Live Handoff）**：遇登录/CAPTCHA 时发出接管请求并暂停当前 context 的后续变更工具；人工完成接管后恢复执行。
- **V-04（操作录制与参数化回放）**：录制 MCP 工具调用序列、参数化字段、解析回放变量并导出合法 APE 插件 JSON 清单。
- **V-05（官方 Copilot APE 插件）**：输出标准 `auto.autoscape.copilot` 清单，支持受控指令分发并与 `UntrustedContentEnvelope` 联动。
- **V-06（回归）**：`lib`、`auto-scape` bin、`plan029`、`plan028` 全绿且 `auto-scape` 无新增编译警告。

## 3. 任务清单

- [x] T-01 创建 `plan-029` 工作树、PLAN-029 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/ai_guardrails.rs`、`src/hitl_handoff.rs`、`src/action_recorder.rs`、`src/copilot_plugin.rs` 并在 `src/lib.rs` 导出
- [x] T-03 将护栏、HITL、录制与 7 个新工具接入 `src/mcp_server.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan029_guardrails_hitl_copilot.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-029 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-029`）。
- 2026-12-20 · stage: verification & review · 全部验收通过（零新增外部 crate，`auto-scape` 仅保留预存 2 条警告：`browsing_data_platform.rs:149`、`downloads.rs:417`）：
  - `cargo test --offline --lib`: 40 passed; 0 failed (0.53s)
  - `cargo build --offline --bin auto-scape`: PASS
  - `cargo test --offline --test autoscape_plan029_guardrails_hitl_copilot -- --test-threads=1`: 2 passed; 0 failed (0.26s)
  - `cargo test --offline --test autoscape_plan028_mcp_semantic_som_trace -- --test-threads=1`: 3 passed; 0 failed (0.94s)
