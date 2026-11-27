---
plan_id: PLAN-009
status: archived
feature_name: WebView2 新窗口与右键菜单新标签页打开
author: [Codex]
created_at: 2026-11-27
updated_at: 2026-11-27
plan_revision: 1
current_step: 5
total_steps: 5
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-009] WebView2 新窗口与右键菜单新标签页打开

## 0. 变更摘要

拦截 WebView2 的 `NewWindowRequested` 事件与 `ContextMenuRequested` 链接右键菜单，将 `<a target="_blank">`、`window.open()`、中键点击及“在新标签页中打开链接”统一路由到 AutoScape 宿主的新页签，取代 WebView2 默认弹出的独立系统窗口。

## 1. 目标

用户在网页（如 B 站）点击视频链接或右键选择“在新标签页中打开链接”时，AutoScape 在内部新建页签并导航到目标 HTTP/HTTPS 地址；非 HTTP/HTTPS 自定义 scheme 继续按安全边界拦截。

## 2. 技术方案

- `src/webview_probe.rs`：在 `configure_security_and_handlers` 注册 `add_NewWindowRequested` 与 `ICoreWebView2_11::add_ContextMenuRequested`。对允许的 `http`/`https` 链接设置 `SetHandled(true)` 并发出 `WebViewOutcome::OpenNewTab { opener_tab_id, url }`；右键菜单检测到链接时移除默认 `openLinkInNewWindow` 并在首位插入自定义项 `"在新标签页中打开链接"`。
- `src/browser_shell.rs`：在 `sync_webview_probe` 处理 `WebViewOutcome::OpenNewTab`，校验来源页签仍存在后调用 `new_tab()` 与 `navigate(&url)`。

## 3. 执行步骤

- [x] T-01 分配 PLAN-009 并创建工作树 `D:/autostack/.wt/scape-009/auto-scape`（分支 `codex/plan-009-dev`）。
- [x] T-02 在 `src/webview_probe.rs` 与 `src/browser_shell.rs` 实现 `NewWindowRequested` 与 `ContextMenuRequested` 新页签路由。
- [x] T-03 新增 `tests/autoscape_webview_new_tab.rs` 并更新 `docs/specs/auto-shell.md`。
- [x] T-04 在工作树构建并运行 `autoscape_webview_new_tab`、`autoscape_windows_browser_mvp` 与 `autoscape_webview_probe`。
- [x] T-05 复审、`--ff-only` 合入 `main`、归档计划、清理工作树并重建主检出 `auto-scape.exe`。

## 9. 复审记录

2026-11-27 · stage: new · PLAN-009 r1 · outcome: pass · next: work（用户授权作为新计划实现）。

2026-11-27 · stage: work | plan_id: PLAN-009 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-009/auto-scape | branch: codex/plan-009-dev | code_commit: 5f7456875458681fac6e31a91e9b8b4e60f3e216 | evidence: `autoscape_webview_new_tab` 2/2（`p009_v01` 4.92s、`p009_v02` 2.90s，均 ≤10s）、`autoscape_webview_probe` 5/5（20.17s）、`autoscape_windows_browser_mvp` 7/7（34.51s）全部通过，零新增警告。

2026-11-27 · stage: review | plan_id: PLAN-009 | plan_revision: r1 | review_scope: final | outcome: pass | reviewed_commit: 5f7456875458681fac6e31a91e9b8b4e60f3e216 | evidence: 核对 `NewWindowRequested` 与 `ContextMenuRequested` 实现、`auto-shell.md` 规范增量与实测结果，满足目标与安全边界（注：同会话复审）。

2026-11-27 · stage: merge | key: PLAN-009:r1 | outcome: pass | checkpoints: landed (--ff-only main=5f7456875458681fac6e31a91e9b8b4e60f3e216), canonical_verified (docs/specs/auto-shell.md sha256=CDC9C1E42C6D1F248CBD027B314B3171F1DA26B0E07DD4A4B191B7FC83E21256), archived (docs/plans/archived/009-webview-new-tab-and-context-menu.md)
