# PLAN-064: 修复 WebView2 HTTP 4xx/5xx 页面渲染（Reddit 403）、PAC SOCKS5 QUIC 与 WSS 路由

> 状态：done · 工作树：`D:\autostack\.worktree-plan-064` (`plan-064`)

## 根因

1. `src/webview_probe.rs` 的 `add_NavigationCompleted` 仅判断 `is_success.as_bool()`，导致收到真实 HTTP 响应（如 Reddit 的 `HTTP 403` 网络安全/登录提示页）但 `IsSuccess=false, WebErrorStatus=UNKNOWN(0)` 时误判为导航失败，隐藏已渲染的网页并退回 `about:start`。
2. `build_webview2_browser_args` 仅在 `--proxy-server=` 包含 `socks5://` 时追加 `--disable-quic`，未覆盖 `--proxy-pac-url=` 场景，导致 PAC 走 SOCKS5 时可能触发 QUIC/HTTP3 UDP `CONNECTION_ABORTED`。
3. `src/zero_omega.rs` 中 `FixedProfile` 的 `proxy_for_https` / `proxy_for_http` 未匹配 `wss://` / `ws://`。

## 验收清单

- [x] 新增 `should_commit_navigation(is_success, http_status_code)` 并在 `add_NavigationCompleted` 中通过 `ICoreWebView2NavigationCompletedEventArgs2::HttpStatusCode` 放行所有 HTTP `>= 100` 响应（仅 `http_status_code == 0` 的传输层错误报失败）。
- [x] `build_webview2_browser_args` 对 `--proxy-pac-url=` 追加 `--disable-quic`（且不注入 `MAP * ~NOTFOUND`）。
- [x] `FixedProfile` 在 `fixed_pac_directive` 与 `profile_pac_return_js` 中同时匹配 `https:/wss:` 和 `http:/ws:`。
- [x] 新增 `tests/autoscape_plan064_webview2_http_error_and_pac_quic.rs` 并通过 `lib`、`plan064`、`plan052`、`plan063`、`plan051`、`autoscape_ape_proxy_phase2` 与 `cargo build --bin auto-scape`。
- [x] 隔离目录真实 WebView2 取证确认 `https://reddit.com/` 重定向至 `https://www.reddit.com/` 后提交页面、`failure == null`、`http_status_code == 403`。

## 验证结果

- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **78 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan064_webview2_http_error_and_pac_quic`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan052_proxy_hot_switch_and_socks5_args`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan063_zero_omega_ui_and_rules`: **5 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_ape_proxy_phase2`: **4 passed, 0 failed**
- 真实 WebView2 导航取证（临时 `--config-home` 拷贝 `proxy.json` + `zero-omega.json`）：
  - `GET https://reddit.com/` -> `301` -> `GET https://www.reddit.com/` -> `403 text/html`
  - `NavigationCompleted`: `is_success: true, http_status_code: 403, url: "https://www.reddit.com/", title: "reddit.com"`
  - `tabs[0].committed_address`: `"https://www.reddit.com/"`, `tabs[0].failure`: `null`, `webview_probe.failures`: 空
- 已更新 `docs/plans/.next-id` 至 `065` 并归档至 `docs/plans/archive/064-fix-webview2-http-error-commit-and-pac-quic.md`。
