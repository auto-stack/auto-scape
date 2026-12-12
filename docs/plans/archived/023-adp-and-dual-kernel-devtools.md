---
plan_id: PLAN-023
status: archived
feature_name: ADP 调试协议与双内核 ASE DevTools 插件（APE Phase 3）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 4
total_steps: 4
---

# PLAN-023: ADP 调试协议与双内核 ASE DevTools 插件（APE Phase 3）

## 1. 目标

按 [AutoScape 扩展体系（APE 宿主）与双内核 DevTools 设计](../design/autoscape/extensions-and-devtools.md) §5 与 [ASE 实施路线](../design/strategy/ase-m0-delivery-roadmap.md) §4.7，完成 Phase 3（ADP + 双内核 ASE DevTools）：

1. 实现受控 **ADP（Auto DevTools Protocol `adp/v1`）** 模块 `src/adp.rs`，暴露全部六大 Auto 原生诊断维度：
   - **Elements（VTree & AutoDown）**：`adp.elements.snapshot`（区分 `native_app` / `autodown` / `webview2` / `ape_tool` / `native_shell`）
   - **Console（Auto Console）**：`adp.console.snapshot` 与 `adp.console.dispatch`（受控 `app://` `click_index` 派发，非 `app://` 拒绝）
   - **Sources（AV Debugger & Elm State）**：`adp.state.snapshot`
   - **Network（Network & Services）**：`adp.network.snapshot`（桥接 `ProxyManager`、下载队列与导航记录）
   - **Performance & Memory（AV & Frame Profiler）**：`adp.profiler.snapshot`（帧计数 + `AseMetrics` + APE 插件指标）
   - **Application（AppRealm & Sandbox）**：`adp.application.snapshot`（配置根、收藏/历史/站点权限摘要与插件清单）
2. 实现**双内核 DevTools 路由**与 `"browser.devtools"` 权限门控：
   - `http(s)://`（WebView2）页签一键呼出系统 WebView2 原生 Chromium DevTools（`ICoreWebView2::OpenDevToolsWindow()`），并携带跨引擎 Proxy/下载上下文；
   - `app://` / `add://` 等原生页签呼出官方 APE **ASE DevTools** 原生工具页签并消费 ADP 六大观测口；
   - 未授权 `"browser.devtools"` 的插件发出 `adp.request` 时拒绝并写入审计日志。

## 2. 验收标准（V-01..V-05）

- **V-01（`browser.devtools` 权限门控）**：未声明 `"browser.devtools"` 的插件发出 `adp.request` 被拒绝并记录 `adp_audit()`。
- **V-02（原生 `app://` 六大 ADP 维度与受控派发）**：挂载 `app://auto.demo.counter/` 后，`autoscape.ase-devtools`（`.at`→`.abc` `.apepkg`）与 `adp_execute_builtin` 均能查询六大维度真值，且 `adp.console.dispatch` 真实推进 `AseMetrics::clicks_offered`。
- **V-03（AutoDown / 非 `Node` 边界与跨内核拒绝）**：`Gallery`/原生页签上执行 `adp.console.dispatch` 与 `adp.webview.open_devtools` 均明确拒绝，不污染状态。
- **V-04（双内核路由与 WebView2 DevTools 实证）**：`open_dual_kernel_devtools` 对 `app://` 路由 `NativeAdp`（打开原生工具页签），对 `WebView` 路由 `ChromiumDevTools`（携带 `proxy_status` 与 `downloads_count`），并在 Windows WebView2 实测 `ICoreWebView2::OpenDevToolsWindow()` 返回 `Ok(())`。
- **V-05（DevTools 故障隔离与撤权阻断）**：DevTools 插件超预算死循环仅使自身页签进入 `Faulted` 且保留 `last_good_view`，被调试的 `app://auto.demo.counter/` 保持响应；`revoke_ape_plugin` 后立即阻断后续 ADP 请求。

## 3. 任务清单

- [x] T-01 新增 `src/adp.rs` 与 `CAP_BROWSER_DEVTOOLS` 协议/数据结构
- [x] T-02 将 `adp.request`、`open_dual_kernel_devtools` 与 `WebViewCommand::OpenDevTools` 接入 `src/ape_host.rs`、`src/browser_shell.rs`、`src/webview_probe.rs`
- [x] T-03 编写并运行 `tests/autoscape_adp_devtools_phase3.rs`（V-01..V-05）及 Phase 1/2 + MVP/恢复/下载全套回归
- [x] T-04 独立复审、合并、归档 `docs/plans/archived/023-adp-and-dual-kernel-devtools.md`、更新路线文档并清理 `scape-023` worktree

## 4. 复审记录

- 2026-12-08 · stage: new · PLAN-023 r1 · 启动实施。
- 2026-12-08 · stage: review & merge · PLAN-023 r1 · outcome: pass：
  1. **实现交付**：新增 `src/adp.rs`（`AdpRequest`、`AdpResponse`、`AdpAuditEntry`、`DualKernelDevToolsOutcome` 与 `execute_adp_request`，完整覆盖 `adp.elements.snapshot`、`adp.console.snapshot`/`adp.console.dispatch`、`adp.state.snapshot`、`adp.network.snapshot`、`adp.profiler.snapshot`、`adp.application.snapshot` 与 `adp.webview.open_devtools`）；`src/ape_host.rs` 暴露 `CAP_BROWSER_DEVTOOLS`（`"browser.devtools"`）；`src/browser_shell.rs` 接入 `adp.request` 权限门控、审计、`adp_execute_builtin` 与双内核入口 `open_dual_kernel_devtools`；`src/webview_probe.rs` 新增 `WebViewCommand::OpenDevTools` 调用 `ICoreWebView2::OpenDevToolsWindow()`。
  2. **V-01..V-05 验证（`tests/autoscape_adp_devtools_phase3.rs`）**：5/5 PASS（`p023_v01_adp_permission_gate`、`p023_v02_six_adp_domains_and_console_dispatch_on_native_app`、`p023_v03_autodown_doc_inspection_and_non_node_dispatch_refusal`、`p023_v04_dual_kernel_routing_and_windows_webview2_devtools`、`p023_v05_devtools_fault_isolation_and_revoke_blocks_adp`）。Windows WebView2 Evergreen 实测 `ICoreWebView2::OpenDevToolsWindow()` 返回 `Ok(())`。
  3. **回归门禁**：`autoscape_ape_proxy_phase2`（4/4 PASS）；`autoscape_ape_host_phase1`（5/5 PASS）；`cargo build --offline -j 4 --bin auto-scape` 通过；串行回归 `autoscape_downloads_view`（8/8 PASS，`46.48s`）、`autoscape_session_recovery`（5/5 PASS，`26.63s`）、`autoscape_windows_browser_mvp`（7/7 PASS，`50.78s`）。
  4. **独立复审**：ADP 全走可序列化异步消息边界，无宿主裸指针共享；`adp.console.dispatch` 仅允许 `app://` `Node` 页签；DevTools 超预算死循环保留上一正常帧且不拖垮被调试页签。Phase 1–3 全部闭环。
