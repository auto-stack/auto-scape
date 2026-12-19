---
plan_id: PLAN-031
status: archived
feature_name: 多窗口/InPrivate/多 Profile、扩展站点权限、`browser.netRequest` 与跨平台 `WebEngineBackend`（Tier 3B）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-031: 多窗口/InPrivate/多 Profile、扩展站点权限、`browser.netRequest` 与跨平台 `WebEngineBackend`（Tier 3B）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 3B 收官交付（零新增外部 crate）：

1. **`src/net_request.rs`**：
   - `CAP_BROWSER_NET_REQUEST = "browser.net_request"` 受控声明式网络拦截原语（MV3 风格 `Block` / `Redirect` / `ModifyHeaders`）。
   - 插件作用域规则表、确定性优先级匹配、异常/禁用/吊销时原子回滚与请求统计（`NetRequestStats`）。
   - 内置官方广告与跟踪器拦截 APE 插件清单（`auto.autoscape.adblock`）与默认规则包。
2. **`src/web_engine.rs`**：
   - 跨平台 `WebEngineBackend` trait（`WindowsWebView2` / `MacOsWkWebView` / `LinuxWebKitGtk` / `HeadlessMock`），包含 `WindowsWebView2Descriptor` 与 `StubWebEngineBackend`。
   - `ProfileMode`（`Standard` / `InPrivate`）、`ProfileManager`（多 Profile CRUD + 无痕临时隔离与关闭自动擦除）。
   - `WindowCoordinator`（多窗口 -> Profile 绑定与焦点/关闭生命周期）与 `AutoOsSurfaceAttachment`（记录 PLAN-005 跨仓合成器接缝元数据）。
3. **`src/site_permissions.rs`**：保持 `Camera=0`、`Microphone=1`、`Location=2` 不变，向后兼容新增 `Notifications=3`、`Clipboard=4`、`Autoplay=5`、`Popups=6`、`PersistentStorage=7`。
4. **`src/ape_host.rs` & `src/browser_shell.rs`**：导出 `CAP_BROWSER_NET_REQUEST` 常量并在 `AutoscapeHost` 中挂载 `NetRequestEngine`（只增不改现有合同）。

## 2. 验收标准（V-01..V-05）

- **V-01（`browser.netRequest` 与广告拦截插件）**：权限闸门拒绝未授权插件，按优先级执行阻断/重定向/改写请求头，吊销/故障回滚恢复默认放行，官方规则包拦截常见广告跟踪域名。
- **V-02（多 Profile、InPrivate 与多窗口）**：标准 Profile 隔离创建/切换/删除；InPrivate 会话数据仅存临时区并在关闭时自动清空；多窗口正确绑定/解绑 Profile。
- **V-03（扩展站点权限）**：新权限变体编号/标签/持久化顺序正确，旧 3 项完全兼容。
- **V-04（跨平台 `WebEngineBackend` 与 AutoOS 接缝）**：`StubWebEngineBackend` 实现完整 trait 契约，`WindowsWebView2Descriptor` 与 `AutoOsSurfaceAttachment` 元数据完整。
- **V-05（全量回归）**：`lib`、`auto-scape` bin 及 `plan027`..`plan031` 全部测试通过且 `auto-scape` 无新增编译警告。

## 3. 任务清单

- [x] T-01 创建 `plan-031` 工作树、PLAN-031 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/net_request.rs`、`src/web_engine.rs` 并扩展 `src/site_permissions.rs`
- [x] T-03 在 `src/lib.rs`、`src/ape_host.rs`、`src/browser_shell.rs` 完成接线
- [x] T-04 编写并运行 `tests/autoscape_plan031_net_request_profiles_backend.rs` 与跨计划回归
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-031 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-031`）。
- 2026-12-20 · stage: verification & review · 全部验收与跨计划回归一次通过（零新增外部 crate，`auto-scape` 仅保留预存 2 条警告：`browsing_data_platform.rs:149`、`downloads.rs:417`）：
  - `cargo test --offline --lib`: 41 passed; 0 failed (0.69s)
  - `cargo build --offline --bin auto-scape`: PASS
  - `cargo test --offline --test autoscape_plan031_net_request_profiles_backend -- --test-threads=1`: 4 passed; 0 failed (0.00s)
  - `cargo test --offline --test autoscape_plan030_app_sandbox_and_services -- --test-threads=1`: 6 passed; 0 failed (0.06s)
  - `cargo test --offline --test autoscape_plan029_guardrails_hitl_copilot -- --test-threads=1`: 2 passed; 0 failed (0.38s)
  - `cargo test --offline --test autoscape_plan028_mcp_semantic_som_trace -- --test-threads=1`: 3 passed; 0 failed (4.81s)
  - `cargo test --offline --test autoscape_plan027_adp_v2_cdp_headless -- --test-threads=1`: 3 passed; 0 failed (24.93s)
