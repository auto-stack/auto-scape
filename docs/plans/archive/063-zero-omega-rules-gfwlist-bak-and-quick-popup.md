# PLAN-063: ZeroOmega 域名规则管理、GFWList 规则集、.bak 导入导出与当前页快捷分流

> 状态：done · 工作树：`D:\autostack\.worktree-plan-063` (`plan-063`)

## 目标

1. 优化 ZeroOmega `RuleListProfile` PAC 编译器，使用紧凑域名哈希表 (`_hd`) 消除重复内联，支持数千条规模的 GFWList 规则集（含 Base64 与 `@@` 白名单），并将 `MAX_PAC_SCRIPT_BYTES` 提升至 `2 MiB`。
2. 在 `src/zero_omega.rs` 补全域名归一化 (`suggest_domain_pattern`)、`build_condition` 与 `AutoSwitch` 规则 CRUD（增、删、切换目标情景、修改默认回退）及规则集管理接口。
3. 在 `src/browser_shell.rs` 修复 `zero_omega_quick_add_active_host` 在设置页失效的问题：追踪最近浏览网页 (`last_web_url`)、在导航失败横幅提供「`<host>` 加入代理并重试」按钮、并在底部状态栏代理徽章新增不离开当前页的 ZeroOmega 快捷浮层（含 WebView2 防遮挡与 `Esc` 关闭）。
4. 在 `src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs` 补全 ZeroOmega 管理 UI：情景模式切换、AutoSwitch 域名规则增删改、URL 路由测试器、GFWList/AutoProxy 规则集导入（URL 拉取 / 本地文件 / 粘贴文本）与清空、标准 ZeroOmega `.bak` 导入导出。
5. 新增集成测试 `tests/autoscape_plan063_zero_omega_ui_and_rules.rs` 并确保既有 `lib`、`plan025`、`plan051`、`plan053`、`plan054` 及 `cargo build --bin auto-scape` 全部通过且无新增警告。

## 涉及文件

- `src/proxy_manager.rs`
- `src/zero_omega.rs`
- `src/browser_shell.rs`
- `src/mcp_server.rs`（仅在现有 `zero_omega_manage` 中补充 `remove_switch_rule` / `set_switch_default`，保持 MCP 工具总数 53）
- `src/front/types.at`
- `src/front/app.at`
- `src/auto_shell.rs`
- `tests/autoscape_plan063_zero_omega_ui_and_rules.rs`

## 验收清单

- [x] `MAX_PAC_SCRIPT_BYTES` 提升至 `2 * 1024 * 1024`。
- [x] `suggest_domain_pattern`、`build_condition`、`OmegaCondition` 标签辅助与 `OmegaStore` CRUD 完整且单测通过。
- [x] 6,000 域名规模 GFWList（含 Base64 与 `@@` 白名单）编译出的 PAC 脚本远小于 512 KB，路由结果准确，清空规则集后正确回退 `direct`。
- [x] 导航失败横幅显示 `*.reddit.com 加入代理并重试`，点击后不切到设置页即可加入规则、更新 PAC 并重新发起导航。
- [x] 状态栏代理徽章点击切换 ZeroOmega 快捷浮层，`desktop_webview_content_rect` 右侧避让 `368.0` DIP，`Esc` 可关闭浮层。
- [x] 设置 → 网络与代理页完整渲染规则列表、增删改、URL 路由测试器、规则集/GFWList 导入清空、`.bak` 导入导出。
- [x] 标准 ZeroOmega `.bak`（默认路径、自定义路径、原始 JSON）导入导出往返并立即生效。
- [x] `lib`、`plan063`、`plan051`（53 MCP tools）、`plan053`、`plan054`、`plan025` 与 `cargo build --bin auto-scape` 全绿（`auto-scape` 0 warnings）。

## 验证结果

- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **78 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan063_zero_omega_ui_and_rules`: **5 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan053_status_bar_and_proxy_autodetect`: **4 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan054_unified_settings_tab_and_default_proxy`: **4 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan025_daily_browsing`: **5 passed, 0 failed**
- 已更新 `docs/plans/.next-id` 至 `064` 并归档至 `docs/plans/archive/063-zero-omega-rules-gfwlist-bak-and-quick-popup.md`。
