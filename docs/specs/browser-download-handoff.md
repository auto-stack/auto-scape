# AutoScape 网页下载交接规范（`browser-download-handoff`）

Status: **retired**（2026-12-03，由 [PLAN-017 r2](../plans/archived/017-download-product-integration.md) 取代）。AutoScape 不再使用交接提示窗或 `prepare`/`confirm` 路径；AutoScape 与 AutoGet 改为同一 AutoOS 下载体系的两个视图。继续有效的服务身份核验、凭据边界、文件名净化与失败回退已迁入 [`browser-downloads.md`](./browser-downloads.md)。以下保留为历史记录。

> 历史状态（r1）：v0.2 active; delivered by [PLAN-015](../plans/archived/015-browser-download-handoff.md) as the AutoScape half of [AutoGet PLAN-007](../../../auto-get/docs/plans/archived/007-browser-download-handoff.md), and extended with the native prompt and the service identity gate by PLAN-017 r1. The service contract (protocol `autoscape.handoff/1`) is the AutoGet [downloads-service 规范](../../../auto-get/docs/specs/downloads-service.md) §4.

## 1. 生效条件

- 进程环境同时含 `AUTO_GET_DAEMON`（`http://127.0.0.1:<端口>`）与 `AUTOGET_HANDOFF_CRED` 时启用；两者由桌面宿主投递：本应用 `pac.at` 的 `daemon: "auto-get"` 声明对共享下载服务的启动依赖，`apps.manifest` 中该服务的 `host.consumer_credentials["auto-scape"]` 给出本应用的凭据。应用条目在 `apps.manifest` 里不声明 `daemon`——该字段在那里必须是对象，写成字符串会让整份清单解析失败。地址必须恰为 `http://127.0.0.1:<端口>`（不含用户信息、路径或其他主机，否则 URL 解析器可能把凭据发往别处）。进程环境还须含 `AUTO_GET_DAEMON_PID`：桌面宿主担保为该服务的进程号。客户端每次发送带凭据的请求前，按系统 TCP 表核对 `127.0.0.1:<端口>` 的监听进程就是它；不相符时请求不发出，按具名拒绝 `service_identity_mismatch` 处理。地址和接口版本不能代表服务身份：同一接口版本的其他监听者不因版本相符而得到凭据。缺少任一、地址不合格、凭据为空或进程号为 0 时，AutoScape 不挂接任何下载事件，网页下载由 WebView2 默认流程处理。
- 保存目录取 `AUTOSCAPE_HANDOFF_DIR`，缺省 `%USERPROFILE%\Downloads\AutoScape`。该目录必须落在 AutoGet 策略为 `auto-scape` 主体签发的 `dir_scopes` 内。
- 网页与渲染进程拿不到上述配置。

## 2. 候选

- 每个原生下载事件是一个候选，宿主用操作系统随机数生成器为其生成 128 位随机 `handoff_id`。同一次浏览器下载只有一个候选；用户分别发起的同 URL 下载是不同候选，不按 URL 合并。
- 资格：事件 URI 为 `http` 或 `https`，且此前 5 秒内有一条同 URI、方法为 `GET` 的文档请求（`WebResourceRequested` 的资源上下文为 `DOCUMENT`；图片或脚本对同一 URI 的 GET 不算）。表单 POST、`blob:`、`data:` 等不合格事件不交接，浏览器照常下载到保存目录，交接记录只写一行 `skipped`。
- 候选保留来源 URL、建议文件名与已知大小。文件名取 `Content-Disposition` 的 `filename`（含 RFC 5987 形式），否则取 URL 末段；路径分隔符、保留字符与控制字符被替换，去掉首尾点与空格，最长 120 字符；`CON`、`NUL`、`COM1` 等 Windows 设备名加下划线前缀。
- 下载事件一经到达，宿主就接管并把结果路径改到保存目录：不合格的事件立即完成延迟，由浏览器继续下载；其余事件按 §3 决定。因此无论最终由谁下载，文件都不进入浏览器的默认下载目录，也不显示 WebView2 自带的下载界面。实测表明 `Handled=false` 时 WebView2 自己的流程不采用宿主设置的路径，所以宿主始终把事件保持为已处理。

## 3. 决定与交接顺序

用户决定前浏览器保持传输（WebView2 的延迟不暂停传输），AutoGet 不传输。提示的截止时间为 30 秒。

提示是宿主自有浮层（窗口类 `AutoScapeDownloadPromptClass`，所有者为浏览器主窗口，叠在网页 HWND 之上、页面区域底部居中），显示文件名、来源（`scheme://host[:port]`）与已知大小，两个操作：「交给 AutoGet 下载」与「继续浏览器下载」。宿主持有当前候选与最近一条结果；Auto 壳用相同样式定义同一提示，在没有网页 HWND 时呈现。浮层上的选择回到宿主，宿主只接受当前候选编号的回答，再进入下表同一状态机。提示只属于发起页签。决定后浮层改为显示结果提示：已交给 AutoGet 下载、由浏览器下载，或未能交给 AutoGet、下载已停止。

| 情形 | 宿主动作 | 交接记录 |
|---|---|---|
| 拒绝、超时、提示所在页签已不是活动页签 | 完成延迟，事件保持已处理，浏览器原下载继续写入保存目录 | `seen → released`（原因分别为 `declined`、`timeout`、`tab_inactive`） |
| 地址上的监听者不是担保的进程 | 不提问，直接完成延迟，浏览器原下载继续；服务零请求 | `seen → released`，原因 `service_identity_mismatch` |
| 提示待决时关闭页签 | 浏览器传输随 WebView 终止 | `seen → interrupted`，原因 `webview_closed` |
| 接受 | 先 `prepare`；成功后取消浏览器下载，等到 `Interrupted/USER_CANCELED`（至多 2 秒）才 `confirm` | `seen → accepting → prepared → browser_cancelled → confirmed` |
| 接受，但 `prepare` 被具名拒绝或服务不可达 | 释放浏览器下载 | `seen → accepting → released` |
| 接受，浏览器已先完成 | `abandon`，AutoGet 不建任务 | `… → browser_completed` |
| 接受，浏览器未在 2 秒内报告停止 | `abandon`，不 `confirm` | `… → cancel_unconfirmed` |
| `confirm` 无明确答复 | 改为 `get` 查询；服务仍为 `prepared` 则再发一次确认，其他状态则放弃；自首次丢失答复起至多 60 秒；期间不重启浏览器下载 | `confirmed`、`closed` 或 `confirm_unknown` |

延迟对象与事件参数一直存活到决定执行完毕；未调用 `Complete()` 就释放它们会取消下载。关闭 WebView 或退出进程时浏览器传输随之终止，未决候选记为 `interrupted`。

## 4. 交接记录与恢复

- 记录文件是配置根（`AUTOSCAPE_HOME` 或缺省配置根）下的 `download-handoff.jsonl`，逐行追加，每行含 `handoff_id`、`step`、`url`、`file_name`、可选 `task_id` 与 `reason`、`at_ms`。
- 启用时，进程在后台线程上对停在 `prepared`、`browser_cancelled`、`confirm_unknown` 的记录各向 AutoGet 查询一次，并写入结果。服务答复已确认为 `recovered_confirmed`（带任务 ID）；服务已关闭该意图为 `recovered_closed`（带原因）。服务仍停在 `prepared` 时：记录里有 `browser_cancelled`（浏览器传输已被观察到停止，只剩 AutoGet 能完成下载）则补发确认并记 `recovered_confirmed`；没有这条记录则放弃意图并记 `recovered_closed`，原因 `browser_transfer_unknown`。服务不可达的记录保持原状，等待下次启动。
- 恢复只读取服务答复或补发确认，不启动浏览器传输。

## 5. 观察口

`--webview-probe` 脚本动作：`wvclick:<选择器>`（真实鼠标点击）、`dlanswer:yes|no`（回答提示，提示尚未出现时记为待答；回答作为点击送到浮层自身的窗口过程）、`dlwait:<step>[:<字节数>]`（等待记录出现该步骤，可同时要求文件达到该长度）。

`AUTOSCAPE_HANDOFF_DEADLINE_MS`（500 至 29999）只为脚本运行缩短提示截止时间；未设置或不在此范围时为 30 秒。证据 JSON 的 `webview_probe.download_prompt` 是浮层当前内容（位置、文字、操作中心），`webview_probe.download_prompt_shown` 是最近一次提示出现时的样子。启动时若监听者不是担保的进程，交接记录写一行无 `handoff_id` 的 `service_identity_mismatch`，原因写明端口与担保的进程号。

## 6. 边界

- 桌面宿主目前只投递地址与凭据，不投递 `AUTO_GET_DAEMON_PID`，也不在投递前核对监听进程（AutoOS [OS082-DAEMON-IDENTITY](../../../auto-os/docs/plans/DEBTS.md)）。宿主补齐前，托管启动的进程因缺少担保进程而保持交接关闭，网页下载留在浏览器。正式桌面入口的服务身份联验待该上游交付。
- AutoGet 没有打开或定位下载中心的接口，结果提示不提供跳转；任务在下载中心按普通任务列出。
