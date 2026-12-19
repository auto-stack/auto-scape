---
plan_id: PLAN-027
status: archived
feature_name: ADP v2 跨进程控制协议、WebView2 CDP 桥接与 Headless 模式（Tier 2A）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
---

# PLAN-027: ADP v2 跨进程控制协议、WebView2 CDP 桥接与 Headless 模式（Tier 2A）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 2A 交付（零新增外部 crate 依赖）：

1. **Headless 基础层 `src/headless.rs`**：`HeadlessViewport`、`ResourceBlockPolicy`/`ResourceBlockStats`（`ai-fast` 阻断图片/媒体/字体/追踪域名/通配符）、`HeadlessContextPool`（隔离/临时上下文池与自动清理）。
2. **WebView2 通用 CDP 桥接与资源阻断（`src/webview_probe.rs`、`src/browser_shell.rs`）**：`CallDevToolsProtocolMethod` 通用透传（`CdpSend`/`CdpResponse`）与 `WebResourceRequested` 403 拦截。
3. **ADP v2 协议与跨进程网关（`src/adp.rs`、`src/adp_gateway.rs`、`src/main.rs`）**：保留 `adp/v1` 全量兼容，新增 `browser.version`、`tabs.*`、`page.*`、`cdp.send`；纯 Rust 实现仅绑定 `127.0.0.1` 的 HTTP（`/json/version`、`/json/list`、`POST /adp`）、RFC 6455 WebSocket（`/ws`）与 stdio JSON-RPC 2.0 网关；接入 `--headless`、`--viewport`、`--block-resources`、`--remote-debugging-port`、`--adp-stdio`。

## 2. 验收标准（V-01..V-06）

- **V-01（Headless 无窗启动与脚本执行）**：PASS
- **V-02（HTTP JSON-RPC 与发现端点）**：PASS
- **V-03（RFC 6455 WebSocket JSON-RPC 客户端实测）**：PASS（含 Ping→Pong、握手矢量校验与 Close）
- **V-04（Stdio JSON-RPC 子进程）**：PASS
- **V-05（并发临时上下文池隔离与清理）**：PASS
- **V-06（CDP 桥接与资源阻断策略）**：PASS

## 3. 任务清单

- [x] T-01 创建 `plan-027` 工作树、PLAN-027 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/headless.rs` 并在 `src/lib.rs` 导出（含单测）
- [x] T-03 在 `src/webview_probe.rs` 与 `src/browser_shell.rs` 接入 CDP 桥接与资源阻断
- [x] T-04 升级 `src/adp.rs` 至 ADP v2 并新增 `src/adp_gateway.rs`（HTTP/WS/Stdio，含 RFC 6455 单测）
- [x] T-05 接入 `src/main.rs` CLI 参数，编写并运行 `tests/autoscape_plan027_adp_v2_cdp_headless.rs` 与回归套件
- [x] T-06 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-027 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-027`）。
- 2026-12-20 · stage: review & merge · PLAN-027 r1 · outcome: pass：
  1. **零新增依赖**：`Cargo.toml` / `Cargo.lock` 零变更，SHA-1 与 Base64 通过 RFC 6455 §1.3 测试向量校验；网关严格仅绑定 `127.0.0.1`。
  2. **验证结果（全部首轮 PASS，`auto-scape` 无新增编译警告）**：
     - `cargo test --offline --lib`：**32/32 PASS（0.41s）**
     - `cargo build --offline --bin auto-scape`：**PASS（26.48s）**
     - `autoscape_plan027_adp_v2_cdp_headless`：**3/3 PASS（1.93s）**
     - `autoscape_adp_devtools_phase3`：**5/5 PASS（2.63s）**
     - `autoscape_plan025_daily_browsing`：**5/5 PASS（18.86s）**
     - `autoscape_plan026_export_bookmarks_reader_tabs`：**3/3 PASS（26.00s）**
