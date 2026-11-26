# AutoScape `.at` 七区浏览器外壳（`auto-shell`）

> 2026-11-26 · [PLAN-001](../plans/archived/001-autoscape-auto-shell.md) 交付 Auto 外壳。[PLAN-002](../plans/archived/002-browser-toolbar-layout.md) 更新顶部布局。

## 1. 权责与所有权边界

| 层 | 权威来源 | 所有权 |
|---|---|---|
| `.at` 浏览器外壳 | [src/front/app.at](../../src/front/app.at)、[src/front/types.at](../../src/front/types.at) | 七区视图树、地址输入草稿（`address_text` / `address_dirty`）、菜单展开态、目录筛选输入、悬停提示展示、快捷键声明（`bind`）、聚焦意图（`ui.focus`）与类型化动作发射（`cmd_seq` / `cmd_kind` / `cmd_arg` / `cmd_index`）。 |
| 运行时桥接 | [src/auto_shell.rs](../../src/auto_shell.rs)（`AutoShellRuntime`、`AutoscapeAutoWindow`、`project_auto_view`） | 编译与挂载 `.at` 包、指纹门控投影同步（`sync_from_host`）、帧代次校核与 ACE/AV 事件派发（`dispatch_ui_event`）、将 `PackageFrame::view()` 投影为 `View<ShellAutoMsg>` 并把真实内容视口接入 `<outlet>`。 |
| ASE 浏览器宿主 | [src/browser_shell.rs](../../src/browser_shell.rs)（`AutoscapeHost`） | 地址归一化与 `ase-m0` 严格解析、每页签 `nav_generation` 与提交状态机、每页历史游标、收藏 JSON 原子持久化、guest `AseSessionHost` 会话上限（2 活）与释放、AutoWeb HTTPS 只读 worker。 |
| 原生窗口与桌面宿主 | [src/main.rs](../../src/main.rs)、`auto_ui_runtime` | Windows 独立窗口（`run_app_with_title`）与 AutoOS 桌面协议（`run_native_client` / `ClientTarget::Desktop`）、`FocusRequest` 一次性聚焦（`address_input_id()` = `auto_input_地址_0_false`）。 |

## 2. 七区与交互合同

`.at` 外壳在同一原生窗口内定义全部七区：
1. **标题和主菜单**：常规宽度在页签行左侧显示 AutoScape。第二行右端 `⋮` 打开右对齐的纵向主菜单，覆盖内容区上方。菜单提供页签、导航与收藏动作，选择动作后收起。
2. **地址栏**：第二行左侧为 `←`（`Back`）、`→`（`Forward`）、`↻`/`✕`（`RefreshOrStop`），中间为可伸缩地址输入。编辑草稿留在 `.at`，回车提交进入 `AutoscapeHost`。未登记或失败请求保留已提交地址与历史，内容区显示失败与重试。
3. **右侧工具栏**：地址框右侧为 `☆`、收藏面板和 `⋮`。窄窗可从主菜单打开收藏面板。
4. **页签行**：位于窗口内容的第一行。动态渲染 `List<TabItem>`，支持 `＋` 新建、切换、单独 `×` 关闭与 `…` 待提交提示。当前页使用主题主色和对应前景，未选中页使用中性主题色。窗口宽度 `< 720px` 时标题截断为 6 字符 + `…`。
5. **收藏栏**：位于导航工具栏下方，`if .show_favorites_bar && !.narrow` 时显示收藏项与删除按钮。窄窗收起收藏栏，收藏相关动作仍可从 `⋮` 访问。
6. **主内容区与 `<outlet>`**：
   - 未打开外部内容时直接在 `.at` 渲染 Gallery 目录、筛选输入、`mouse-area` 悬停提示（`onmouseenter: .HoverIn` / `onmouseleave: .HoverOut`）以及教程/源码预览触发按钮。
   - 打开本地应用（`Counter` / `Clock` / `Todo`）、教程/源码预览或 AutoWeb HTTPS 只读文档时，`.at` 激活 `<outlet>` 槽位，由 `render_outlet_content` 填入真实内容视口；guest 内容区事件（`ShellAutoMsg::FrameClick` / `ShellAutoMsg::Package`）直接进入对应应用会话，不与 `.at` 外壳状态混淆。
7. **底部状态栏**：按 `悬停目标 > 错误 > 加载中 > 已提交来源` 优先级显示状态，并附带 `就绪` 标记。

窗口启动时，`AUTO_UI_THEME=light` 或 `dark` 选定主题模式。缺省与 `system` 在 Windows 读取系统应用主题。浏览器外壳的背景和前景使用同一主题模式的颜色。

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
