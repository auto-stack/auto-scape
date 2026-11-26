# AutoScape `.at` 七区浏览器外壳（`auto-shell`）

> Status: 已交付（AutoScape [PLAN-001](../plans/archived/001-autoscape-auto-shell.md)，2026-11-26）

## 1. 权责与所有权边界

| 层 | 权威来源 | 所有权 |
|---|---|---|
| `.at` 浏览器外壳 | [src/front/app.at](../../src/front/app.at)、[src/front/types.at](../../src/front/types.at) | 七区视图树、地址输入草稿（`address_text` / `address_dirty`）、菜单展开态、目录筛选输入、悬停提示展示、快捷键声明（`bind`）、聚焦意图（`ui.focus`）与类型化动作发射（`cmd_seq` / `cmd_kind` / `cmd_arg` / `cmd_index`）。 |
| 运行时桥接 | [src/auto_shell.rs](../../src/auto_shell.rs)（`AutoShellRuntime`、`AutoscapeAutoWindow`、`project_auto_view`） | 编译与挂载 `.at` 包、指纹门控投影同步（`sync_from_host`）、帧代次校核与 ACE/AV 事件派发（`dispatch_ui_event`）、将 `PackageFrame::view()` 投影为 `View<ShellAutoMsg>` 并把真实内容视口接入 `<outlet>`。 |
| ASE 浏览器宿主 | [src/browser_shell.rs](../../src/browser_shell.rs)（`AutoscapeHost`） | 地址归一化与 `ase-m0` 严格解析、每页签 `nav_generation` 与提交状态机、每页历史游标、收藏 JSON 原子持久化、guest `AseSessionHost` 会话上限（2 活）与释放、AutoWeb HTTPS 只读 worker。 |
| 原生窗口与桌面宿主 | [src/main.rs](../../src/main.rs)、`auto_ui_runtime` | Windows 独立窗口（`run_app_with_title`）与 AutoOS 桌面协议（`run_native_client` / `ClientTarget::Desktop`）、`FocusRequest` 一次性聚焦（`address_input_id()` = `auto_input_地址_0_false`）。 |

## 2. 七区与交互合同

`.at` 外壳在同一原生窗口内定义全部七区：
1. **标题与菜单栏**：`AutoScape`、`文件`（新建页签/关闭页签）、`查看`（收藏栏）、`导航`（后退/前进/刷新/停止）、`收藏`（添加收藏/收藏面板）。
2. **地址栏**：`‹`（`Back`）、`›`（`Forward`）、`↻`/`✕`（`RefreshOrStop`）、地址 `input`（`placeholder: "地址"`，`oninput: .EditAddress`，`onenter: .SubmitAddress`）。编辑草稿留在 `.at`，回车提交才进入 `AutoscapeHost`；未登记或失败请求保留已提交地址与历史，并在主内容区展示 `导航失败` 与 `重试`。
3. **右侧工具栏**：`☆`（`FavoriteAdd`）、`收藏`（`ToggleFavoritesPanel`）、`⋯`（`MenuToggle("window")`）。
4. **页签行**：动态渲染 `List<TabItem>`，支持新建（`＋`）、切换（`SelectTab(index)`）、关闭（`CloseTab(index)`）与待提交指示（`…`）；窗口宽度 `< 720px` 时标题截断为 6 字符 + `…`。
5. **收藏栏**：`if .show_favorites_bar && !.narrow` 时显示收藏项与删除按钮；窄窗自动收纳，次要工具经 `⋯` 菜单保持可达。
6. **主内容区与 `<outlet>`**：
   - 未打开外部内容时直接在 `.at` 渲染 Gallery 目录、筛选输入、`mouse-area` 悬停提示（`onmouseenter: .HoverIn` / `onmouseleave: .HoverOut`）以及教程/源码预览触发按钮。
   - 打开本地应用（`Counter` / `Clock` / `Todo`）、教程/源码预览或 AutoWeb HTTPS 只读文档时，`.at` 激活 `<outlet>` 槽位，由 `render_outlet_content` 填入真实内容视口；guest 内容区事件（`ShellAutoMsg::FrameClick` / `ShellAutoMsg::Package`）直接进入对应应用会话，不与 `.at` 外壳状态混淆。
7. **底部状态栏**：按 `悬停目标 > 错误 > 加载中 > 已提交来源` 优先级显示状态，并附带 `就绪` 标记。

快捷键由 `.at` `bind` 块声明，运行时通过 `compile_age_package_widget_runtime` 抽取并映射到 `Component::key_bindings` / `Component::key_message`：
- `Ctrl+T` → `NewTab`
- `Ctrl+W` → `CloseActiveTab`
- `Ctrl+D` → `FavoriteAdd`
- `Ctrl+L` → `FocusAddress`（经 `ui.focus("#address-input")` 触发 `address_input_id()` 一次性聚焦）

## 3. 启动入口与观察口

- **CLI 入口**：`auto-scape [--shell auto|rust] [--render-mode independent|desktop] [--desktop-endpoint <pipe>] [--config-home <dir>] [--todo-data <dir>]`
  - 默认 `--shell auto` 启动 `AutoscapeAutoWindow`（`.at` 外壳）。
  - `--shell rust` 保留 `AutoscapeWindow` 作为行为对照基线。
- **独立窗口与 AutoOS 原生启动链**：两种模式共用同一 `AutoscapeAutoWindow` 与 `AutoscapeHost`，经 `run_app_with_title` 或 `run_native_client`（DisplayList v2）渲染；宿主关闭或 `--exit-on-script` 收口时执行 `close_all()` 释放全部会话。
- **证据字段**：证据 JSON 记录 `shell_kind`（`"auto"` / `"rust"`）与 `auto_shell`（`shell_source`、`source_path`、`types_path`、`source_sha256`、`types_sha256`、`mount_mode: "ace-package-outlet"`、`ace_dispatches`、`host_commands`、`frame_revision`、`shortcuts`）。

## 4. 固定依赖版本（`upstreams.json`）

| 依赖仓 | 固定提交 |
|---|---|
| `auto-lang` | `c2dc31a5ee831be6b1793a9d2178849ee559a479` |
| `auto-ui` | `050d70bdf55f7da8f3620b769949f586ff9f3866` |
| `auto-web` | `0cfc7c78446650631d244a9ea442d28635072958` |
| `auto-down` | `456c86ac886f9781e56f6153ce9aa41cd59e5c8e` |
