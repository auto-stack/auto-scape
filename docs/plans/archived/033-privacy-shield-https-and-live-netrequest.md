---
plan_id: PLAN-033
status: archived
feature_name: 实时隐私护盾、URL 追踪参数剥离、HTTPS-Only 与 WebView2 netRequest 真阻断（Wave 2）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-033: 实时隐私护盾、URL 追踪参数剥离、HTTPS-Only 与 WebView2 `netRequest` 真阻断（Wave 2）

## 1. 目标

按 [Design 33 · 超越 Chrome 的五波结构性演进设计](../design/autoscape/33-surpass-chrome-evolution.md)，完成 Wave 2（零新增外部 crate、保持 `auto-scape` 零警告）：

1. **`src/privacy_shield.rs`**：`strip_tracking_params`（剥离 `utm_*`/`fbclid`/`gclid`/`dclid`/`msclkid`/`yclid`/`mc_eid`/`mc_cid`/`igshid`/`spm`/`_hsenc`/`_hsmi`/`mkt_tok`/`ref_src`/`si`，保留功能参数与 `#fragment`）、`HttpsOnlyMode`（豁免回环地址与单站例外）、`PrivacyShield`（按站旁路与拦截计数）以及 `build_fingerprint_defense_script()`。
2. **宿主页与 WebView2 真拦截接线**：`AutoscapeHost` 自动安装 `auto.autoscape.adblock` 规则、导航时自动剥离追踪参数；`webview_probe.rs` 的 `WebResourceRequested` 接入 `shield_net_engine` 返回 `403 Blocked by AutoScape Privacy Shield`。
3. **UI 与 MCP 联动**：`.at` 新增 `TogglePrivacyShield`、`SyncPrivacyShield(bool, int, str)`；`mcp_server.rs` 新增 `privacy_shield_status` 工具。

## 2. 验收标准（V-01..V-05）

- **V-01（追踪参数剥离）**：移除全部追踪参数，完整保留功能参数顺序与 `#fragment`。
- **V-02（HTTPS-Only）**：升级公网 `http://`，严格豁免 `127.0.0.1`/`localhost`/`[::1]` 与单站例外。
- **V-03（护盾旁路与计数）**：全局/单站开关生效，按站记录拦截数与剥离数。
- **V-04（宿主导航与 WebView2 规则联动）**：`AutoscapeHost` 默认装入广告拦截规则，`cmd:toggle_shield` 生效，导航不破坏回环地址。
- **V-05（MCP 与回归）**：`privacy_shield_status` 可用；`lib`、`bin`（0 warnings）、`plan033`、`plan031`、`plan029`、`plan027` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-033` 工作树、PLAN-033 文档与路线图
- [x] T-02 实现 `src/privacy_shield.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `src/browser_shell.rs`、`src/webview_probe.rs`、`src/front/app.at`、`src/auto_shell.rs`、`src/mcp_server.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan033_privacy_shield_and_live_netrequest.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-033 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-033`）。
- 2026-12-20 · stage: verification & review · 全部验收通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 47 passed; 0 failed (0.54s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan033_privacy_shield_and_live_netrequest -- --test-threads=1`: 2 passed; 0 failed (0.01s)
  - `cargo test --offline --test autoscape_plan031_net_request_profiles_backend -- --test-threads=1`: 4 passed; 0 failed (0.00s)
  - `cargo test --offline --test autoscape_plan029_guardrails_hitl_copilot -- --test-threads=1`: 2 passed; 0 failed (0.55s)
  - `cargo test --offline --test autoscape_plan027_adp_v2_cdp_headless -- --test-threads=1`: 3 passed; 0 failed (2.82s)
