# PLAN-065: 连通 OAuth / 脚本弹窗窗口（`SetNewWindow` + `GetDeferral` + `WindowCloseRequested`）

> 状态：done · 工作树：`D:\autostack\.worktree-plan-065` (`plan-065`)

## 根因

`src/webview_probe.rs` 的 `add_NewWindowRequested` 无条件调用 `args.SetHandled(true)` 并以 `WebViewOutcome::OpenNewTab` 打开断开连接的独立页签，从未调用 `args.SetNewWindow(...)`。这导致 Reddit 使用 Google 登录弹窗（`window.open("https://accounts.google.com/gsi/...", ..., "width=...,height=...")`）时 `window.opener` 为 `null`，登录完成后跳到 `https://accounts.google.com/gsi/transform` 无法通过 `window.opener.postMessage(...)` 回传凭证，也无法自动 `window.close()`。

## 验收清单

- [x] 新增 `NewWindowDisposition`、`classify_new_window_request(uri, has_size, has_position)`：带尺寸/位置、空白 `about:blank`、或已知 OAuth/GSI URL 返回 `PopupWindow`；普通 `target="_blank"` / 无尺寸 `window.open` 保持 `NewTab`；非 `http/https` scheme 保持 `BlockScheme`。
- [x] 新增 `PopupWindowHandle`、`ProbeState::popup_windows`、`popup_wnd_proc`（`WM_SIZE` / `WM_CLOSE` / `WM_DESTROY`）与 `create_webview_popup_hwnd`。
- [x] `add_NewWindowRequested` 在 `PopupWindow` 分支使用 `GetDeferral()` + `CreateCoreWebView2Controller(popup_hwnd)`，设置 `SetAreHostObjectsAllowed(false)` / `SetIsWebMessageEnabled(false)`，挂载 `WindowCloseRequested` / `DocumentTitleChanged` / `NavigationStarting` / `NewWindowRequested`，最后调用 `SetNewWindow(&webview)`、`SetHandled(true)`、`deferral.Complete()`。
- [x] `ApplyProxyArgs` 与 `close_all_on_ui_thread` 同步销毁所有 `popup_windows`。
- [x] 新增 `tests/autoscape_plan065_oauth_popup_window_opener.rs`（含单测与真实 WebView2 `window.opener.postMessage` + `window.close()` E2E 测试），确保 `lib`、`plan065`、`autoscape_webview_new_tab`、`plan064` 与 `cargo build --bin auto-scape` 全绿（`auto-scape` 0 warnings）。

## 验证结果

- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **78 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan065_oauth_popup_window_opener`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_webview_new_tab`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan064_webview2_http_error_and_pac_quic`: **3 passed, 0 failed**
- 已更新 `docs/plans/.next-id` 至 `066` 并归档至 `docs/plans/archive/065-oauth-connected-popup-window-opener.md`。
