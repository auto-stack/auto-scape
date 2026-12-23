# PLAN-060: 修复右侧 Win32 弹出菜单闪烁与字体发虚（方案 A）

> 状态：done · 工作树：`D:\autostack\.worktree-plan-060` (`plan-060`)

## 目标

1. 消除 `AutoScapeMenu` 在活 WebView2 网页上弹出时的闪烁：
   - `MenuPopupState` 缓存 `visible`、`last_screen_rect`、`last_dark`；`sync_menu_popup` 仅在显隐/位置尺寸/主题变化时调用 `SetWindowPos` / `InvalidateRect`。
   - 将 `MenuPopupState` 更新移到 `SetWindowPos` / `ShowWindow` 之前，修复 HiDPI 首帧同步 `WM_PAINT` 回退到 `scale = 1.0` 的问题。
   - `menu_popup_wnd_proc` 拦截 `WM_ERASEBKGND` 返回 `1`，并移除弹窗类的 `CS_HREDRAW | CS_VREDRAW`（改为 `WNDCLASS_STYLES(0)`）。
   - `WM_PAINT` 改用内存 DC 双缓冲（`CreateCompatibleDC` + `CreateCompatibleBitmap` + `BitBlt`）离屏合成后一次性贴图，完整释放所有 GDI 句柄。
2. 提升 GDI 菜单字体清晰度：
   - 字体改为 `"Microsoft YaHei UI"` + `DEFAULT_CHARSET (1)` + `CLEARTYPE_QUALITY (5)`（`13.0 * scale`）。
3. 同步 `MENU_ROWS` 与 `app.at` 右侧菜单项，并补齐即时唤醒：
   - 补充「启动页 (about:start)」「Gallery 本地应用」「快捷键速查」三项及分隔线，并在 `browser_shell.rs` 补齐 `open_gallery` / `open_settings_shortcuts` 分派。
   - 紧凑调整 `MENU_ITEM_H_DIP = 25.0`、`MENU_SEP_H_DIP = 7.0`（总高度 `743.0` DIP < `760.0`）。
   - 将 `WM_LBUTTONUP` 与 `emit_menu` 中的 `MenuCommand` 入队改为 `push_probe_outcome!`，点击或快捷键触发后立即唤醒 Iced 壳。

## 验收清单

- [x] `menu_popup_needs_update` 单元测试覆盖首次显示、无变化跳过重绘、位置变更、仅主题切换四类场景。
- [x] `MENU_ROWS` 包含新增三项且 `menu_total_height_dip() < 760.0`。
- [x] `cargo build --bin auto-scape` 编译通过（`auto-scape` 零警告）。
- [x] `--lib`、`autoscape_windows_browser_mvp -- p008_v03 --test-threads=1`、`autoscape_browsing_history -- p014_v04_real_menu_click_opens_history` 全部通过。

## 验证结果

- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`** (8.92s)
- `cargo test --quiet --lib`: **76 passed, 0 failed** (2.07s)
- `cargo test --quiet --test autoscape_browsing_history -- p014_v04_real_menu_click_opens_history`: **1 passed, 0 failed** (10.59s)
- `cargo test --quiet --test autoscape_windows_browser_mvp -- p008_v03 --test-threads=1`: **2 passed, 0 failed** (20.39s)
- 已更新 `docs/plans/.next-id` 至 `061`。
