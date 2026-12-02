# AutoScape 统一下载前端规范（`browser-downloads`）

Status: v1.0 active；由 [PLAN-017 r2](../plans/archived/017-download-product-integration.md) 交付，取代已退役的 [`browser-download-handoff.md`](./browser-download-handoff.md)。

AutoOS 只有一个下载体系，权威任务服务是 AutoGet 的 `downloads-service`（接口版本 `downloads.fpack/1`）。AutoScape 是该体系的一个前端：浏览器中发起的下载直接成为体系里的任务，AutoScape 快速面板与 AutoGet 下载中心展示并控制同一批任务，不存在「交给 AutoGet」确认交接或页面内下载浮层。

## 1. 生效条件与服务身份核验

- 进程环境必须同时提供三项由桌面宿主投递的受管参数：
  - `AUTO_GET_DAEMON`：必须恰为 `http://127.0.0.1:<端口>`（无用户信息、无路径、非回环地址或端口 0 一律拒绝），保证凭据不离开本机。
  - `AUTOGET_HANDOFF_CRED`：非空主体凭据（对应策略中的 `auto-scape` 主体，具备 `submit`、`get`、`list`、`pause`、`resume`、`cancel`、`retry`、`receipt` 权限）。
  - `AUTO_GET_DAEMON_PID`：非零进程号，表示桌面宿主核验并担保的 `downloads-service` 监听进程。
- 缺少任一项或格式不合法时，AutoScape 不挂接受管下载，网页下载保持 WebView2 默认流程。
- 每次向服务发送带凭据的 HTTP 请求前，客户端通过系统 TCP 表（`GetExtendedTcpTable`）核对 `127.0.0.1:<端口>` 的监听进程号是否等于 `AUTO_GET_DAEMON_PID`。不匹配时请求不发出、不建立连接，具名拒绝为 `service_identity_mismatch`。地址与接口版本相符的其他进程不会收到凭据。
- 保存目录取 `AUTOSCAPE_DOWNLOAD_DIR`，缺省为 `%USERPROFILE%\Downloads\AutoScape`，须落在策略为 `auto-scape` 主体签发的目录作用域内。
- 网页与渲染进程拿不到上述地址、凭据与进程号。

## 2. 点击即开始与请求上下文

- WebView2 触发 `DownloadStarting` 时，宿主为该次下载生成 128 位随机 `download_id`（兼作幂等 `request_id`），立即接管事件、将结果路径改写到保存目录并保持事件已处理（不弹出 WebView2 自带下载 UI，也不在页面上显示任何确认窗或下载浮层）。
- 资格判定：事件 URI 为 `http` 或 `https`，且此前 5 秒内存在一条同 URI、方法为 `GET` 的顶层文档请求（`WebResourceRequested` 资源上下文为 `DOCUMENT`）。表单 `POST`、`blob:`、`data:` 等不合格下载不向服务提交，完成延迟由浏览器照常落盘到保存目录，并在日志写 `skipped`。
- 文件名净化：优先取 `Content-Disposition` 的 `filename*`（RFC 5987）或 `filename`，否则取 URL 末段并百分号解码；路径分隔符、保留字符与控制字符替换为 `_`，去掉首尾点与空格，限长 120 字符；`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9` 等 Windows 保留设备名加 `_` 前缀；空结果回退为 `download`。
- 请求上下文随任务提交：宿主从匹配的文档请求提取 `Cookie` 与 `Referer`，从页面读取 `User-Agent`，作为白名单请求头字段 `headers` 随 `POST /api/submit` 提交。下载服务只接受白名单请求头（`cookie`、`referer`、`user-agent`、`accept`、`accept-language`），仅保存在内存中供该任务传输与续传使用，不落任务库，任务完成或取消后丢弃。
- 接管与回退顺序：

| 情形 | 宿主动作 | 日志（`downloads.jsonl`） |
|---|---|---|
| 监听进程身份不符 | 不发请求，完成延迟，由浏览器下载到保存目录 | `seen → released`（原因 `service_identity_mismatch`） |
| `submit` 成功 | 取消浏览器传输并等待 `Interrupted/USER_CANCELED`（至多 2 秒），随后完成延迟；任务进入面板列表 | `seen → submitted → browser_cancelled` |
| `submit` 被具名拒绝（4xx） | 完成延迟，由浏览器下载到保存目录 | `seen → released`（原因 `refused:<code>`） |
| `submit` 无明确答复（传输失败或 5xx） | 以同一 `request_id` 重试至多 60 秒；超时仍不可达则回退浏览器下载 | 超时时 `submit_unknown → released`（原因 `service_unavailable`） |
| `submit` 后浏览器已先完成 | 向服务发送 `cancel` 避免双份落盘，完成延迟 | `… → browser_completed` |
| 浏览器未在 2 秒内确认取消 | 完成延迟，服务侧任务继续 | `… → cancel_unconfirmed` |
| 决断前关闭页签或窗口 | 丢弃未完成的延迟对象（终止浏览器传输）；已提交给服务的任务在服务侧继续 | `seen → interrupted`（原因 `webview_closed`） |

## 3. 工具栏入口、快速面板与同步

- **工具栏按钮**：位于菜单按钮左侧，采用 AutoUI 图标协议 `U+EE01 download U+EE02 U+EE03 下载`（尺寸 `h-8 w-8`）：
  - 无任务、面板未打开且无服务错误时隐藏。
  - 有未结束任务（或面板已打开）时呈主题强调色（`bg-accent text-primary`），不用动画。
  - 仅剩已结束任务时恢复普通前景（`text-foreground`）；若本会话内有任务在面板关闭期间进入终态，角标显示未读点（`•`），打开面板即清除。启动首次读取已处于终态的历史任务不触发未读点。
- **快速面板**：点击工具栏按钮展开，再次点击、打开窗口菜单或执行其他壳动作时关闭；与窗口菜单互斥。
  - 按 `updated_at` 倒序最多显示 5 条任务；每行展示文件名、状态文字（`等待`/`解析`/`等待选择`/`下载中`/`已暂停`/`已完成`/`失败`/`已取消`）、百分比与已下载/总大小、进度条，以及对应操作：进行中显示「暂停」，已暂停显示「继续」，未终态显示「取消」。
  - 底部提供「在 AutoGet 中查看」。
  - 非网页页签由 `.at` 壳内联渲染（宽窗 `w-80` 锚于按钮下方，窄窗 `left-0 w-full` 占满宽度）。网页页签因 WebView2 子 HWND 空域会遮挡 `.at` 浮层，由宿主拥有的 Win32 弹出窗口（类 `AutoScapeDownloadsPopupClass`，`WS_POPUP | WS_BORDER`，`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`）在网页之上绘制同等内容与进度条并处理鼠标点击；窄窗下占满主窗口可用宽度且保持完整位于主窗口内。
- **与服务同步**：应用启动时即初始化下载前端（不依赖网页页签）。面板打开时每 1 秒调用 `POST /api/list`（单页 200 条并读完全部分页，最多 5 页），面板关闭但存在未结束任务时每 2 秒读取一次；无未结束任务且面板关闭时不轮询。执行控制操作或打开面板时立即触发一次刷新。当服务不可达或监听身份不再匹配时，面板显示「下载服务不可用」并停止轮询，直到重新打开面板、刷新或发起新下载。

## 4. 打开 AutoGet

- 点击「在 AutoGet 中查看」通过 `src/app_link.rs` 向桌面总线队列写入 `activate\tauto-get`（仅接受小写字母、数字与连字符，最长 64 字节）。
- 桌面模式（`--render-mode=desktop`）下，`AutoscapeAutoWindow` 实现 `Component::drain_desktop_commands`，经 `ControlMsg::DesktopBus` 上行到桌面宿主，由宿主解析为 `DesktopCommand::ActivateApp("auto-get")`（已运行则聚焦，未运行则启动）。
- 独立窗口模式下没有桌面宿主，调用具名返回「当前运行方式不支持打开其他应用」并记入导航日志，不假装成功。

## 5. 日志、观察口与当前边界

- 配置文件目录（`AUTOSCAPE_HOME` 或缺省配置根）下的 `downloads.jsonl` 逐行记录 `download_id`、`step`、`url`、`file_name`、`task_id`、`reason`、`at_ms`。
- `--webview-probe` 脚本动作：`dlpanel:open|close`、`dlctl:<行>|last:pause|resume|cancel`、`dlpopupwait:visible|center|pause|resume|cancel`、`dlpopup:center|pause|resume|cancel`、`dlstate:<状态>`、`dlcenter`、`dlwait:<step>[:<字节数>]`。证据 JSON 包含 `downloads`（与 `webview_probe.downloads`）以及网页页签上的 `webview_probe.downloads_overlay_observation`（`mechanism: "win32_owned_popup_hwnd"`、可见性、屏幕矩形、是否位于主窗口内与网页重叠、行及按钮矩形）。
- **已验证边界**：
  - 自动化套件（`autoscape_downloads_view` 与 `autoscape_auto_shell`）已对真实 `downloads-service.exe`、真实策略、Win32 原生浮层点击消息及真实桌面命名管道协议验证 V-01–V-07。
  - 真实桌面外壳进程（`ui-desktop.exe`）启动或拉起 AutoGet 窗口本身，以及真实物理鼠标 `SendInput` 点击，仍受非交互桌面会话限制，需在可交互桌面会话中人工复核。
  - 服务重启后继续的旧任务不再保留内存中的请求头（Cookie/Referer），需重新发起受 Cookie 保护的下载。
