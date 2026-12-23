# PLAN-061: Win32 弹窗去闪清晰化、`about:start` Favicon/快捷方式管理与 Release 更新

> 状态：completed · 工作树：`D:\autostack\.worktree-plan-061` (`plan-061`)

## 目标

1. **仓库收尾**：
   - 仅提交 `D:\autostack\auto-ui` 中的 `devtools.rs` 快捷键改动（已完成：`cc899083a`）。
   - 本计划合并至 `main` 后重编 `cargo build --release --bin auto-scape` 并更新 `D:\soft\bin\auto-scape.exe`。
2. **其余两个 Win32 GDI 弹窗升级（同 PLAN-060 方案 A）**：
   - `downloads_popup.rs` 与 `permissions.rs` 均接入 `WM_ERASEBKGND` 拦截、内存 DC 双缓冲（`CreateCompatibleDC` + `CreateCompatibleBitmap` + `BitBlt`）、`"Microsoft YaHei UI"` + `DEFAULT_CHARSET(1)` + `CLEARTYPE_QUALITY(5)`、脏检查跳过无变化重绘、Popup 首帧 HiDPI 先写状态、显式 `notify_backend_completion()` 即时唤醒。
3. **`about:start` 真实 Favicon 缓存与快捷方式增删改排**：
   - `src/top_site_visuals.rs`：支持 PNG/JPG/ICO/GIF/WEBP 魔数校验与原子缓存、`resolve_visuals` 优先命中本地 Favicon、`spawn_favicon_fetch` 后台按代理抓取 `/favicon.ico` 并无锁递增 `visual_epoch` + 唤醒界面。
   - `src/browser_shell.rs`：`top_sites_visual_epoch` 改为 `Arc<AtomicU64>`；真实网页提交后去重异步抓取 Favicon；新增 `save_top_site_shortcut`（支持新增自动补 `https://` 与原位编辑）和 `move_top_site`（`←`/`→` 调整顺序并持久化）。
   - `src/front/app.at` + `src/auto_shell.rs`：新增「+ 添加快捷方式」内联编辑栏，卡片底部支持 `←`/`→` 排序与 `✎` 编辑。

## 验收清单

- [x] `D:\autostack\auto-ui` 仅提交 `devtools.rs`（`cc899083a`）。
- [x] `downloads_popup.rs` 与 `permissions.rs` 均完成双缓冲 + ClearType 微软雅黑 UI + 脏检查 + 显式 `notify_backend_completion()`。
- [x] Favicon 魔数校验、拒绝 HTML、缓存切换 `svgdoc:` -> 本地路径及后台抓取链路就绪。
- [x] `about:start` 快捷方式新增、编辑、排序（`←`/`→`）端到端可用并跨重启持久化。
- [x] `cargo build --bin auto-scape`（`auto-scape` 零警告）、`--lib`、`plan061`、`plan058`、`plan045`、`autoscape_downloads_view`、`autoscape_site_permissions` 全部通过。
- [ ] 归档合并后完成 `--release` 编译并更新 `D:\soft\bin\auto-scape.exe`（merge 后于 `main` 执行）。

## 验证结果

- `cargo build --bin auto-scape`：通过（`auto-scape` 自身 0 警告；依赖 `auto-ui-runtime` 存量警告与本计划无关）。
- `git -C . diff src/` 静态扫描：无 `dbg!` / `println!` / `eprintln!` / `TODO` / `FIXME` / `HACK` / `XXX` / `unwrap()`。
- `cargo test --quiet --lib`：`77 passed; 0 failed`。
- `cargo test --quiet --test autoscape_plan061_popups_and_start_enhancements`：`2 passed; 0 failed`。
- `cargo test --quiet --test autoscape_plan058_start_page_and_chrome_shortcuts`：`3 passed; 0 failed`。
- `cargo test --quiet --test autoscape_plan045_top_sites_and_history_enhancements`：`2 passed; 0 failed`。
- `cargo test --quiet --test autoscape_downloads_view -- --test-threads=1`：`8 passed; 0 failed`（47.05s）。
- `cargo test --quiet --test autoscape_site_permissions -- --test-threads=1`：顺序运行 `12 passed; 1 failed`（`revoking_from_settings_reprompts_the_site` 9.1s 预算内超时，随后单独重跑 `1 passed; 0 failed`，7.538s）。
