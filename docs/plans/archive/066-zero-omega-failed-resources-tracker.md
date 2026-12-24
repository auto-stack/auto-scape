# PLAN-066: ZeroOmega 失败资源域名自动统计与一键加入 AutoSwitch

> 状态：done · 工作树：`D:\autostack\.worktree-plan-066` (`plan-066`)

## 目标

对标 Chrome ZeroOmega 的失败资源统计与批量分流工作流：

1. 在 `src/webview_probe.rs` 通过轻量 CDP `Network` 事件（`maxTotalBufferSize: 0`，零响应体缓存）监控网页页签与 OAuth 弹窗的失败子资源，过滤取消/广告拦截/CSP/缓存噪声，仅上报真实网络/代理/DNS/TLS 失败。
2. 在 `src/zero_omega.rs` 新增 `suggest_registrable_pattern`，将失败资源子域名自动归并至可注册根域名（如 `i.redd.it` → `*.redd.it`、`a.redditspace.com` → `*.redditspace.com`、`styles.redditmedia.com` → `*.redditmedia.com`，兼容 `.co.uk`/`.com.cn` 等二级公共后缀）。
3. 在 `src/browser_shell.rs` 按页签聚合失败域名（最多 64 域名、按失败次数降序、新导航清空）、按当前路由自动勾选直连域名，支持勾选切换、清空以及一键批量加入 `AutoSwitch` 并单次重编译 PAC 刷新当前页。
4. 在 `src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs` 补全状态栏 `⚠ N` 告警角标、快捷浮层失败资源摘要条以及勾选批量加代理视图。
5. 新增 `tests/autoscape_plan066_zero_omega_failed_resources.rs`（含单测、UI/宿主批量加规则测试与真实 WebView2 CDP `Network.loadingFailed` E2E 测试）。

## 验收清单

- [x] `should_track_failed_network_error` 准确过滤取消、客户端拦截、CSP、缓存噪声并保留真实网络/代理/DNS/TLS 错误。
- [x] 主页签与 OAuth 弹窗挂载 `NetworkFailureReceivers` 并在关闭/代理热切换/退出时正确 `detach`。
- [x] `AutoscapeHost` 按页签聚合去重（最多 64 域名、按失败次数降序、新导航清空）、默认仅勾选当前未走代理域名、支持批量加入 `auto_switch` 并单次重编译 PAC 刷新页面。
- [x] 状态栏显示 `⚠ N` 角标，快捷浮层显示摘要入口与失败域名勾选视图。
- [x] `lib`、`plan066`、`plan063`、`plan065`、`autoscape_webview_new_tab` 及 `cargo build --bin auto-scape` 全绿（`auto-scape` 0 warnings）。

## 验证结果

- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **78 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan066_zero_omega_failed_resources`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan063_zero_omega_ui_and_rules`: **5 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan065_oauth_popup_window_opener`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_webview_new_tab`: **2 passed, 0 failed**
- 已更新 `docs/plans/.next-id` 至 `067` 并归档至 `docs/plans/archive/066-zero-omega-failed-resources-tracker.md`。
