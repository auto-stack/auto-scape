# AutoScape 网页下载交接规范（`browser-download-handoff`）

Status: v0.1 active; delivered by [PLAN-015](../plans/015-browser-download-handoff.md) as the AutoScape half of [AutoGet PLAN-007](../../../auto-get/docs/plans/007-browser-download-handoff.md). The service contract (protocol `autoscape.handoff/1`) is the AutoGet [downloads-service 规范](../../../auto-get/docs/specs/downloads-service.md) §4.

## 1. 生效条件

- 进程环境同时含 `AUTO_GET_DAEMON`（`http://127.0.0.1:<端口>`）与 `AUTOGET_HANDOFF_CRED` 时启用；两者由桌面宿主投递：本应用 `pac.at` 的 `daemon: "auto-get"` 声明对共享下载服务的启动依赖，`apps.manifest` 中该服务的 `host.consumer_credentials["auto-scape"]` 给出本应用的凭据。应用条目在 `apps.manifest` 里不声明 `daemon`——该字段在那里必须是对象，写成字符串会让整份清单解析失败。地址必须恰为 `http://127.0.0.1:<端口>`（不含用户信息、路径或其他主机，否则 URL 解析器可能把凭据发往别处）。缺少任一、地址不合格、或凭据为空时，AutoScape 不挂接任何下载事件，网页下载由 WebView2 默认流程处理。
- 保存目录取 `AUTOSCAPE_HANDOFF_DIR`，缺省 `%USERPROFILE%\Downloads\AutoScape`。该目录必须落在 AutoGet 策略为 `auto-scape` 主体签发的 `dir_scopes` 内。
- 网页与渲染进程拿不到上述配置。

## 2. 候选

- 每个原生下载事件是一个候选，宿主用操作系统随机数生成器为其生成 128 位随机 `handoff_id`。同一次浏览器下载只有一个候选；用户分别发起的同 URL 下载是不同候选，不按 URL 合并。
- 资格：事件 URI 为 `http` 或 `https`，且此前 5 秒内有一条同 URI、方法为 `GET` 的文档请求（`WebResourceRequested` 的资源上下文为 `DOCUMENT`；图片或脚本对同一 URI 的 GET 不算）。表单 POST、`blob:`、`data:` 等不合格事件不交接，浏览器照常下载到保存目录，交接记录只写一行 `skipped`。
- 候选保留来源 URL、建议文件名与已知大小。文件名取 `Content-Disposition` 的 `filename`（含 RFC 5987 形式），否则取 URL 末段；路径分隔符、保留字符与控制字符被替换，去掉首尾点与空格，最长 120 字符；`CON`、`NUL`、`COM1` 等 Windows 设备名加下划线前缀。
- 下载事件一经到达，宿主就接管并把结果路径改到保存目录：不合格的事件立即完成延迟，由浏览器继续下载；其余事件按 §3 决定。因此无论最终由谁下载，文件都不进入浏览器的默认下载目录，也不显示 WebView2 自带的下载界面。实测表明 `Handled=false` 时 WebView2 自己的流程不采用宿主设置的路径，所以宿主始终把事件保持为已处理。

## 3. 决定与交接顺序

用户决定前浏览器保持传输（WebView2 的延迟不暂停传输），AutoGet 不传输。提示的截止时间为 30 秒。

| 情形 | 宿主动作 | 交接记录 |
|---|---|---|
| 拒绝、超时 | 完成延迟，事件保持已处理，浏览器原下载继续写入保存目录 | `seen → released` |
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

`--webview-probe` 脚本动作：`wvclick:<选择器>`（真实鼠标点击）、`dlanswer:yes|no`（回答提示，提示尚未出现时记为待答）、`dlwait:<step>[:<字节数>]`（等待记录出现该步骤，可同时要求文件达到该长度）。

## 6. 边界

- 提示目前是系统消息框，与应用外壳一致的原生界面留待后续计划。
- 生产启用仍受 AutoGet PLAN-007 §5.3 的服务进程身份验证门槛约束。
