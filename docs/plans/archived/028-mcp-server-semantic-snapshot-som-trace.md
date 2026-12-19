---
plan_id: PLAN-028
status: archived
feature_name: 内置 MCP Server、三内核 LLM 语义快照 Ref ID、SoM 视觉定位与智能等待/Trace（Tier 2B）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
---

# PLAN-028: 内置 MCP Server、三内核 LLM 语义快照 Ref ID、SoM 视觉定位与智能等待/Trace（Tier 2B）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 2B 交付（零新增外部 crate）：

1. **`src/ai_snapshot.rs`**：三内核统一语义快照（`Node`/`Gallery`/`WebDoc`/`ApeToolTab`/`WebView`）与 Ref ID（`@e1`..`@en`）、Chrome CDP `Accessibility.getFullAXTree` 解析与降噪压缩、增量 Diff、Set-of-Marks（SoM）视觉标注与安全 JS 脚本、可操作性检查、事件驱动智能等待、JS 对话框策略与 Trace 录制导出。
2. **`src/mcp_server.rs`**：标准 MCP 2024-11-05 Server（18 个工具 JSON Schema），支持 `--mcp-stdio` 与仅绑定 `127.0.0.1` 的 HTTP/SSE（`GET /health`、`GET /sse`、`POST /mcp`），每步自动写入 `TraceRecorder`。
3. **`src/main.rs`**：接入 `--mcp-stdio` 与 `--mcp-port <port>` 无窗启动入口。

## 2. 验收标准（V-01..V-06）

- **V-01（MCP Stdio 子进程全链路）**：握手 → `tools/list` → `tab_open(app://auto.demo.counter/)` → `snapshot` → `click(@eN)` → `snapshot(diff=true)` 验证计数递增 `0 -> 1`。
- **V-02（MCP 回环 HTTP & SSE）**：`/health`、`/sse`（`event: endpoint` + `data: /mcp`）与 `POST /mcp` 全通。
- **V-03（CDP AXTree 解析、Token 压缩与可操作性检查）**：过滤 `ignored`/噪声节点并生成紧凑 `@eN`，拒绝禁用/隐藏/非交互节点。
- **V-04（SoM 与正文蒸馏）**：`extract_autodown` 提纯脏 HTML 为 AutoDown；`screenshot_som` 输出 `@eN` 标注列表。
- **V-05（智能等待、对话框策略与 Trace 导出）**：`wait_for`、`set_dialog_policy` 与 `trace_export` 落盘校验完整调用轨迹。
- **V-06（回归）**：`lib`、`auto-scape` bin、`plan028`、`plan027`、`adp_devtools_phase3` 全绿且 `auto-scape` 无新增编译警告。

## 3. 任务清单

- [x] T-01 创建 `plan-028` 工作树、PLAN-028 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/ai_snapshot.rs` 并在 `src/lib.rs` 导出（含单测）
- [x] T-03 实现 `src/mcp_server.rs` 并在 `src/lib.rs` 导出
- [x] T-04 接入 `src/main.rs` 的 `--mcp-stdio` 与 `--mcp-port`
- [x] T-05 编写并运行 `tests/autoscape_plan028_mcp_semantic_som_trace.rs` 与回归套件
- [x] T-06 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-028 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-028`）。
- 2026-12-20 · stage: verification & review · 全部验收通过（零新增外部 crate，`auto-scape` 仅保留预存 2 条警告：`browsing_data_platform.rs:149`、`downloads.rs:417`）：
  - `cargo test --offline --lib`: 34 passed; 0 failed (0.42s)
  - `cargo build --offline --bin auto-scape`: PASS
  - `cargo test --offline --test autoscape_plan028_mcp_semantic_som_trace -- --test-threads=1`: 3 passed; 0 failed (1.29s)
  - `cargo test --offline --test autoscape_plan027_adp_v2_cdp_headless -- --test-threads=1`: 3 passed; 0 failed (1.23s)
  - `cargo test --offline --test autoscape_adp_devtools_phase3 -- --test-threads=1`: 5 passed; 0 failed (2.48s; 首跑 `p023_v04` 15s WebView2 退出抖动，重跑即绿)
