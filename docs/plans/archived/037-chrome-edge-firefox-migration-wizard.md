---
plan_id: PLAN-037
status: archived
feature_name: Chrome / Edge / Firefox 一键迁移向导（第二批）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-037: Chrome / Edge / Firefox 一键迁移向导（第二批）

## 1. 目标

按 [Design 34 · 第二批演进设计](../design/autoscape/34-batch2-daily-chrome-replacement.md)，完成一键迁移向导（零新增外部 crate、保持 `auto-scape` 0 warnings）：

1. **`src/browser_migration.rs`**：探测本机 Chrome / Edge / Firefox Profile；解析 Chromium `Bookmarks` JSON（嵌套目录、危险协议过滤、大小写不敏感 URL 去重）；RFC 4180 CSV 解析并将 Chrome/Edge/Bitwarden 导出密码直接加密写入 `CredentialVault`（绝不向日志/报告泄漏明文）；支持搜索引擎与历史记录 JSON 导入。
2. **`src/browser_shell.rs`**：新增 `detect_migration_sources()` 与 `import_chromium_bookmarks_json(path)`（写入 `bookmarks` 与 `bookmark_meta_map` 并持久化）。
3. **`src/mcp_server.rs`**：新增 `migration_import` MCP 工具（`detect` / `bookmarks_json` / `passwords_csv`，永不返回明文密码）。

## 2. 验收标准（V-01..V-05）

- **V-01（浏览器探测）**：准确识别模拟 Chrome / Edge / Firefox Profile 目录与文件标记。
- **V-02（书签 JSON 导入）**：递归还原嵌套文件夹路径，拦截 `javascript:`/`data:`/`file:`，全局 URL 去重。
- **V-03（RFC 4180 CSV 密码加密迁入）**：支持引号转义与逗号字段，直接加密写入 `CredentialVault` 并验证精确源解锁读取。
- **V-04（宿主持久化）**：`AutoscapeHost::import_chromium_bookmarks_json` 落盘且保持重复导入幂等。
- **V-05（MCP 与回归）**：`migration_import` 可用且零明文泄漏；`lib`、`bin`（0 warnings）、`plan037`、`plan034` 全绿。

## 3. 任务清单

- [x] T-01 创建 Design 34、`plan-037` 工作树、PLAN-037 文档与路线图
- [x] T-02 实现 `src/browser_migration.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `src/browser_shell.rs` 与 `src/mcp_server.rs`（`migration_import`）
- [x] T-04 编写并运行 `tests/autoscape_plan037_browser_migration.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-037 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-037`）。
- 2026-12-20 · stage: verification & review · 全部验收一次通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 52 passed; 0 failed (0.42s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan037_browser_migration -- --test-threads=1`: 2 passed; 0 failed (0.87s)
  - `cargo test --offline --test autoscape_plan034_vault_totp_and_encrypted_sync -- --test-threads=1`: 2 passed; 0 failed (1.37s)
