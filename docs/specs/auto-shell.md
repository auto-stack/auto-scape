# AutoScape `.at` 七区浏览器外壳（`auto-shell`）

> 2026-11-27 · [PLAN-001](../plans/archived/001-autoscape-auto-shell.md) 交付 Auto 外壳。[PLAN-002](../plans/archived/002-browser-toolbar-layout.md) 更新顶部布局。[PLAN-003](../plans/archived/003-native-shell-visual-design.md) 完成原生视觉适配。[PLAN-008](../plans/archived/008-windows-standalone-browser-mvp.md) 交付 Windows 独立窗口浏览 MVP（默认惰性 WebView2、标准 URL、宿主弹出菜单与统一混合历史）。[PLAN-009](../plans/archived/009-webview-new-tab-and-context-menu.md) 交付 WebView2 新窗口请求转新页签与链接右键菜单“在新标签页中打开链接”。[PLAN-010](../plans/archived/010-blank-new-tab-tab-height-and-omnibox.md) 交付首签 Gallery + 新建页签 `about:blank`、等高页签修复与 Chrome 风格地址栏协议图标/裸域名 HTTPS-First 补全。[PLAN-011](../plans/archived/011-frameless-titlebar-and-window-controls.md) 交付 Windows 一体化无系统标题栏（`WM_NCCALCSIZE` + `WM_NCHITTEST`）与标签栏右侧最小化/最大化/关闭三键。[PLAN-012](../plans/archived/012-omnibox-focus-select-all-and-auto-input-shift.md) 交付地址栏外框整框聚焦高亮、`Ctrl+L` 自动全选与 `auto-input` CUAS Shift 切换修复。[PLAN-013](../plans/archived/013-browser-session-recovery.md) 交付 Windows 独立窗口浏览器会话持久化/按需恢复与 WebView2 进程故障隔离。[PLAN-014](../plans/archived/014-browsing-history.md) 交付 Windows 浏览历史（全局访问记录、原生历史页、搜索/重开/删除）。[PLAN-017](../plans/archived/017-download-product-integration.md) 交付统一下载前端（工具栏下载按钮、下拉快速面板、网页原生浮层与桌面总线打开 AutoGet）。[PLAN-019](../plans/archived/019-browsing-data-and-privacy-controls.md) 交付浏览数据与隐私清除面板。

## 1. 权责与所有权边界

| 层 | 权威来源 | 所有权 |
|---|---|---|
| `.at` 浏览器外壳 | [src/front/app.at](../../src/front/app.at)、[src/front/types.at](../../src/front/types.at) | 七区视图树、地址输入草稿（`address_text` / `address_dirty`）、菜单展开态、目录筛选输入、悬停提示展示、会话恢复提示态（`session_recovery_visible` / `session_recovery_crashed` / `session_recovery_summary`）、快捷键声明（`bind`）、聚焦意图（`ui.focus`）与类型化动作发射（`cmd_seq` / `cmd_kind` / `cmd_arg` / `cmd_index`）。 |
| 运行时桥接 | [src/auto_shell.rs](../../src/auto_shell.rs)（`AutoShellRuntime`、`AutoscapeAutoWindow`、`project_auto_view`） | 编译与挂载 `.at` 包、指纹门控投影同步（`sync_from_host`，含宿主历史游标派生的 `can_go_back` / `can_go_forward`、恢复提示 `SyncRecovery`、历史页 `SyncHistory` / `PushHistoryItem` 与下载面板 `SyncDownloads` / `ClearDownloadTasks` / `PushDownloadTask` 投影）、帧代次校核与 ACE/AV 事件派发（`dispatch_ui_event`）、将 `PackageFrame::view()` 投影为 `View<ShellAutoMsg>` 并把真实内容视口接入 `<outlet>`、经 `Component::drain_desktop_commands` 上行桌面总线记录（如 `activate\tauto-get`）。 |
| ASE 浏览器宿主 | [src/browser_shell.rs](../../src/browser_shell.rs)（`AutoscapeHost`）、[src/session_store.rs](../../src/session_store.rs)（`SessionStore`、`SessionLock`）、[src/history_store.rs](../../src/history_store.rs)（`HistoryStore`、`HistoryData`） | 地址归一化与 `ase-m0` / `reqwest::Url` 标准 HTTP(S) 解析、每页签 `nav_generation` 与提交状态机、统一跨内容类型历史游标（`HistoryRoute`：`App` / `AddDoc` / `WebView` / `AutowebLegacy`）、收藏路由与 JSON 原子持久化、版本化会话快照（`<config_root>/session.json`）与单写入者独占锁（`<config_root>/session.lock`，第二实例降级只读浏览；未消费恢复候选前不覆写旧快照，显式恢复后前台立即按原路由重开、后台惰性保留 `deferred_restore` 直至首次选中，正常收口置 `clean_shutdown: true`）、版本化全局浏览历史（`<config_root>/history.json`，稳定行 id + `(visited_ms, id)` 倒序游标分页；追加/删除先落内存置 dirty，`step()` 节流合并 flush、正常关停强制 flush，写失败保留盘上最后有效内容；单写入者复用 `SessionLock`，第二实例历史只读）、guest `AseSessionHost` 会话上限（2 活）与释放、AutoWeb HTTPS 只读 worker 与 `add://` 直读 worker。 |
| 原生窗口与桌面宿主 | [src/main.rs](../../src/main.rs)、[src/webview_probe.rs](../../src/webview_probe.rs)、`auto_ui_runtime` | Windows 独立窗口（`run_app_with_title`）默认且惰性启用系统 WebView2（仅首次 `http://`/`https://` 导航创建环境与控制器，默认禁用探针求值与 SPKI 绕过；拦截 `NewWindowRequested` 与链接 `ContextMenuRequested` 并转为宿主新页签；订阅 `ICoreWebView2::add_ProcessFailed` 与 `ICoreWebView2Environment5::add_BrowserProcessExited` 并按 `env_generation`/`controller_generation`/`closing_all` 过滤去重，GPU/工具/PPAPI 等非内容进程退出只记入 `fault_events`、不隔离页签；渲染进程故障仅隔离受影响页签，且当同环境已无存活控制器时退役该环境，其浏览器进程随后的退出按预期拆除丢弃，重试以新环境重建；共享浏览器进程退出标记同环境 WebView 页签并隐藏宿主弹窗以供外壳重试且不增历史）、宿主拥有的 Win32 弹出三点菜单（`AutoScapePopupMenuClass`，含「浏览历史」项）与容器弹窗（`AutoScapeWebViewHostClass`）、WebView 聚焦时 `AcceleratorKeyPressed` 转发 `Ctrl+L`/`Ctrl+H`、按 `ICoreWebView2NavigationStartingEventArgs3::NavigationKind` 正向区分新文档导航与段内遍历/刷新（供历史入库门控）、AutoOS 桌面协议（`run_native_client` / `ClientTarget::Desktop`）与 `FocusRequest` 一次性聚焦（`address_input_id()` = `auto_input_地址_0_false`）。 |

## 2. 七区与交互合同

`.at` 外壳在同一原生窗口内定义全部七区：
1. **标题和页签行**：Windows 独立窗口模式下通过窗口子类（`WM_NCCALCSIZE` + `WM_NCHITTEST`）隐藏系统原生标题栏并保留 Win11 圆角、阴影与 8 向边缘缩放；内容第一行为连续冷蓝灰页签带（`bg-muted`，底部细线），`+` 按钮右侧留出弹性拖拽区（`HTCAPTION` 支持拖拽与双击最大化），最右侧集成最小化（`minus`）、最大化/还原（`square`/`copy`）与关闭窗口（`x`）三键（桌面模式自动隐藏）。活动页签与未选中页签保持完全一致的 `h-8 rounded-md` 高度与圆角，活动态带主题色边框与浅靛蓝底色，关闭 `×` 按钮嵌于页签胶囊内部。启动首签默认打开 `app://auto.gallery/`（`Gallery`），后续新建页签（`+` / `Ctrl+T` / 菜单 / 关末页签兜底）默认打开 `about:blank`（零 guest、零 WebView2、自动聚焦地址栏）。窗口宽度 `< 720px` 时标题截断为 6 字符 + `…`。
2. **导航工具栏**：第二行使用页面底色。左侧依次为后退、前进和刷新/停止，同一视觉重量的 Lucide 线性图标（`arrow-left` / `arrow-right` / `rotate-cw` / `x`）。历史边界按钮带 `disabled` 并以减弱前景显示，点击不改变已提交地址。中间为 Chrome 风格 Omnibox 容器：左侧按当前已提交页面的协议/路由显示 Lucide 徽章（`https` → `lock`、`http` → `alert-triangle`、`add`/AutoDown → `file-text`、`app` → `box`、`about:blank` → `globe`，附悬停提示并支持点击聚焦），右侧为可伸缩地址输入；启用 WebView2 时裸域名/主机（如 `bilibili.com`、`localhost:8080`）按 HTTPS-First 自动补全 `https://`（本地已登记应用名与身份优先走 `app://`）。编辑草稿留在 `.at`，回车提交进入 `AutoscapeHost`，失败保留已提交地址与历史。右侧依次为收藏当前页（`star`）、收藏面板（`bookmark`，非窄窗）、下载按钮（`download`，位于三点菜单左侧，无任务且未报错时隐藏；有未结束任务或面板展开时以 `bg-accent text-primary` 着色，无动画；仅剩已结束任务且本会话存在未读完成项时显示普通前景加未读点 `•`，打开面板即清除）与三点菜单（`more-vertical`）。
3. **图标与提示协议**：图标按钮的标签内嵌 U+EE01 `<lucide-name>` U+EE02 `<visible-text>` U+EE03 `<tooltip>`，由原生渲染器解析为线性图标与悬停提示，操作名称可辨认。
4. **三点菜单与下载快速面板**：三点菜单右边缘与 ⋮ 对齐，锚在导航行下沿（`top-[89px]`），绝对定位覆盖在内容之上，打开时内容区位置不变。菜单使用独立 `bg-popover` 表面、细描边与轻阴影，展开时 ⋮ 显示选中底色。项目统一左对齐，按页签（新建/关闭）、导航（后退/前进/刷新/停止）、历史（浏览历史/站点权限/浏览数据与隐私）与收藏（收藏栏/添加收藏/收藏面板）四组排列，组间以细线分隔；执行动作后收起。在 Windows 独立窗口显示真实 WebView2 网页时，由宿主拥有的 Win32 弹出窗口（`WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`）在同一几何位置与项目顺序呈现在子 HWND 之上并处理点击，保留 WebView2 尺寸与页面状态，收起后网页恢复焦点与交互。下载快速面板与三点菜单互斥：非网页页签由 `.at` 在导航行下沿内联呈现（宽窗 `right-[52px] w-80`，窄窗 `left-0 w-full`），列出最新最多 5 条 `DownloadTask`（文件名、状态与进度、按状态提供的暂停/继续/取消按钮）及底部「在 AutoGet 中查看」；对应壳消息为 `ToggleDownloadsPanel`、`DownloadControl(int, str)`、`OpenDownloadCenter`、`SyncDownloads(bool, bool, bool, bool, bool, str)`、`ClearDownloadTasks`、`PushDownloadTask(int, str, str, str, str, bool, bool, bool)`。网页页签上由宿主 Win32 弹出窗口（`AutoScapeDownloadsPopupClass`）在同一区域呈现并回传相同动作，详见 [`browser-downloads.md`](./browser-downloads.md)。
5. **收藏栏**：导航工具栏下方以细线分隔的窄条，`if .show_favorites_bar && !.narrow` 时显示真实收藏标题与删除图标。窄窗收起收藏栏，收藏相关动作仍可从菜单访问。
6. **主内容区与 `<outlet>`**：未打开外部内容时，`.at` 在冷调内容底上渲染 Gallery：若存在可恢复会话候选，顶部显示恢复提示条（区分正常关闭与异常退出）及「恢复上次会话」与「放弃」按钮；下方保留标题、筛选输入与 `border` / `bg-card` / `shadow-sm` 轻轮廓卡片，保留目录筛选、打开、教程与源码预览入口，`mouse-area` 悬停驱动 `HoverIn` / `HoverOut`。源码预览入口列在所属卡片内；窄窗使用紧凑卡片并省略摘要，打开、教程与源码入口仍保留。打开本地应用（`Counter` / `Clock` / `Todo`）、教程/源码预览或 AutoWeb HTTPS 只读文档时，`.at` 激活 `<outlet>`，由 `render_outlet_content` 填入真实内容视口；guest 内容区事件（`ShellAutoMsg::FrameClick` / `ShellAutoMsg::Package`）直接进入对应应用会话。WebView2 页签发生进程故障时，隐藏网页弹窗并以 Auto 外壳显示「重试」操作，保证原生应用与非故障网页继续可用。
7. **底部状态栏**：主内容行以 `flex-1` 占满剩余高度，状态栏随后贴住内容窗口底边，顶部细线分隔。按 `悬停目标 > 错误 > 加载中 > 已提交来源` 的宿主优先级显示 `status_line`，非悬停时右侧显示 `就绪`。

浅色主题使用冷蓝灰中性面与靛蓝提示；深色主题通过 `dark:` 变体维持同一语义层级，保证前景与选中态可读。两种模式沿用 `< 720px` 窄窗断点。

快捷键由 `.at` `bind` 块声明，运行时通过 `compile_age_package_widget_runtime` 抽取并映射到 `Component::key_bindings` / `Component::key_message`：
- `Ctrl+T` → `NewTab`
- `Ctrl+W` → `CloseActiveTab`
- `Ctrl+D` → `FavoriteAdd`
- `Ctrl+L` → `FocusAddress`（经 `ui.focus("#address-input")` 触发 `address_input_id()` 一次性聚焦）
- `Ctrl+H` → `OpenHistory`（地址栏/原生内容聚焦经 `.at` bind；WebView 聚焦经 `AcceleratorKeyPressed` 转发为同一 `open_history` 宿主动作）

**浏览历史（PLAN-014）**：三点菜单「浏览历史」或 `Ctrl+H` 打开原生历史页（`app://auto.history/`，`ShellAppKind::History`，零 guest / 零 WebView2）；重复打开聚焦已有历史页签。全局访问记录由宿主在成功提交的顶层导航生成：地址栏、网页链接（含 WebView2 页内新文档导航）、新页签、Gallery 本地应用入口、收藏与历史重开均入库；网站重定向只记最终地址一次，HTTPS 交 AutoDown 渲染的同次导航只记一条；刷新、后退/前进（含 WebView2 段内遍历，按 `NavigationKind` 正向区分）、会话与故障恢复、启动首签、`about:blank`、历史页本身、页面内 iframe/资源、失败或停止的导航、迟到提交与标题变化（`StateUpdated`）不生成记录。历史页按 `(visited_ms, id)` 倒序分页（页大小 100，可加载更早），支持标题/地址小写包含搜索（空结果具名）；记录含稳定行 id、访问时间（本地时区显示）、提交标题、地址、导航路由与展示类型（`app`/`gallery`/`webview`/`webdoc`/`adddoc`）。打开记录在新页签按原路由重开（计为新访问），历史页保持可继续查询；删除单条作用于稳定行 id；清空全部须二次确认，作用域为当前配置的全局访问记录，页签导航栈、会话快照、收藏与站点数据不受影响。历史存于 `<config_root>/history.json`（版本化、原子写），与 `bookmarks.json`、`session.json` 及 WebView2 profile 分离；第二实例（未持有 `session.lock`）历史只读。

**网页站点权限（PLAN-016）**：Windows 独立窗口的默认 Auto 外壳用宿主提示处理顶层 HTTPS 页面同源发起的摄像头、麦克风与定位请求。来源由 WebView2 事件和对应的当前顶层文档共同核验，按 scheme、主机及有效端口识别。子框架由独立的 WebView2 frame 回调拒绝，HTTP、来源不明或不匹配、未支持类型及非活动页签也拒绝。系统隐私设置与实际设备状态继续决定设备是否可用。

提示显示网站来源和权限类型，在网页 HWND 上方使用宿主持有的弹窗。允许本次只回答当前请求。允许该站点和拒绝按 WebView2 profile、规范来源及权限类型原子保存。三点菜单的「站点权限」面板显示已保存的决定，撤销后下一次受支持的请求会再次询问。宿主保存文件位于 profile 下的 `autoscape-site-permissions.json`。WebView2 加载网页前核查并重置旧的引擎权限设置，每次事件明确禁用引擎持久化。

待决请求绑定活动页签、控制器和顶层文档。同页签的并发提示有界串行。地址变化、切换/关闭页签、关闭窗口、超时或控制器失效会拒绝相关待决请求，并至多完成一次 deferral。迟到或身份不匹配的按钮事件不改变权限。网页站点权限与 ASE 应用授权使用各自的入口。

**浏览数据与隐私（PLAN-019）**：三点菜单「浏览数据与隐私」打开原生面板，作用对象是活动页签已提交的普通网页站点（`scheme`、主机与有效端口）。本地应用页、`about:blank` 与其他非网页页签没有站点数据，面板具名说明而不是猜测。面板按类别分别显示作用范围并提供清除：

- **Cookies**：按主机与路径删除，不按端口隔离。只删除属于该主机的 Cookie；设在父域、与其他主机共享的 Cookie 保留，并在结果里说明可能未彻底退出该站点。清除前提示可能因此退出登录。
- **站点存储**：以规范来源（含端口）为边界，清除 Local Storage 与 IndexedDB。同一主机的其他端口是另一个来源，不受影响。
- **网页缓存**：以当前 WebView2 用户配置为整体范围，仅清除磁盘缓存。它独立于站点 Cookies、站点存储、浏览历史（PLAN-014 入口）、已保存权限（PLAN-016 入口）、收藏与用户配置，不提供按站点清除。

清除前显示站点或配置范围、类别与登录影响，确认后才执行；一次确认只提交一次操作。待确认操作绑定活动页签、站点、类别与操作编号：切页、导航、关闭页签或关闭面板使未确认的操作失效，迟到的回答不落到新页面，未确认的请求从不进入引擎。每类结果分别报告已清除、部分清除、不可用或失败，并带计数与原因，界面不输出 Cookie 值或存储内容。

## 3. 启动入口与观察口

- **CLI 入口**：`auto-scape [--shell auto|rust] [--render-mode independent|desktop] [--desktop-endpoint <pipe>] [--config-home <dir>] [--todo-data <dir>]`
  - 默认 `--shell auto` 启动 `AutoscapeAutoWindow`（`.at` 外壳）。
  - `--shell rust` 保留 `AutoscapeWindow` 作为行为对照基线。
- **独立窗口与 AutoOS 原生启动链**：Windows 独立窗口（默认及 `--render-mode independent`）惰性启用系统 WebView2 处理普通 HTTP/HTTPS（HTTP 在状态栏标注不安全），`app://` 与 `add://` 沿 AGE 原生视口运行；同一页签内跨应用、文档与网页共享单一可观察历史与游标。`--webview-probe` 仅用于显式测试探针与受控测试证书选项。AutoOS 桌面模式（`--render-mode desktop`）保持现有外部表面范围。两种模式共用同一 `AutoscapeAutoWindow` 与 `AutoscapeHost`，经 `run_app_with_title` 或 `run_native_client`（DisplayList v2）渲染；宿主关闭或 `--exit-on-script` 收口时执行 `close_all()` 释放全部会话与 WebView 控制器。
- **证据字段**：证据 JSON 记录 `shell_kind`（`"auto"` / `"rust"`）、`auto_shell`（`shell_source`、`source_path`、`types_path`、`source_sha256`、`types_sha256`、`mount_mode: "ace-package-outlet"`、`ace_dispatches`、`host_commands`、`frame_revision`、`shortcuts`）、`session_recovery`（`is_writer`、`load_state`、`has_candidate`、`crashed`、`writes_count`、`restored_count`、`dismissed`、`last_save_error`）、`history`（`load_state`、`is_writer`、`writes_count`、`last_save_error`、`dirty`、`records`（`id` / `visited_ms` / `title` / `address` / `route` / `display`））与 `webview_probe`（含 `env_generation`、`fault_events`、`dropped_late_callbacks`）。
- `webview_probe.site_permissions` 记录权限请求入队、拒绝原因、已保存规则应用、旧引擎规则计数以及 deferral 完成结果。

## 4. 固定依赖版本（`upstreams.json`）

| 依赖仓 | 固定提交 |
|---|---|
| `auto-lang` | `6fafd595aba7758e97fe0d5bc1e99728dc8bcb94` |
| `auto-ui` | `8f3bf058a53239c99fe181936d27585efe77e96b` |
| `auto-web` | `5d974063ba0d44c6052de0432c211595867f9d45` |
| `auto-down` | `ab065c6aa3870c1450cc35fb21b945567784d81d` |
