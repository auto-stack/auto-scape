---
plan_id: PLAN-022
status: archived
feature_name: browser.proxy 宿主原语、本地 PAC 托管与 APE Proxy 插件（APE Phase 2）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 4
total_steps: 4
---

# PLAN-022: `browser.proxy` 宿主原语、本地 PAC 托管与 APE Proxy 插件（APE Phase 2）

## 1. 目标

基于 [PLAN-020](archived/020-browser-proxy-feasibility.md) 实证结论与 [PLAN-021](archived/021-autoscape-ape-host-phase1.md) 已落地的 APE Phase 1 宿主，在 `auto-scape` 完成 Phase 2：

1. 新增受控代理策略管理模块 `src/proxy_manager.rs`：
   - 内建支持 `Direct` / `System` / `Fixed(Http|Socks5 + bypass_list)` / `AutoSwitch(rules + fallback)`；
   - 宿主本地 `LocalPacServer`（`127.0.0.1:0` `/proxy.pac`）规避 PLAN-020 实测的“不可达外部 PAC 静默回退 `DIRECT`”风险；
   - 严格校验主机名、端口、旁路与域名通配符，杜绝 CLI 参数或 PAC JS 注入；
   - 生成互斥 WebView2 启动参数（绝不同时传 `--proxy-server` 与 `--proxy-pac-url`）。
2. 将 `browser.proxy` 原语接入 `AutoscapeApeHost` 与 `AutoscapeHost`：
   - 仅持有 `"browser.proxy"` 权限的 APE 插件可通过 `host_action: { type: "browser.proxy.apply", config }` 切换网络策略；
   - 插件超预算/坏配置/异常时保留上一有效策略（last-known-good）；插件撤权或卸载时自动回退内建策略。
3. 在 `src/webview_probe.rs` 支持 `WebViewProbeOptions::proxy_args` 与 `WebViewCommand::ApplyProxyArgs`（同 UDF 关闭并等待 `BrowserProcessExited` 后干净重建）。

## 2. 验收标准（V-01..V-04）

- **V-01（内建代理、PAC 编译校验与持久化）**：`Direct`/`System`/`Fixed`/`AutoSwitch`（精确域名 + `*.suffix` 通配）编译安全 PAC 并经 `LocalPacServer` 实时服务，非法主机/端口/规则被拒绝，配置持久化至 `proxy.json` 并跨重建保留。
- **V-02（`browser.proxy` 权限门控）**：未声明 `"browser.proxy"` 的 APE 插件发出 `browser.proxy.apply` 时被宿主拒绝并记录审计日志，当前生效策略不变。
- **V-03（APE Proxy 插件驱动、故障保底与撤权回退）**：`autoscape.proxy-switcher`（`.at`→`.abc` `.apepkg`）在原生工具页签驱动 `Fixed(Socks5)` 与 `AutoSwitch` 切换；非法配置或死循环超预算仅隔离工具页签并保留上一有效代理策略；`revoke` 后自动回退内建策略。
- **V-04（Windows WebView2 实机代理切换与同 UDF 重建）**：APE Proxy 插件生成 `AutoSwitch` 策略驱动真实 WebView2 Evergreen 通过本地 SOCKS5 / HTTP `CONNECT` / DIRECT 分流并设置持久 Cookie；切换为 `Direct` 后同 UDF 重建保留 Cookie 且流量切回直连。

## 3. 任务清单

- [x] T-01 实现 `src/proxy_manager.rs`（策略模型、严格校验、PAC 编译器、`LocalPacServer`、持久化与审计）
- [x] T-02 将 `browser.proxy` 原语与 `ApplyProxyArgs` 接入 `src/ape_host.rs`、`src/browser_shell.rs`、`src/webview_probe.rs`
- [x] T-03 编写并运行 `tests/autoscape_ape_proxy_phase2.rs`（V-01..V-04）及 Phase 1 / MVP / 恢复 / 下载回归
- [x] T-04 独立复审、合并、归档 `docs/plans/archived/022-browser-proxy-primitive-and-ape-plugin.md`、更新路线文档并清理 `scape-022` worktree

## 4. 复审记录

- 2026-12-08 · stage: new · PLAN-022 r1 · 启动实施。
- 2026-12-08 · stage: review & merge · PLAN-022 r1 · outcome: pass：
  1. **实现交付**：新增 `src/proxy_manager.rs`（`ProxyConfig`/`validate_proxy_config`/`compile_pac_script`/`LocalPacServer`/`ProxyManager`），`src/ape_host.rs` 暴露 `CAP_BROWSER_PROXY`、`has_capability`、`set_host_context` 与 `poll_completed_updates`，`src/browser_shell.rs` 接入 `set_builtin_proxy`、`revoke_ape_plugin`、`uninstall_ape_plugin` 与 `process_ape_host_action`，`src/webview_probe.rs` 与 `src/main.rs` 接入 `proxy_args` 与 `WebViewCommand::ApplyProxyArgs`。
  2. **V-01..V-04 验证（`tests/autoscape_ape_proxy_phase2.rs`）**：4/4 PASS（`p022_v01_builtin_proxy_pac_validation_and_persistence`、`p022_v02_browser_proxy_permission_gate`、`p022_v03_ape_proxy_plugin_policy_fault_retention_and_revoke_revert`、`p022_v04_windows_webview2_e2e_driven_by_ape_proxy_plugin`）。实测 APE `.at`→`.abc` 插件在真实 Windows WebView2 Evergreen 上驱动 `AutoSwitch`（SOCKS5/HTTP/DIRECT 分流 + 持久 Cookie）并切换 `Direct` 同 UDF 重建（Cookie 保留、零直连泄漏）。
  3. **回归门禁**：`autoscape_ape_host_phase1`（5/5 PASS）；`cargo build --offline -j 4 --bin auto-scape` 通过；`autoscape_downloads_view`（8/8 PASS）、`autoscape_session_recovery`（5/5 PASS，`25.38s`）、`autoscape_windows_browser_mvp`（7/7 PASS，`49.83s`）。
  4. **独立复审**：互斥参数规避 `--proxy-pac-url`/`--proxy-server` 冲突；`LocalPacServer` 规避外部不可达 PAC 静默回退 `DIRECT`；严格校验杜绝 PAC JS 注入；权限门控/坏配置/AV 超预算均保底上一有效策略且撤权自动回退。Phase 3（ADP + 双内核 DevTools）可立即衔接。
