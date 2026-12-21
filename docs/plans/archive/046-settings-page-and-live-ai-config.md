# PLAN-046: 统一设置页（`app://auto.settings/`）、日用配置持久化与真实 OpenAI 兼容 AI/翻译接线

> 状态：done · 工作树：`D:\autostack\.worktree-plan-046` (`plan-046`)

## 目标

1. **`src/settings_store.rs`**（零新 crate，复用既有 `reqwest::blocking` 与 `atomic_write`）：
   - `ThemeMode`、`StartupBehavior`、`AiProviderSettings`、`BrowserSettings` 与严格脱敏的 `RedactedBrowserSettings`（永不暴露完整 `api_key`）；
   - `SettingsStore`（原子写 `<config_root>/settings.json`）；
   - `ask_openai_compatible_copilot`（防提示词注入系统提示词 + Bearer 鉴权 + 超时控制）。
2. **`src/browser_shell.rs` + `src/workspace_ux.rs` + `src/adp.rs` + `src/ai_snapshot.rs`**：
   - 新增 `SHELL_ADDRESS_SETTINGS = "app://auto.settings/"` 与 `ShellAppKind::Settings`（纳入所有穷举匹配与 `Ctrl+,` 快捷键/命令面板）；
   - 启动加载并实时应用至 `privacy_shield`、`vault`、`bilingual_target`、`notes_fp_url`、`search_engine`；
   - `submit_copilot_prompt` 与双语翻译优先调用已配置的 OpenAI 兼容模型，未配置或不可达时无缝回退离线逻辑。
3. **`src/front/app.at` + `src/auto_shell.rs`**：
   - 保持既有 `Sync*`/`Push*` 参数个数不变，新增 `show_settings` 视图（外观主题、搜索引擎与隐私安全、AI 模型与双语翻译、AutoNotes 地址与下载目录）、状态栏 `⚙` 按钮与 `Ctrl+,`；提交/重置后立即清空 `.at` 侧 API Key 输入缓冲。
4. **`src/main.rs` + `src/mcp_server.rs`**：
   - `main.rs` 支持 `--startup-url <url>` 与位置参数 URL 启动，未设 `AUTO_UI_THEME` 时应用 `settings.theme`；
   - 新增 `settings_manage` MCP 工具（总计 **49** 个工具，仅返回脱敏设置），将 `plan045` 断言更新为 `>= 48`。

## 验收清单

- [x] `settings_store.rs` 单元测试覆盖原子读写、脱敏零泄漏与本地 mock HTTP `/v1/chat/completions`。
- [x] `app://auto.settings/` 导航、应用及跨重启持久化生效。
- [x] 本地 mock OpenAI 兼容端点同时驱动 Copilot 与双语翻译；不可达时平滑离线回退且不泄漏 API Key。
- [x] `.at` 运行时可派发 `OpenSettings` / `SetSettingTheme` / `EditSettingAi*` / `SaveSettings` / `ResetSettings`。
- [x] MCP `tools/list` 返回 49 个工具且 `settings_manage` 可执行；`lib`、`plan046`、`plan045`、`plan038`、`plan036`、`plan010` 与 `bin` 全绿（0 warnings in `auto-scape`）。

## 验证结果

- `cargo test --quiet --lib`: **63 passed, 0 failed** (0.42s, 0 warnings in `auto-scape`)
- `cargo test --quiet --test autoscape_plan046_settings_page_and_live_ai_config`: **2 passed, 0 failed** (24.16s)
- `cargo test --quiet --test autoscape_plan045_top_sites_and_history_enhancements`: **2 passed, 0 failed** (23.31s)
- `cargo test --quiet --test autoscape_plan038_bilingual_translation`: **2 passed, 0 failed** (18.44s)
- `cargo test --quiet --test autoscape_plan036_agent_workflow_and_e2e`: **2 passed, 0 failed** (18.24s)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: **3 passed, 0 failed** (23.72s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- 已更新 `docs/design/strategy/ase-m0-delivery-roadmap.md` 至 `r30` 及 `docs/plans/.next-id` 至 `047`。
