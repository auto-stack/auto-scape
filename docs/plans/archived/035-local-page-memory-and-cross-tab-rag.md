---
plan_id: PLAN-035
status: archived
feature_name: 本地多语言语义页面记忆与跨页签 RAG 引擎（Wave 4）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-035: 本地多语言语义页面记忆与跨页签 RAG 引擎（Wave 4）

## 1. 目标

按 [Design 33 · 超越 Chrome 的五波结构性演进设计](../design/autoscape/33-surpass-chrome-evolution.md)，完成 Wave 4（零新增外部 crate、保持 `auto-scape` 零警告）：

1. **`src/page_memory.rs`**：`tokenize_multilingual`（英文/数字词 + CJK 单字/双字）、分块（~600 字符）、BM25（`k1=1.5`, `b=0.75`）、原子持久化 `<config_home>/page-memory.json`；自动豁免 `in_private` 与敏感 URL（`login`/`signin`/`oauth`/`checkout`/`payment`/`password`/`token`/`bank`）；支持 `forget_url`/`forget_domain`/`clear_all` 与跨页签 RAG 合成（带 `UntrustedContentEnvelope` 隔离边界）。
2. **`src/browser_shell.rs`**：持有 `page_memory: PageMemoryIndex`，在 `Ctrl+K` 命令面板中实时混排前 3 条知识记忆命中（`PaletteEntryKind::Knowledge`）。
3. **`src/mcp_server.rs`**：新增 4 个 MCP 工具：`memory_index_page`、`memory_search`、`memory_forget`、`tabs_synthesize`。

## 2. 验收标准（V-01..V-05）

- **V-01（多语言 BM25 检索）**：中英文查询都能准确命中并按相关性排序。
- **V-02（隐私豁免）**：`in_private == true` 与敏感 URL 绝不被索引。
- **V-03（持久化与遗忘）**：重启后可查，按 URL/域名遗忘立即生效。
- **V-04（跨页签 RAG 合成）**：聚合并按查询筛选多页签上下文，附带 `UntrustedContentEnvelope`。
- **V-05（`Ctrl+K` 联动、MCP 工具与回归）**：`lib`、`bin`（0 warnings）、`plan035`、`plan032`、`plan029` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-035` 工作树、PLAN-035 文档与路线图
- [x] T-02 实现 `src/page_memory.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `src/browser_shell.rs`（`Ctrl+K` 知识命中）与 `src/mcp_server.rs`（4 个新工具）
- [x] T-04 编写并运行 `tests/autoscape_plan035_page_memory_and_rag.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-035 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-035`）。
- 2026-12-20 · stage: verification & review · 修复了 `build_command_palette` 对 BM25 正文命中知识条目误二次过滤的缺陷后，全部验收通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 50 passed; 0 failed (0.62s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings，将在 PLAN-036 收尾总回归中再次核验)
  - `cargo test --offline --test autoscape_plan035_page_memory_and_rag -- --test-threads=1`: 2 passed; 0 failed (0.01s)
  - `cargo test --offline --test autoscape_plan032_workspace_split_palette_hibernation -- --test-threads=1`: 2 passed; 0 failed (30.78s)
  - `cargo test --offline --test autoscape_plan029_guardrails_hitl_copilot -- --test-threads=1`: 2 passed; 0 failed (0.41s)
