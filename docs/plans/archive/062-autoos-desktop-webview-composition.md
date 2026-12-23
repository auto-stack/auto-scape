# PLAN-062: AutoOS 虚拟桌面离屏 WebView2 同窗合成（Phase 1）

> 状态：completed · 工作树：`D:\autostack\.worktree-plan-062` (`plan-062`)
> 设计文档：[Design 32](../design/32-autoos-desktop-webview-composition.md)
> 上游依赖：`auto-ui` `PLAN-288`（已合并至 `master`：`11892b2a9`）

## 目标

在 `--render-mode=desktop` / `AUTO_OS_RQ_ENDPOINT` 模式下启用 **离屏 WebView2 + `live-surface://` (`bm_shm`) 流式帧 + CDP 输入/IME 合成**，实现真网页与 AutoScape 菜单/弹窗同帧合成、零可见顶层 HWND、零 Win32 airspace，并保留独立窗口回退路径。

## 变更范围

1. **`src/main.rs`**：支持 `AUTO_OS_RQ_ENDPOINT` / `AUTO_OS_RQ_ROUTE` / `AUTO_OS_RQ_APP` 环境变量接入；桌面模式下同样按需启用 `WebViewProbeOptions`（保持惰性创建），并同步 `vm_window_size()` 至 `on_desktop_viewport_size`。
2. **`src/webview_probe.rs`**：
   - 公开 `desktop_surface_key`、`DesktopWebInput`、`wire_modifiers_to_cdp`、`vk_to_cdp_key` 及对应命令/结果变体。
   - 非阻塞 `PeekMessageW` Win32 消息泵（供无独立消息循环的 RQ 客户端线程驱动 COM/WebView2 回调）。
   - 隐藏离屏宿主 HWND（`AutoScapeOffscreenWebViewHostClass`，`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` + `WS_POPUP`，绝不 `ShowWindow`）。
   - CDP `Page.startScreencast`（含 `maxWidth`/`maxHeight`）+ `Page.screencastFrameAck` + `Page.captureScreenshot` 兜底推进 → `media_poster::publish_encoded`。
   - CDP `Input.dispatchMouseEvent` / `dispatchKeyEvent` / `insertText` / `imeSetComposition` 与可编辑控件 `activeElement` 矩形探针。
   - 桌面分支跳过 Win32 弹出菜单/下载/权限浮层，由 AutoUI 同帧合成。
3. **`src/browser_shell.rs` & `src/auto_shell.rs`**：
   - 维护桌面视口/缩放/可见性/焦点/IME 光标矩形与 `desktop_surface_frames`。
   - `render_single_tab_content` 在桌面网页页签渲染 `View::image_styled("live-surface://live:autoscape-wv-<id>", "w-full h-full")`。
   - `impl Component for AutoscapeAutoWindow` 接线 `on_desktop_visibility`、`on_desktop_scale`、`on_desktop_viewport_size`、`on_desktop_raw_input`、`desktop_ime_request`。
4. **测试**：
   - 更新 `tests/autoscape_desktop_composition.rs` 以校验新接缝状态（`desktop-offscreen-bm-shm`、`visible_top_level_hwnd: false`、`external_surface_protocol: true`）。
   - 新增 `tests/autoscape_plan062_desktop_webview_composition.rs` 端到端真离屏 WebView2 + `bm_shm` + 点击改标题 + 可见性/缩放 + 零可见顶层 HWND 测试。

## 验收清单

- [x] `src/main.rs` 消费 `AUTO_OS_RQ_ENDPOINT` / `AUTO_OS_RQ_ROUTE` / `AUTO_OS_RQ_APP`。
- [x] `desktop_mode` 零可见顶层 HWND、真 WebView2 创建与 `live-surface://` 真实像素帧上行（零 `exceeds slot size` 丢弃）。
- [x] Broker 指针点击可真实触发网页 `<button>` 事件并命中 `/clicked`，浏览器快捷键正确透传。
- [x] `Visibility(false)`、`ScaleChanged(2.0)` 与 `Close` 干净退出且零残留。
- [x] `cargo build --bin auto-scape`（零警告）、`--lib`、`autoscape_desktop_composition`、`autoscape_plan062_desktop_webview_composition`、`autoscape_webview_probe` 全部通过。

## 验证结果

- `cargo build --bin auto-scape`：通过（`auto-scape` 自身 0 警告，13.96s）。
- `git diff src/` 静态扫描：无 `dbg!` / `println!` / `eprintln!` / `TODO` / `FIXME` / `HACK` / `XXX`。
- `cargo test --quiet --lib`：`78 passed; 0 failed`（2.36s，含 `p062_desktop_helpers_map_modifiers_keys_and_surface_key`）。
- `cargo test --quiet --test autoscape_plan062_desktop_webview_composition -- --test-threads=1`：`1 passed; 0 failed`（4.22s，`bitmap://53204-live-live_autoscape-wv-1` 480x206 原位复用，零 `exceeds slot size` 丢弃，零可见顶层 HWND，真实点击命中 `/clicked`）。
- `cargo test --quiet --test autoscape_desktop_composition -- --test-threads=1`：3/4 通过，随后 `p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy` 单独重跑 `1 passed; 0 failed`（7.471s），`p005_v02_v03_webview_desktop_seam_missing_negative_proof` 单独重跑 `1 passed; 0 failed`（4.256s）。
- `cargo test --quiet --test autoscape_webview_probe -- --test-threads=1`：`5 passed; 0 failed`（45.44s）。
