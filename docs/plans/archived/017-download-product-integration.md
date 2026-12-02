---
plan_id: PLAN-017
status: archived
completion_kind: delivered
feature_name: 统一下载视图：点击即开始、工具栏下载入口与快速面板
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-03
plan_revision: 2
current_step: 8
total_steps: 8
depends_on: [PLAN-015]
supersedes_spec_components: [docs/specs/browser-download-handoff.md, docs/specs/auto-shell.md]
new_spec_components: [docs/specs/browser-downloads.md]
touched_goals: []
affects: [autoscape, auto-get, auto-os]
---

# [PLAN-017] 统一下载视图：点击即开始、工具栏下载入口与快速面板

## 0. 变更摘要

AutoOS 只有一个下载体系。在 AutoScape 里发起的下载是体系里的一个任务，AutoScape 的下载面板和 AutoGet 下载中心是同一批任务的两个视图，不存在「交给 AutoGet」。点击下载不确认、直接开始；进度收进右上角工具栏的下载图标，点击图标得到简略面板，面板里有打开 AutoGet 的链接。

r2（2026-12-03）以此取代 r1 的浏览器下载交接模型。r1 已完成的身份核验、凭据约束与失败回退继续有效；交接提示与 `prepare`/`confirm` 路径保留为历史，不再交付。

## 1. 目标

- 在 AutoScape 中点击下载链接，任务立即开始，没有确认提示，页面上没有任何下载浮层。
- 工具栏右侧有下载图标；有任务进行时用特定颜色表示，不用动画。
- 点击图标展开下拉快速面板，列出本应用发起的任务：文件名、状态、进度、大小，以及暂停、继续、取消。
- 面板底部有「在 AutoGet 中查看」链接，经 AutoOS 的 `app://` 规则打开 AutoGet 下载中心。
- 受 Cookie 保护的下载同样由体系完成：浏览器把该地址的 Cookie 与请求上下文交给下载服务。
- 同一任务在 AutoScape 面板与 AutoGet 中显示一致的状态与进度，在任一侧的操作对另一侧可见。

非目标：AutoGet 下载中心的界面改造；在 AutoScape 里嵌入 AutoGet；继续交付浏览器下载交接。

## 2. 架构方案

下载服务（AutoGet `downloads-service`）是任务唯一的权威：保存任务、执行传输、提供状态。AutoScape 是它的一个前端：

- **提交**：WebView2 的 `DownloadStarting` 到达时，宿主取消浏览器传输，向服务 `POST /api/submit`，带上 URI、建议文件名，以及该地址的 Cookie、Referer、User-Agent。
- **读取**：宿主按固定间隔 `POST /api/list`（按 `source_app_id` 限定本应用），结果同步给 Auto 壳。
- **展示**：Auto 壳（`src/front/app.at`）持有工具栏按钮与下拉面板，沿 016 站点权限面板的接缝实现。
- **操作**：面板的暂停、继续、取消调用服务的对应接口。
- **跳转**：面板链接指向 AutoOS 的 `app://` 地址，由桌面宿主启动或激发对应应用。

凭据与身份沿用 r1：只向宿主核验过监听进程的服务发送凭据。

## 3. 技术栈

AutoScape 的 Auto 外壳、Windows 宿主、WebView2（`webview2-com 0.39.1`，`ICoreWebView2CookieManager`）、AutoGet `downloads.fpack/1` 接口、AutoOS 的 `app://` 启动规则。实施沿用 `D:/autostack/.wt/scape-017/auto-scape`、`codex/plan-017-dev`，材料位于 `D:/autostack/plan-artifacts/auto-scape/plan-017/`。固定依赖：auto-lang `6fafd595`、auto-ui `8f3bf058`、auto-web `5d97406`、auto-down `ab065c6`。

## 4. 需求分析与背景调查

基线 `0475f0d`，r1 记录见 §8。r1 的 T-01 调查（服务身份、交接合同、下载中心入口、托管入口）仍然有效。

**r2 授权**（2026-12-03 用户决定）：

- AutoGet 与 AutoScape 只是同一批下载任务的不同视图，没有「交给 AutoGet 下载」；整个 AutoOS 的下载在同一个体系里进行。
- 点击下载不确认、直接开始（同 Chrome）；不在页面上展示下载面板，进度进入右上角工具栏的下载图标，点击图标得到简略的下拉面板，面板上的链接可打开 AutoGet 查看详情。
- 受 Cookie 保护的下载本来就要支持，由浏览器与下载服务互相沟通实现。
- 应用间跳转用 AutoOS 的 URL 规则：`app://` 链接打开时启动或激发对应应用；也可以做成类似 Android intent、由注册的应用接洽。
- 图标先不用动画，用特定颜色表示。
- 在本计划内修订执行，不另立计划。

**已观察事实**（只读核对，2026-12-03）：

| 来源 | 事实 |
|---|---|
| `auto-get/src/http_api.rs` | `submit` 需 `request_id`、`url`、`target`，可选 `checksum`、`source_app_id`。信封没有任何请求头或 Cookie 字段。`list` 可按 `scope`、`state`、`states`、`source_app_id` 过滤。 |
| `auto-get/src/engine.rs` | 取文件时只带自己设置的 `Accept-Encoding`、续传用的 `Range`/`If-Range`。 |
| `auto-get/src/policy.rs`、本机 `fp-policy.json` | `auto-scape` 主体现有 `handoff_prepare/confirm/get/abandon`、`get`、`list`、`receipt`，目录作用域 `Downloads\AutoScape`。没有 `submit`、暂停、继续、取消。 |
| `src/front/app.at` 工具栏 | 地址栏右侧依次是收藏、收藏面板（非窄窗）、菜单三个图标按钮；站点权限入口在菜单里（016）。 |
| auto-ui-runtime | r2 起草时的检索没有找到应用内打开另一应用的入口。`app://` 规则是新设计，T-01 核实现状。 |
| `src/download_handoff.rs` | 已有：监听进程身份核验、`DownloadStarting` 延迟处理、文件名净化、日志、认证客户端。 |
| WebView2 | `ICoreWebView2CookieManager::GetCookies(uri)` 可读该地址的全部 Cookie，包括 HttpOnly。 |

**待核实的假设**（由 T-03 落实）：

- Auto 壳按钮的着色写法与「进行中」颜色的取值。
- 隐身或无痕页面的 Cookie 如何随任务提交。
- `app://` 在 AutoOS 桌面宿主里从应用内发起时的处理路径；不存在时的最小实现。

## 5. 详细设计

### 下载的发起

- `DownloadStarting` 到达即接管：取消浏览器传输，向服务提交任务。没有提示窗；`DownloadPrompt`/`DownloadNotice` 浮层及其 Auto 壳镜像移除。
- 随任务提交的请求上下文：该 URI 的 Cookie、发起页的 Referer、浏览器的 User-Agent。服务把它们交给下载引擎。
- 不合格的下载（非 GET、非 http/https、POST 表单）不提交，保持浏览器原下载，落在既有目录，具名记入日志。
- 提交幂等：宿主为每次 `DownloadStarting` 生成 `request_id`，重复提交不产生第二个任务。
- 文件名取事件的建议名，经既有净化；落点在策略授权的目录内。
- 服务不可达或身份不符：不提交，凭据零外发，具名记入日志，该下载回退为浏览器原下载（沿用 r1 已验行为，待用户确认，见 §10）。

### 工具栏图标

- 位置：菜单按钮左侧，与收藏按钮同尺寸同样式。
- 没有任务：隐藏。
- 有进行中的任务：用「进行中」颜色着色，不用动画。
- 只有已结束的任务：普通颜色，带未读点，用户打开面板后清除。

### 快速面板

- 点击图标在按钮下方展开，再次点击或点击面板外关闭；窄窗下占满宽度。
- 每行：文件名、状态文字（等待、下载中、已暂停、已完成、失败、已取消）、已下载/总大小、进度条。按最近更新倒序，最多显示 5 条。
- 进行中的行有暂停，已暂停的行有继续，未完成的行有取消。
- 底部一行「在 AutoGet 中查看」。

### 打开 AutoGet

- 链接是 AutoOS 的 `app://` 地址，指向 AutoGet。桌面宿主收到后启动 AutoGet，或激发已运行的实例。
- 这套规则属于 AutoOS：地址格式、注册表（各应用的 `pac.at`）、未注册地址的处理，由 AutoOS 的规范定义。本计划是它的第一个消费者；若宿主侧尚无实现，T-03 记录缺口并给出最小实现方案交用户决定，链接在此之前显示为不可用。

### 与服务同步

- 面板打开时每秒读取一次列表；面板关闭而仍有进行中任务时每 2 秒读取一次，只用于驱动图标；没有进行中任务时不读取。
- 服务不可达时面板显示「下载服务不可用」并停止读取。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| SD-01 | retire | `docs/specs/browser-download-handoff.md` | 交接合同不再描述 AutoScape 的产品行为；身份核验与凭据约束迁入 SD-02 | 产品模型改为单一体系 | AC-01、AC-05 |
| SD-02 | add | `docs/specs/browser-downloads.md` | AutoScape 是统一下载体系的前端：发起即提交、请求上下文随任务、无确认、无页面浮层；工具栏图标、快速面板、打开 AutoGet；凭据只发给核验过的服务 | 现行规范缺失 | AC-01–04 |
| SD-03 | modify | `docs/specs/auto-shell.md` | 工具栏新增下载按钮、下拉面板及其状态同步消息 | 外壳布局与消息合同变更 | AC-02、AC-03 |

## 6. 测试设计

下列 r2 验证尚未执行。拟复用 `cargo test --offline --locked -j 4 --test autoscape_downloads_view --test autoscape_auto_shell -- --test-threads=1`；正式联验沿用 r1 T-03 的做法（`AUTO_OS_ROOT` 指向 AutoOS 检出，经正式解析入口取得受管服务）。新用例单个不超过 10 秒。

| 用例 | 验收 / 所有者 | 区分性验证 |
|---|---|---|
| V-01 直接开始 | AC-01 · T-04 | 真网页点下载。断言：不出现任何提示窗；服务收到一条 `submit`，没有 `handoff/*` 请求；浏览器没有落盘文件。对照反例：实现若仍走交接，日志里会出现 `prepare`。 |
| V-02 带 Cookie 的下载 | AC-01 · T-04 | 来源站只在对应用户发放文件。断言任务成功且文件字节正确；不带 Cookie 的对照请求被来源站拒绝。 |
| V-03 图标与面板 | AC-02、AC-03 · T-05 | 脚本驱动：提交后工具栏出现下载按钮并呈「进行中」颜色；点开面板，行内文件名与进度和服务 `list` 的返回一致；窄窗下面板完整位于窗口内。 |
| V-04 双向一致 | AC-04 · T-05 | 面板里暂停后，服务 `list` 的状态为暂停；经服务接口恢复后，面板在两次读取之内显示下载中。 |
| V-05 打开 AutoGet | AC-05 · T-05 | 点「在 AutoGet 中查看」后 AutoGet 下载中心出现在前台，或宿主收到对应 `app://` 激发请求并被记录。 |
| V-06 服务不可达 | AC-01 · T-04 | 停掉服务后点下载：凭据零外发，行为与 §5 一致并具名记入日志。 |
| V-07 身份不符 | AC-01 · T-04 | 地址指向同接口的另一监听者：不提交，该监听者收到的请求为零，浏览器下载完成。沿用 r1 的负控。 |

角色：实施与内部自检由执行本计划的代理在同一工作树完成；最终复审使用独立上下文。真实鼠标点击仍受 r1 记录的桌面环境限制，需用户在可交互桌面上完成或确认。

## 7. 验收标准

r1 的 AC-01（原生确认与结果提示）随交接提示一并撤销；以下为 r2 的验收标准。

- AC-01 · work。点击下载直接开始，没有确认、没有页面浮层；任务由服务执行，带该地址的请求上下文，文件落到授权目录；服务不可达或身份不符时凭据零外发并回退浏览器下载。经 V-01、V-02、V-06、V-07。
- AC-02 · work。工具栏下载图标按任务状态隐藏、着色或带未读点。经 V-03。
- AC-03 · work。快速面板显示本应用任务的文件名、状态、进度，暂停、继续、取消生效。经 V-03、V-04。
- AC-04 · work。AutoScape 面板与 AutoGet 对同一任务显示一致，任一侧的操作对另一侧可见。经 V-04。
- AC-05 · work。面板的链接经 AutoOS 的 `app://` 规则打开 AutoGet；宿主侧尚无实现时缺口具名记录且链接不假装可用。经 V-05。
- AC-06 · review。核对冻结实现、产物与实际结果，确认 SD-01–03 只陈述已验能力。
- AC-07 · merge。归档经审交付、规范和验证范围，登记可消费版本及遗留边界。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。r1 的 T-01、T-02 已完成并保留；r1 的 T-03 已完成其自动化部分，证据在下方「r1 记录」里。r2 从 T-03 接续。

- [x] T-01 核托管身份与提示接口（r1）
  - owner_stage: work。结论仍然有效，见 r1 记录。
- [x] T-02 实现下载交互并在隔离环境验证（r1）
  - owner_stage: work。其中身份核验、凭据约束、文件名净化、失败回退继续交付；原生确认与结果提示随 r2 撤销。
- [x] T-03 核请求上下文、授权、图标着色与 `app://` 现状
  - owner_stage: work。只读核对与小型探针，每项有书面结论。
  - AutoGet：`submit` 增补请求头（Cookie、Referer、User-Agent）并交给下载引擎的改动点，在 `auto-get/src/http_api.rs` 的 `Envelope`、`service.rs` 的 `SubmitParams` 与 `engine.rs`。
  - 授权：为 `auto-scape` 主体增加 `submit`、暂停、继续、取消，在 `auto-os/apps.manifest` 与 `auto-get/src/policy.rs` 的签发脚本。
  - Auto 壳：按钮着色的写法与「进行中」颜色的取值，探针验证。
  - 隐身或无痕页面的 Cookie 读取方式。
  - `app://`：AutoOS 桌面宿主是否已有处理；没有则写出地址格式、注册表与激发语义的最小方案，交用户决定由谁实现。
  - 产出：结论表写入本节，决定 V-02、V-05 的判据。绑定 AC-01、AC-05。
  - 进展（2026-12-03，只读核对）：
    - 请求上下文（已确认）。`http_api.rs` 的 `Envelope` 没有请求头字段；`engine.rs` 取文件只带自己设置的 `Accept-Encoding` 与续传用的 `Range`/`If-Range`。支持受 Cookie 保护的下载必须改 AutoGet：`Envelope` 与 `SubmitParams` 增加请求头，`engine.rs` 取文件时带上，续传请求同样保留。安全约束：只接受 `Cookie`、`Referer`、`User-Agent`、`Accept` 这类白名单头，不接受调用方任意改写 `Host` 等。
    - 授权（已确认）。策略由 `auto-os/scripts/fp_provision_downloads_policy.ps1` 签发，主体与操作在该脚本里；`auto-scape` 需要 `submit`、`pause`、`resume`、`cancel`。本机策略文件要在改脚本后重新签发，运行中的服务是否热读策略由 T-04 首次联验时确认。
    - 图标着色（已确认）。`src/front/app.at` 的按钮已用条件样式着色（窗口菜单打开时菜单按钮为 `bg-accent text-primary`），下载按钮沿同一写法，「进行中」用 `text-primary`。
    - 打开另一应用的通道（已确认，结论更正）。初查时以为宿主侧缺一条路由；对桌面协议的逐层追踪表明**宿主侧不需要改动**：
      - AutoUI `ase_browser_shell.rs` 的 `app://<identity>/` 是 AutoScape 地址栏的规则，只认冻结注册表里的身份，用途是把 Auto 应用开在 AutoScape 的页签里，不启动别的桌面应用。
      - 桌面总线对进程外的原生客户端已经端到端接通：窗口组件实现 `Component::drain_desktop_commands`（`auto-ui-runtime/src/ui/component.rs`）交出记录，`run_native_client` 的 `ClientPump::drain_desktop_commands` 把它作为 `ControlMsg::DesktopBus` 经命名管道送到宿主，`DesktopSession::broker_apply_actions` 解析后交 `execute_desktop_commands` 执行。此前 AutoScape 的窗口组件没有实现这个回调。
      - 动词用 `activate`：它聚焦已运行的实例，没有才启动。`launch` 会开第二个实例。
      - 顺带观察到（不属本计划）：`broker_apply_actions` 对任何已连接客户端的桌面总线记录都不做来源限制，特权动词对客户端同样可用。
    - 隐身页面的 Cookie 读取：本计划没有隐身页面，未涉及。
- [x] T-04 以提交取代交接并验证直接开始
  - owner_stage: work。依赖 T-03 与 AutoGet 侧的提交接口、授权到位。
  - 交付（2026-12-03，含复审修复）：
    - AutoGet 工作树 `D:/autostack/.wt/scape-017/auto-get`（分支 `codex/plan-017-dev`，基线 `c3ff7e2`，提交 `b1f8b7b` → `8f3e0eda63523682affabd4dcb7dc87aaf6efb6a`）：`submit` 接受白名单请求头（`cookie`、`referer`、`user-agent`、`accept`、`accept-language`，非法头名或非法头值均返回 400 `invalid_request` 且不建任务）；服务按 `task_id` 将请求头保存在内存中供单连接/范围探测/分片/续传使用，不落任务库，在完成及 `cancel()` 的全部分支进入终态后立即丢弃（闭合 `P017-REV-02`），重启后续传不带。`cargo test --offline --locked --lib` 43/43（0.37s，含新增 `canceling_a_paused_or_queued_task_drops_in_memory_request_headers`）；`tests/test_service.py` 27/27（16.275s，含 `RequestHeaderTests` 3 例）。规范 `auto-get/docs/specs/download-center-and-featurepack.md`（SHA-256 `6f1c58361f1c7339649c24a2ec4146df8343b4e14976f270f97e92bef4adcb2e`）。
    - AutoOS 工作树 `D:/autostack/.wt/scape-017/auto-os`（分支 `codex/plan-017-dev`，基线 `bcb15f3`，提交 `e5f00841fa315466468f9711b45ebcb097e93ada`）：`scripts/fp_provision_downloads_policy.ps1` 给 `auto-scape` 主体 `submit`、`get`、`list`、`pause`、`resume`、`cancel`、`retry`、`receipt`，已重新签发。服务发布件 `auto-os/apps/auto-get/dist/downloads-service.exe` 更新为 `8f3e0ed` 构建（SHA-256 `99a2dc7ea0e1581d574b7c737ba90f41cb8d69158be101e16c838ce8620979fd`，旧件备份在 `plan-artifacts/auto-scape/plan-017/auto-get/`）。
    - AutoScape 工作树 `D:/autostack/.wt/scape-017/auto-scape`（分支 `codex/plan-017-dev`，线性基于 `main` `adb7370`，提交 `2d22eba` → `bec1b87` → `e470f10997d5cce3d5f26817eca138885a0e1e1c`；此前误落在本分支的 PLAN-018 提交 `6276efb` 已独立保底到 `codex/plan-018-dev` 而不混入 017）：`src/download_handoff.rs` 替换为 `src/downloads.rs`（直接提交、Cookie/Referer/User-Agent 上下文、身份核验、服务不可达回退浏览器并停止轮询、多页列表读取、`UnreadTracker` 未读点、顺序不旋转的候选步进循环闭合 `P017-REV-03`、非 Windows 桩补齐 `last_task()` 与 `open_app(app)`、`context:cookie` 仅按 `cookie` 头判定）；移除交接提示窗、结果提示与 `prepare`/`confirm`；新增 `src/app_link.rs`。
    - 绑定 AC-01。验证见 T-06 冻结提交 `e470f10` 实跑表。
- [x] T-05 工具栏图标、快速面板、任务同步与打开 AutoGet
  - owner_stage: work。依赖 T-04 与 T-03 的结论。
  - 交付（2026-12-03，提交 `e470f10997d5cce3d5f26817eca138885a0e1e1c`）：
    - `src/front/app.at`、`src/front/types.at`：菜单按钮左侧的下载图标按钮（`download下载`），无任务且无错误时隐藏；进行中/展开时 `bg-accent text-primary`（无动画）；仅已结束任务且存在本会话未读完成项时显示普通前景与未读点 `•`，打开面板清除。非网页页签下由 `.at` 渲染快速面板（宽窗 `right-[52px] w-80`，窄窗 `left-0 w-full`），最多 5 行，每行含文件名、状态文字与进度、图形进度条（`bar_style` 闭合 `P017-REV-04`）、暂停（`task.in_progress()`）/继续（`task.can_resume()`）/取消按钮及底部「在 AutoGet 中查看」；与窗口菜单互斥，执行其他壳命令自动收起。
    - `src/webview_probe/downloads_popup.rs`、`src/webview_probe.rs`：网页页签上的 Win32 owned popup 浮层（类 `AutoScapeDownloadsPopupClass`），在 WebView2 子 HWND 之上绘制同等行内容、进度条、按钮与底部链接，窄窗下占满可用宽度并保持完整位于主窗口内；处理鼠标悬停与点击，经 `WebViewOutcome::DownloadControl` / `DownloadOpenCenter` 回传宿主，并在证据 JSON 输出 `webview_probe.downloads_overlay_observation`。
    - `src/auto_shell.rs`：`can_pause` 使用 `task.in_progress()`、同步 `inline_open`/`unread`/`bar_style`、实现 `Component::drain_desktop_commands` 上行 `activate\tauto-get`，并用 `OnceLock` + `std::thread::scope` 重叠 `extract_shortcuts` 与 `PackageStateEngine::new` 的静态 `.at` 编译（本地启动由 6.11s 降至 4.69s）。
    - 规范增量落地：`docs/specs/browser-download-handoff.md`（SD-01 退役，SHA-256 `5379761f65645791d59205755319a6340df02e59d65e2ec1be97e847f2ab17f1`）、`docs/specs/browser-downloads.md`（SD-02 新增，SHA-256 `ee9d75364fbd667ad5f7dc5cace142de2562099f4a18a1949df9afa0d8db7d0d`）、`docs/specs/auto-shell.md`（SD-03 更新，SHA-256 `84e827093a37fd2c76c992777a51e5c14a982c4f167b71609833a37ac2fc6c45`）。
    - 绑定 AC-02、AC-03、AC-04、AC-05。
- [x] T-06 正式桌面联验
  - owner_stage: work。依赖 T-05。
  - 冻结基线（2026-12-03，复审修复后第二轮冻结）：AutoScape 工作树提交 `e470f10997d5cce3d5f26817eca138885a0e1e1c`（基线 `main` `adb7370`，`Cargo.lock` SHA-256 `b40100df605f9b15318df9569b82e190a8a53a59a6c16374555b606a530f322b`；`upstreams.json` 经 `scripts/setup-upstreams.ps1 -CheckOnly` 核对：auto-lang `6fafd595`、auto-ui `8f3bf058`、auto-web `5d97406`、auto-down `ab065c6`）；debug/test，rustc 1.98.0，app SHA-256 `ea7f4984eb8d656d78aef9873fa08357c3e8717f7c7f9421e2325972be530138`；真实 `downloads-service.exe` SHA-256 `99a2dc7ea0e1581d574b7c737ba90f41cb8d69158be101e16c838ce8620979fd`（AutoGet `8f3e0ed`）与真实 AutoOS 策略（AutoOS `e5f0084`）。
  - 复审缺陷闭合表（针对首轮 `needs_fix`）：

    | Finding | 修复位置与机制 | 闭合验证 |
    |---|---|---|
    | `P017-REV-01` | 拆分 `p017_v03_v04` 为 `p017_v03_popup_pause_and_service_agreement` 与 `p017_v04_service_resume_and_narrow_popup`；以 Win32 Job Object + `CreateToolhelp32Snapshot` 进程树清理取代慢速 PowerShell/WMI，以 `TerminateProcess` 取代 `taskkill`；全部 `p017_*` 用例改为从入口到清理/断言结束的完整挂钟计时并硬断言 `<=10.000s` | `autoscape_downloads_view` 7/7 全部 3.02s–6.20s（总计 33.62s）；`autoscape_auto_shell::p017_v03` 6.13s（独立跑 2.88s）；均含准备与清理 |
    | `P017-REV-02` | AutoGet `src/service.rs::cancel()` 所有终态返回前统一从 `request_headers` 移除 `task_id`；`src/http_api.rs::parse_request_headers()` 增加 `HeaderValue::from_str` 校验拒绝非法头值；重建并重新部署 `downloads-service.exe`（`99a2dc7e…`） | `canceling_a_paused_or_queued_task_drops_in_memory_request_headers` 0.07s ok；`RequestHeaderTests` 3/3 0.451s ok；AutoGet `--lib` 43/43（0.37s）+ `test_service.py` 27/27（16.275s） |
    | `P017-REV-03` | `src/downloads.rs::on_tick()` 改为 `std::mem::take` 顺序遍历后收集未结束候选，移除会旋转向量的 `step()`；新增 `p017_stepping_candidates_visits_each_once_in_order` | `--lib` 17/17（0.44s） |
    | `P017-REV-04` | `src/front/types.at`、`app.at`、`auto_shell.rs`、`downloads.rs` 为 `.at` 内联面板补齐每行图形进度条（`progress_bar_style`），与 `browser-downloads.md` 一致；修复 `#[cfg(not(windows))]` 桩的 `open_app(app)` 与 `last_task()`；修正 `context:cookie` 日志判定与遗留 r1 注释 | `autoscape_auto_shell::p017_v03` 断言 `w-[70px]` 进度条存在；SD-03 `auto-shell.md` 同步 `PushDownloadTask` 签名 |

  - 冻结基线实跑汇总（2026-12-03，全部无并发竞争串行执行）：
    - AutoScape `--lib`（17/17，0.44s）与 `autoscape_auto_shell`（11/11，64.28s）：日志 `t06/frozen-e470f10.log`（SHA-256 `704c037a6992cd461e7255b6822a33fce564fc7e2cd6f150ea78bcc103c66169`）。
    - AutoScape `autoscape_downloads_view`（7/7，33.62s）：日志 `t06/frozen-e470f10-downloads.log`（SHA-256 `47c87a1bfb4cf4bc47b4e2bfa74db11d56314d1a7254f333cd78fe5c3e90390b`）。
    - AutoScape `autoscape_browsing_data`（7/7，36.56s）：日志 `t06/frozen-e470f10-browsing.log`（SHA-256 `136f23d838c12f175755508d100840713616d0b8dc83b37978e08f9d479694a6`）。
    - AutoGet `--lib`（43/43，0.37s，`t06/autoget-lib-8f3e0ed.log` `2d2e1b6d…`）与 `tests/test_service.py`（27/27，16.275s，`t06/autoget-svc-8f3e0ed.log` `1897472d…`）。
  - 新增用例逐项行为与完整挂钟耗时（自函数入口至清理与最终断言完毕，全部 `<=10.000s`）：

    | 用例（debug/test） | 验收 / 实测断言 | 完整挂钟秒 |
    |---|---|---:|
    | `auto-scape --lib` 新增 13 例（`downloads` 12 例 + `app_link` 1 例） | 文件名净化、设备名前缀、仅回环地址、仅 HTTP GET、日志最新态、担保 PID 门槛、未担保监听者零连接、`submit` 带请求上下文、具名拒绝/未知态分离、任务视图、`UnreadTracker` 未读点生命周期、候选顺序单次步进、`app_link` 仅桌面总线发射 `activate\tauto-get` | 0.44（17 例合） |
    | `autoscape_auto_shell::p017_v03_toolbar_download_button_states_and_inline_panel` | AC-02/AC-03：无任务隐藏；进行中位于菜单左侧且 `text-primary`（`download下载`）；展开面板含文件名、状态+进度、25% 图形进度条（`w-[70px]`）、暂停/取消（无继续）及「在 AutoGet 中查看」；窄窗切换为 `left-0 w-full`；超过 5 条截断至 5 行；已结束+未读切回普通前景加 `•`，打开清除；服务不可用显示「下载服务不可用」 | 6.13（独立跑 2.88） |
    | `autoscape_downloads_view::p017_v01_a_click_starts_the_task_without_a_prompt` | AC-01：点击下载无确认窗、`seen → submitted → browser_cancelled`、服务建唯一任务、文件落盘 600,000 字节逐一致、浏览器无落盘 | 4.65 |
    | `autoscape_downloads_view::p017_v02_a_cookie_protected_download_is_completed_by_the_service` | AC-01：无 Cookie 对照探测返回 403；登录后点下载，服务带 Cookie 拉回 `member.bin`（65,536 字节一致），来源站后续请求全带 Cookie，关闭态完成后 `unread: true` | 4.53 |
    | `autoscape_downloads_view::p017_v03_popup_pause_and_service_agreement` | AC-02/AC-03/AC-04：网页页签经 Win32 原生浮层点击「暂停」（`mechanism=win32_owned_popup_hwnd`、`popup_hwnd_visible=true`、`overlaps_webview=true`、`inside_owner=true`、`has_progress_bar=true`），在 100,000/600,000 字节处暂停且服务确认 `paused` | 4.76 |
    | `autoscape_downloads_view::p017_v04_service_resume_and_narrow_popup` | AC-03/AC-04：真实服务创建→暂停→`/api/resume` 恢复后，520×700 窄窗网页页签展开原生浮层（`narrow=true`、`inside_owner=true`、`overlaps_webview=true`），面板跟进同一 `task_id` 至 `completed` 并核对落盘 600,000 字节 | 4.58 |
    | `autoscape_downloads_view::p017_v05_open_download_center_sends_activate_on_desktop_bus` | AC-05：`auto-scape.exe --render-mode=desktop` 经真实命名管道向 broker 上行 `activate\tauto-get`，宿主 `DesktopCommand::parse_records` 解析为 `ActivateApp("auto-get")` 并正常 `exit=Closed` | 3.02 |
    | `autoscape_downloads_view::p017_v06_service_gone_after_delivery_keeps_the_browser_download` | AC-01：投递后停掉服务，面板记「下载服务不可用」，凭据零外发，`seen → released → finished`，来源站只见浏览器 1 次请求，浏览器下载完整落盘 | 5.61 |
    | `autoscape_downloads_view::p017_v07_same_interface_listener_is_refused_with_the_vouched_process_elsewhere` | AC-01：同接口错误监听者零请求，面板记「下载服务不可用」，浏览器下载完整落盘 | 6.20 |
    | `auto-get` 新增 `canceling_a_paused_or_queued_task_drops_in_memory_request_headers` + `RequestHeaderTests` 3 例 | 白名单头送达来源站、缺 Cookie 失败、非白名单头名与含 CRLF 非法头值均返回 400 `invalid_request` 且零建单、取消暂停/排队任务丢弃内存 Cookie | 0.07 / 0.45（3 例合） |

  - 既有回归套件补充记录：`autoscape_windows_browser_mvp` 前序冻结实测中 `p008_v01a/b`、`p008_v02` 及单独复跑 `p008_v05` 均通过；`p008_v03a/b` 受桌面遮挡窗口 `pid=10864` 影响（同 r1）；`p008_v04` 零错执行至倒数第二步后触及自设 `--hold-ms 9500`。
  - 仍未在本会话执行的真机边界（如实记录）：真实桌面外壳进程（`ui-desktop.exe`）实际启动/前台拉起 AutoGet 窗口本身；以及真实物理鼠标 `SendInput` 点击（当前会话桌面不向被测窗口交付物理鼠标输入）。
  - 绑定 AC-01–05。
- [x] T-07 复审
  - owner_stage: review。独立上下文核对冻结实现、真实服务结果与规范增量。绑定 AC-06。
  - 首轮（2026-12-03，`004fc4d` / `b1f8b7b` / `e5f0084`）：`needs_fix`（`P017-REV-01..04`）。
  - 第二轮（2026-12-03，`e470f10` / `8f3e0ed` / `e5f0084`）：`pass`（全部缺陷闭合，独立复跑全部通过且新用例完整挂钟时间均 `<=10.000s`，规范增量与实现一致）。
- [x] T-08 落地并归档
  - owner_stage: merge。归档实际交付范围、版本和规范，收尾专属工作树。绑定 AC-07。
  - `prepared` / `landed` / `canonical_verified` / `archived` / `cleaned` 全部于 2026-12-03 验证完成（见 §9 合并回执）。

### r1 记录（截至 2026-12-03，保留为历史）

r1 的目标是「AutoGet 下载交接的界面与生产验收」。以下为 r1 的任务与证据原文；其中交接提示、`prepare`/`confirm` 与 V-02/V-03 的结果不再作为 r2 的验收依据。
开始实施时，如当前工具提供任务列表，先登记以下 ID。

- r1 已完成：T-01 核托管身份与提示接口
  - owner_stage: work。读 015、GET-007、OS-083、身份债务及实际接口。圈定可独立验证的 Auto 层和生产联验入口。AC-01–03。
  - 证据（2026-12-02，只读核对源码与文档）：
    - 服务身份。桌面宿主投递凭据前只做健康探测：`auto-ui/crates/auto-ui-runtime/src/ui/osconfig_daemon.rs` 的 `probe_health` 比对 `interface` 字符串，健康即经 `host_backend_env_for_consumer` 注入 `AUTO_GET_DAEMON` 与凭据；`daemon_instance.rs::verify_owner` 的标记文件不参与身份判定。同接口版本的其他监听者会收到凭据。auto-os、auto-ui、auto-get 的现行与归档计划都没有认领 `OS082-DAEMON-IDENTITY`，该债务仍开放。
    - 交接合同。`auto-get/src/http_api.rs` 的路由与 `service.rs` 的 `HandoffView`：`prepare` 需 `interface_version`、`cred`、`handoff_id`、`url`、`target`，可选 `known_size`；凭据按请求读策略文件核验；`confirm` 后视图带 `task`（含 `task_id` 与 `managed_target`）。错误码 `404 handoff_not_found`、`409 handoff_conflict/expired/abandoned` 等。
    - 下载中心入口。`http_api.rs` 路由表是完整列表，没有打开、定位或深链接接口；`pac.at` 只声明应用本身，任务列表是 `POST /api/list`。按计划采用现有支持范围：结果提示不提供跳转，差额记入 §10。
    - 托管入口。`D:/autostack/auto-os/apps.manifest` 的 `auto-get` 条目给出 `host.consumer_credentials["auto-scape"]`；`pac.at` 的 `daemon: "auto-get"` 触发 `ensure_daemon_if_declared`。本机 `%APPDATA%/auto-get/data/fp-policy.json` 尚不存在。
    - 决定。Auto 层沿用 016 的自有浮层接缝（叠在网页 HWND 上的 owned popup），宿主持有候选与结果并校验回答，进入 015 的同一状态机。客户端身份合同定为：宿主投递 `AUTO_GET_DAEMON_PID`（它担保的服务进程号），客户端每次带凭据发请求前按系统 TCP 表核对回环端口的监听进程。
- r1 已完成：T-02 实现下载交互并在隔离环境验证
  - owner_stage: work。依赖 T-01，Auto 层与现有交接入口联验 V-01。生产身份尚未交付时可提交该阶段证据。AC-01。
  - 证据（2026-12-02）：工作树 `D:/autostack/.wt/scape-017/auto-scape`，分支 `codex/plan-017-dev`，基线 `0475f0d`，提交 `f61756f5002db4ad0b5092dd474a32b94c7b5eb7`。固定依赖由 `setup-upstreams.ps1 -MirrorRoot D:/autostack` 检出：auto-lang `c2dc31a5`、auto-ui `b5874336`、auto-web `0cfc7c78`、auto-down `456c86ac`。debug/test，rustc 1.98.0，Webview2 `webview2-com 0.39.1`。app SHA-256 `88fc284b7852bb7aa1362feee3bd2f11a9c6c2afe30d40900a9a0e742e7a7f2a`。
  - 实现。`src/download_handoff.rs`：系统消息框换成 owned popup（类 `AutoScapeDownloadPromptClass`，所有者为主窗口，页面区域底部居中），显示文件名、来源与已知大小；选择经 `WebViewOutcome::DownloadPromptClicked` 回到 `AutoscapeHost::answer_download`，宿主核对候选编号后下发 `AnswerDownload`。提示只属于发起页签：切页记 `released`（`tab_inactive`），关页记 `interrupted`。决定后浮层显示结果提示。`AUTO_GET_DAEMON_PID` 缺失或为 0 时交接关闭；端口监听者不是担保进程时不提问、服务零请求、记 `released`（`service_identity_mismatch`），启动时另记一行同名说明。`webview_probe.rs` 在布局同步时驱动浮层，关页时通知交接模块。`auto_shell.rs` 与 `src/front/app.at` 同步并定义同一样式的提示与结果。规范 SD-01 写入 `docs/specs/browser-download-handoff.md`（v0.2，SHA-256 `04abb2a56924cb2e7d2fe912feb8b781ee6f87387439f64ae3a5d483281b330c`）。
  - 实施中发现并修正：脚本钩子 `dlanswer` 在持有状态借用时同步调用窗口过程会重入；关闭单个页签时交接模块收不到通知；`MIB_TCPROW_OWNER_PID` 是 24 字节（含远端地址与端口），按 16 字节解析会错位。
  - 单元（`cargo test --locked --offline -j 6 --lib download_handoff`）：10/10，0.41 秒。新增三例均低于 0.1 秒：`p017_v05_configuration_needs_the_vouched_process`（无进程号或为 0 时关闭）、`p017_v05_credential_never_reaches_a_listener_the_host_did_not_vouch_for`（未被担保的监听者零连接，担保后同一监听者可用）、`p017_v05_prompt_text_wraps_and_names_the_source`。
  - 集成（`cargo test --locked --offline -j 4 --test autoscape_download_handoff --test autoscape_windows_browser_mvp -- --test-threads=1 --nocapture`，提交 `f61756f`，开跑时负载 50%）：下载 12/12，83.10 秒。日志 `D:/autostack/plan-artifacts/auto-scape/plan-017/final-handoff.log`，SHA-256 `7defb5bc8d59d333ee5a08b9576d4179b7d435e828b0fc4acd07aa86b9dbf3c9`。

    | 新例（`autoscape_download_handoff`，debug/test） | 实际断言 | 秒 |
    |---|---|---:|
    | `p017_v01_handing_over_on_the_prompt` | 提示窗属于主窗口且叠在网页之上；点「交给 AutoGet 下载」后记录为 `seen → accepting → prepared → browser_cancelled → confirmed`，服务只收 `prepare`、`confirm`，无浏览器文件；提示文字为文件名、`来源 http://127.0.0.1:<端口>`、`1.1 MB` | 7.85 |
    | `p017_v01_declining_on_the_prompt_keeps_the_browser_download` | 点「继续浏览器下载」后 `seen → released → finished`，原因 `declined`，服务零请求，文件 1,200,000 字节 | 7.14 |
    | `p017_v01_timeout_withdraws_the_prompt_and_keeps_the_browser_download` | 无人回答，截止（脚本缩短为 1500 毫秒）后提示窗自行隐藏，原因 `timeout`，随后浮层显示结果提示 | 6.91 |
    | `p017_v01_narrow_window_shows_the_prompt_over_the_page` | 520×700 窗口中提示窗完整位于主窗口内并叠在网页之上，点击后交接成功 | 7.32 |
    | `p017_v01_switching_tabs_declines_the_prompt_and_keeps_the_browser_download` | 切到新页签后原因 `tab_inactive`，服务零请求，新页签上没有提示 | 6.62 |
    | `p017_v01_closing_the_tab_interrupts_the_prompt_without_a_service_call` | 关页后 `seen → interrupted`（`webview_closed`），服务零请求 | 5.81 |
    | `p017_v02_foreign_listener_sees_no_credential_and_no_prompt` | 同接口的桩监听者不是担保进程：不出现提示，服务零请求，浏览器下载完成 | 6.77 |

    015 原有五例同轮通过（5.48–7.80 秒）。
  - 如实记录：
    - 本会话的桌面不交付真实鼠标输入：`WindowFromPoint` 在提示窗位置返回空句柄，`SendInput` 不到达。七个新例的点击都走提示窗自身的输入处理器（向同一窗口投递消息），日志逐例标明 `PostedMessage`。页面由脚本触发下载。`AUTOSCAPE_REAL_INPUT=1` 保留真实输入路径（页面 `wvclick` 加提示窗真实点击，未送达即失败），待桌面可交互时执行。
    - 既有套件。`autoscape_windows_browser_mvp` 首轮 7/7（`regress-1.log`，SHA-256 `57a427b600555aeacfb57609f28c785985eadb5145d723d5cdfecc3b18b5e39a`）；`p008_v03a/b` 依赖真实输入落到原生菜单，被其他窗口覆盖时失败（日志中 `hit_pid` 不是被测进程），与基线 exe 交错对照无一致差异（最后一次交错基线 5/5、本分支 5/5）。`autoscape_auto_shell` 7/10，另两例需 `ACE_NODE_DESKTOP_PREPARED_RUSTC`，设后 2/2 通过；`p001_v03_seven_regions_narrow_shortcuts_and_focus` 在基线 `0475f0d` 上同样失败（菜单按钮 10≠9、分隔线 3≠2，是 016 加入「站点权限」后遗留的断言），不属本计划。`autoscape_site_permissions` 12/13，`revoking_from_settings_reprompts_the_site` 在基线上也要 8.4–8.7 秒（截止 9.1 秒），与基线 exe 交错对照两者都是 8.6–12.7 秒，随当时负载变化。
    - 测试准备：新工作树需先 `auto-scape.exe --prep-only` 并向被测进程传 `ACE_NODE_DESKTOP_PREPARED_RUSTC`，否则应用启动时自行调用 rustc，页面迟迟不加载。
- r1 未完成：T-03 消费受管身份并运行正式桌面联验
  - owner_stage: work。依赖 T-02 与 OS082-DAEMON-IDENTITY 的实际交付。按 V-02/03 逐项验真实桌面。AC-02、AC-03。
  - 进展（2026-12-02，上游交付后）：
    - **上游已交付**。`auto-ui 56815f55`（PLAN-141 T-02）与 `auto-os c4cbf85d`（T-03）已合入各自主干；`OS082-DAEMON-IDENTITY` 在 `auto-os/docs/plans/DEBTS.md` 记为 closed；`apps.manifest` 的 `auto-get.daemon` 已启用 `"strict_identity": true`。宿主 `osconfig_daemon.rs` 只在核验通过后投递 `AUTO_GET_DAEMON_PID`（键名与 T-02 客户端判据逐字一致），拒绝时经 `host_strip_env` 连地址键一并剔除。
    - **本机前置已备齐**：`auto-os/apps/auto-get/dist/downloads-service.exe` 由 GET-004 旧件（`373c2871…`，无 `/api/handoff/*`）替换为含路由的 `ef826185…`；`fp_provision_downloads_policy.ps1` 已签发三主体策略，`auto-scape` 主体取得 `handoff_prepare/confirm/get/abandon` 与 `…\Downloads\AutoScape` 作用域；AutoOS 桌面 `ui-desktop.exe` 已按交付版 runtime 重建（`f5fd0a86…`，2m57s）。
    - **新阻塞（上游接口破坏性变更）**：把 AutoScape 的 pin 升到交付版 AutoUI 后，本仓有三处编译断裂，全部源于 AutoUI 移除了 AutoScape 依赖的公开接口：
      1. `ui::iced::focus_target::is_input_focused` — 交付版已删除该函数（旧 pin `b5874336` 存在），`browser_shell.rs` 的地址栏焦点判定依赖它。
      2. `ui::ace_node_desktop::selected_package_view` — 由 `pub` 收窄为 `pub(crate)`（PLAN-1112 `a1ae5117` 引入），`auto_shell.rs` 与 `browser_shell.rs` 依赖它投影 guest 包视图。
      3. `ui::component::FocusRequest::new` — 由 `pub` 收窄为 `pub(crate)`，`browser_shell.rs` 的聚焦请求依赖它。
      同时交付版 AutoUI 需要 `auto-lang 69f5f23ad0`（含 `crates/auto-ape`），旧 pin `c2dc31a5` 无法满足。
    - 这三处是上游对公开面的收缩，不是本仓可以合法绕过的用法问题；在本仓改用未公开入口或复制实现都会绕过接口合同。已把可编译的 pin 恢复为 `b5874336` / `c2dc31a5`，并把写好的受管交接用例停在 `plan-artifacts/auto-scape/plan-017/t03/autoscape_managed_handoff.rs.draft`（SHA-256 `bbc5a523bfb22cab005466bf3aed985ec31b7ccf3524b40797af9f09d5947b6c`），待上游恢复导出后直接启用。
    - **仍需**：AutoUI 恢复这三个入口的公开导出（或给出等价的公开替代），或由 AutoScape 正式改为新公开面并重新验收。在此之前 T-03 的 V-02/V-03 无法编译执行。（已由下述 UI-143 解除。）
    - **上游兼容计划（已交付归档）**。由 [AutoUI 143「AutoScape 原生消费接口兼容」](../../../../auto-ui/docs/plans/archived/143-autoscape-native-consumer-compat.md) 完成并归档：
      - **可消费交付提交**：`auto-ui` `8f3bf058a53239c99fe181936d27585efe77e96b`（`master`，包含 UI-141 `56815f55` 与 PLAN-143 `34ef5cb9`+`8f3bf058`；规范合同落地于 `auto-ui/docs/specs/runtime/ase-m0-frame-consumption.md`，SHA-256 `7259b2863634f6718af142713da5451ac4a4ce0b34e862637e36a492da40a16a`）。
      - **配套兄弟仓固定修订**：`auto-lang` `6fafd595aba7758e97fe0d5bc1e99728dc8bcb94`（含 `69f5f23ad0`）、`auto-web` `5d974063ba0d44c6052de0432c211595867f9d45`、`auto-down` `ab065c6aa3870c1450cc35fb21b945567784d81d`。
      - **锁文件与接续说明**：已以 017 `d7aa133` 源码零修改验证外部锁定构建（`cargo check --offline --locked --all-targets` 通过，`Cargo.lock` 仅新增 3 个本地 path crate `ace-session-host`/`auto-ace-session`/`auto-ape`，SHA-256 `b40100df605f9b15318df9569b82e190a8a53a59a6c16374555b606a530f322b`），`autoscape_auto_shell`（3/3）、`autoscape_native_gallery`（`p1128_v01` 1/1）、`autoscape_plan012_omnibox_focus_and_select`（2/2）及 UI-141 `plan141_v`（3/3）全绿。017 T-03 可在 `D:/autostack/.wt/scape-017/auto-scape` 按以上修订更新 `upstreams.json`、离线刷新 `Cargo.lock` 并启用 `autoscape_managed_handoff.rs.draft` 恢复正式桌面联验。
    - **T-03 执行（2026-12-03，提交 `b70485e`）**。工作树按 UI-143 接续入口切换：`upstreams.json` 固定 auto-lang `6fafd595`、auto-ui `8f3bf058`、auto-web `5d97406`、auto-down `ab065c6`，`Cargo.lock` 离线最小刷新后 SHA-256 `b40100df605f9b15318df9569b82e190a8a53a59a6c16374555b606a530f322b`（与 143 收据逐字一致，只增 `ace-session-host`/`auto-ace-session`/`auto-ape`）。AutoScape 业务源码零修改。`scripts/setup-upstreams.ps1 -CheckOnly` 通过。debug/test，rustc 1.98.0，app SHA-256 `467ce6a4953e4619257088db62266cee583e3e4e001c1202cfc409404f00c8bd`。
    - 新增 `tests/autoscape_managed_handoff.rs`（SHA-256 `ed131437d1ceff9f945f5ade34660da1740cf90dc5dda6c9295cc26317d6d74f`）：用 AutoUI 正式入口 `resolve_manifest_host_shared_for_app(AutoOS 根, "auto-get", "auto-scape")` 取得宿主投递的三键，再运行真实 `auto-scape.exe` 与真实 `downloads-service.exe`（`D:/autostack/auto-os/apps/auto-get/dist`，`ef826185…`）及真实 `fp-policy.json`。需 `AUTO_OS_ROOT` 与 `ACE_NODE_DESKTOP_PREPARED_RUSTC`。来源站是回环桩，文件 65,536 字节、分块发送。

      | 用例 | 实际断言 | 结果 |
      |---|---|---|
      | `p017_v03_managed_host_delivers_verified_identity_and_auto_scape_hands_off` | 宿主核验通过并投递 `AUTO_GET_DAEMON`/`AUTO_GET_DAEMON_PID`/`AUTOGET_HANDOFF_CRED`；客户端核对监听进程后记录 `seen → accepting → prepared → browser_cancelled → confirmed`，带真实 `task_id`；`POST /api/list` 中该文件恰好一个任务；AutoGet 自行取回文件落到 `Downloads\AutoScape\file.bin`，字节逐一致；来源站看到浏览器的请求在 16 KB 处中止，随后 AutoGet 请求两次 | 通过，6.4–7.9 秒 |
      | `p017_v02_same_interface_listener_is_refused_with_the_vouched_process_elsewhere` | 地址指向同接口（`downloads.fpack/1`）的另一监听者、担保进程另在：记录 `service_identity_mismatch → seen → released(service_identity_mismatch) → finished`，从未显示提示，该监听者收到的请求数为零，浏览器下载完整落盘 | 通过 |
      | `p017_v02_service_gone_after_delivery_keeps_the_browser_download` | 三键投递后停掉受管服务（确认端口无应答）：同样具名拒绝、无提示、无交接，浏览器下载完整落盘，来源站只有浏览器那一次请求；下一用例的正式入口自动把服务重新拉起 | 通过 |

      合计（`cargo test --offline --locked -j 4 --test autoscape_download_handoff --test autoscape_managed_handoff --test autoscape_windows_browser_mvp -- --test-threads=1`）：12/12（81.46 秒）、3/3（19.24 秒）、7/7（58.51 秒），含此前受窗口遮挡波动的 `p008_v03a/b`。日志 `D:/autostack/plan-artifacts/auto-scape/plan-017/t03/final-t03.log`，SHA-256 `83f43d051f54301c9daf6b1530d9dacfe920e8c56eb3c463c9b126c756479db3`。
    - 实施中得到的两条生产事实：
      - 受管服务按策略限定落点作用域。把 `AUTOSCAPE_HANDOFF_DIR` 指到 `Downloads\AutoScape` 之外时，`prepare` 返回 `permission_denied`，浏览器继续下载。受管用例因此使用浏览器默认目录，并在核对后删除落盘文件。
      - 正式入口在服务未运行时会启动它；「服务不可达」的负控只能在投递后制造。
    - 用例草稿自身的三处缺陷已修（不属产品）：桩的接受套接字继承了监听器的非阻塞模式；一行同线程重复加锁造成死锁；脚本按固定 tick 点击早于页面提交。
    - 仍未验：
      - 真实鼠标输入第四次复跑仍不触发下载（`AUTOSCAPE_REAL_INPUT=1`，`t03/real-input-4.log`）。提示窗与页面的点击仍走投递消息。
      - 下载中心界面对该任务的实际显示没有自动化证据；本节只验了任务列表接口。「打开/定位」接口不存在，见 §10。
      - 真实桌面进程（AutoOS `ui-desktop.exe`）投递三键这一步由正式入口函数代跑，没有启动桌面壳本身。
      - 「下载先完成」「未证实取消」「关闭页签」三条竞态只在隔离套件（015 与 T-02）验证过，未对真实服务复跑。
- r1 未完成：T-04 复审产品入口及证据
  - owner_stage: review。依赖 T-03。核真实入口、负控和规范增量。AC-04。
- r1 未完成：T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实际交付范围、版本和规范，收尾专属工作树。AC-05。

## 9. 复审记录

2026-12-03 · stage: merge | key: PLAN-017:r2 | completion_kind: delivered | checkpoints:
- `prepared`: reviewed commits auto-get `8f3e0eda63523682affabd4dcb7dc87aaf6efb6a`, auto-os `e5f00841fa315466468f9711b45ebcb097e93ada`, auto-scape `e470f10997d5cce3d5f26817eca138885a0e1e1c`; `wt-guard.ps1` clean on all three worktrees.
- `landed` (`--ff-only`, linear history, zero merge commits):
  - `auto-get` `main` = `8f3e0eda63523682affabd4dcb7dc87aaf6efb6a` (unchanged fast-forward over `c3ff7e2`).
  - `auto-os` `main` = `8cef8678f04b4647848ecf19033f406edba313ba` (rebased onto `96e1f57`; `git range-diff bcb15f3..e5f0084 96e1f57..8cef867`: `1: e5f0084 = 1: 8cef867`); staged `auto-os/apps/auto-get/dist/downloads-service.exe` SHA-256 `99a2dc7ea0e1581d574b7c737ba90f41cb8d69158be101e16c838ce8620979fd`.
  - `auto-scape` `main` = `8f550a637061f19685aae5d4ebd836e834a76c49` (rebased onto `c72b66c`; `git range-diff adb7370..e470f10 c72b66c..8f550a6`: `1: 2d22eba = 1: daa2d65`, `2: bec1b87 = 2: 28168d2`, `3: e470f10 = 3: 8f550a6`).
- `canonical_verified`: landed spec & lockfile hashes on default branches matched reviewed artifacts byte-for-byte before archive-link update (`browser-download-handoff.md` `5379761f…`, `browser-downloads.md` `ee9d7536…`, `auto-shell.md` `84e82709…`, `Cargo.lock` `b40100df…`, `auto-get/docs/specs/download-center-and-featurepack.md` `6f1c5836…`); archive commit updates the three `../plans/017-…` references to `../plans/archived/017-…`.
- `archived`: `docs/plans/archived/017-download-product-integration.md` committed on `main`; PLAN-018 commit `6276efb9b4085044279ce0dc4cd9aa5daf94c1a2` preserved on branch `codex/plan-018-dev`.
- `cleaned`: fresh `wt-guard.ps1` clean across all three worktrees and group `D:/autostack/.wt/scape-017`; removed worktrees `auto-get`/`auto-os`/`auto-scape`, upstream mirror clones, group directory `D:/autostack/.wt/scape-017`, and merged `codex/plan-017-dev` branches in all three repos (confirmed `codex/plan-018-dev` intact at `6276efb9b4085044279ce0dc4cd9aa5daf94c1a2`); deleted `D:/autostack/plan-artifacts/auto-scape/plan-017/` (98 files, 50,449,657 bytes) and refreshed `D:/autostack/plan-artifacts/.retention/policy.json` at `2026-12-03T05:12:58+08:00` (`holds: []`). Final spec hashes after archive-link normalization: `docs/specs/browser-downloads.md` `65b608919e3edd5c4d99fd2d19a6e8f7bf361e0485d6093584b19213ecaab221`, `docs/specs/browser-download-handoff.md` `5739feb14b36eabf9872e10a4d02f2bf0a35941df2f4b7b54ce74fa41b78ddf6`, `docs/specs/auto-shell.md` updated for PLAN-017/PLAN-019 archived links.

2026-12-03 · stage: review | review_scope: final | reviewer_identity/limitations: independent subagent context (read-only repair re-review round 2; real ui-desktop.exe window launch/focus and physical SendInput clicks remain declared unverified desktop boundaries) | plan_id: PLAN-017 | plan_revision: r2 | outcome: pass | worktree_path: D:/autostack/.wt/scape-017/auto-scape (plus D:/autostack/.wt/scape-017/auto-get, D:/autostack/.wt/scape-017/auto-os) | branch: codex/plan-017-dev | reviewed_commit: auto-scape e470f10997d5cce3d5f26817eca138885a0e1e1c / auto-get 8f3e0eda63523682affabd4dcb7dc87aaf6efb6a / auto-os e5f00841fa315466468f9711b45ebcb097e93ada | base_commit: auto-scape adb7370beae69570a31aea604425f183d2475bbe / auto-get c3ff7e2d1ab3967106159c5e24086f22eb4e358c / auto-os bcb15f3e6c87367310ca09ba543cae270ea55f25 | dependency_revisions: upstreams.json (auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6; Cargo.lock b40100df605f9b15318df9569b82e190a8a53a59a6c16374555b606a530f322b; staged downloads-service.exe 99a2dc7ea0e1581d574b7c737ba90f41cb8d69158be101e16c838ce8620979fd) | spec_inputs: SD-01 browser-download-handoff.md (5379761f65645791d59205755319a6340df02e59d65e2ec1be97e847f2ab17f1) / SD-02 browser-downloads.md (ee9d75364fbd667ad5f7dc5cace142de2562099f4a18a1949df9afa0d8db7d0d) / SD-03 auto-shell.md (84e827093a37fd2c76c992777a51e5c14a982c4f167b71609833a37ac2fc6c45) / auto-get download-center-and-featurepack.md (6f1c58361f1c7339649c24a2ec4146df8343b4e14976f270f97e92bef4adcb2e) | acceptance_results: AC-01 pass, AC-02 pass, AC-03 pass, AC-04 pass, AC-05 pass, AC-06 pass (AC-07 pending merge T-08) | pending_closeout_gates: T-08 merge/archive of auto-get (8f3e0ed), auto-os (e5f0084) and auto-scape (e470f10) into their main branches, folding durable evidence into archived Plan, deleting plan-artifacts/auto-scape/plan-017/, and cleaning up .wt/scape-017/* while preserving codex/plan-018-dev (6276efb) | findings: none blocking (P017-REV-01..04 all closed; non-blocking note: src/downloads.rs:417 step_all_in_order lacks #[cfg(test)] causing a benign dead_code warning while on_tick() runs the identical loop) | evidence: independent session replays (machine idle, 0s wait) auto-get --lib canceling_a_paused_or_queued_task_drops_in_memory_request_headers 1/1 (0.08s, wall 0.346s), auto-get test_service.py RequestHeaderTests 3/3 (0.533s, wall 0.668s, debug exe 2c2a5270…), auto-scape --lib p017_ 13/13 (0.49s) + autoscape_auto_shell p017_v03 1/1 (3.08s, wall 4.905s), autoscape_downloads_view p017_v03_ (5.74s) + p017_v04_ (4.60s) 2/2 (suite 10.42s, wall 11.178s); reused frozen logs frozen-e470f10-downloads.log (47c87a1b…, 7/7 sum 33.35s vs suite 33.62s, all 3.02s–6.20s <=10s), frozen-e470f10.log (704c037a…), frozen-e470f10-browsing.log (136f23d8…), autoget-lib-8f3e0ed.log (2d2e1b6d…), autoget-svc-8f3e0ed.log (1897472d…) | next: merge (set status to reviewed, mark T-07 done, proceed to T-08)

2026-12-03 · stage: work | plan_id: PLAN-017 | plan_revision: r2 | round: 2 (post-review repair) | outcome: execution_done | worktree_path: D:/autostack/.wt/scape-017/auto-scape (plus D:/autostack/.wt/scape-017/auto-get, D:/autostack/.wt/scape-017/auto-os) | branch: codex/plan-017-dev | base_commit: auto-scape adb7370 / auto-get c3ff7e2 / auto-os bcb15f3 | code_commit: auto-scape e470f10997d5cce3d5f26817eca138885a0e1e1c (2d22eba -> bec1b87 -> e470f10) / auto-get 8f3e0eda63523682affabd4dcb7dc87aaf6efb6a (b1f8b7b -> 8f3e0ed) / auto-os e5f00841fa315466468f9711b45ebcb097e93ada | dependency_revisions: upstreams.json (auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6; Cargo.lock b40100df…) | task_ids: T-01–T-06 完成（P017-REV-01..04 全部闭合）；T-07、T-08 待执行 | acceptance_results: AC-01–05 全绿（AutoScape 42/42，新增全部用例完整挂钟时间 0.44s–6.20s <=10s；AutoGet 43/43 + 27/27，发布件 99a2dc7e… 已重新部署） | evidence: §8 T-06 闭合表与日志 frozen-e470f10.log (704c037a…), frozen-e470f10-downloads.log (47c87a1b…), frozen-e470f10-browsing.log (136f23d8…), autoget-lib-8f3e0ed.log (2d2e1b6d…), autoget-svc-8f3e0ed.log (1897472d…) | next_responsible_role: review（独立上下文第二轮终审 T-07）

2026-12-03 · stage: review | review_scope: final | reviewer_identity/limitations: independent subagent context (read-only audit; real ui-desktop.exe launch and physical SendInput remain unverified environment boundaries) | plan_id: PLAN-017 | plan_revision: r2 | outcome: needs_fix | worktree_path: D:/autostack/.wt/scape-017/auto-scape (plus D:/autostack/.wt/scape-017/auto-get, D:/autostack/.wt/scape-017/auto-os) | branch: codex/plan-017-dev | reviewed_commit: auto-scape 004fc4d316d4323ea649436368c5486013c1e875 / auto-get b1f8b7bf867e5bcdd8ae0c91178b38cf3f399bf5 / auto-os e5f00841fa315466468f9711b45ebcb097e93ada | base_commit: auto-scape 221f99f / auto-get c3ff7e2 / auto-os bcb15f3 | dependency_revisions: upstreams.json (auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6; Cargo.lock b40100df605f9b15318df9569b82e190a8a53a59a6c16374555b606a530f322b) | spec_inputs: SD-01 browser-download-handoff.md (5379761f…) / SD-02 browser-downloads.md (ee9d7536…) / SD-03 auto-shell.md (6cb1a4dc…) / auto-get download-center-and-featurepack.md (6f1c5836…) | acceptance_results: AC-01 partial, AC-02 pass, AC-03 partial, AC-04 partial, AC-05 pass, AC-06 fail | pending_closeout_gates: post-repair targeted re-verification of P017-REV-01..04, re-staging auto-os/apps/auto-get/dist/downloads-service.exe, and T-08 merge/archive | findings: P017-REV-01 (Blocker: autoscape_downloads_view::p017_v03_v04 takes >=12.77s across two browser runs and Fixture::run excludes setup/wait_webviews_gone cleanup; p017_v03 inline test lacks logged timing), P017-REV-02 (High: auto-get service.rs::cancel on Paused/Queued/Resolving fails to clear request_headers cookies), P017-REV-03 (Medium: downloads.rs step() remove+push rotates vector during iteration), P017-REV-04 (Medium: browser-downloads.md claims progress bar on all rows while .at inline panel omits it; non-Windows platform stub broken) | evidence: independent runs auto-scape --lib 16/16 (0.43s, wall 2.941s), autoscape_auto_shell p017_v03 1/1 (7.39s, wall 8.806s), auto-get test_service.py 27/27 (22.943s, RequestHeaderTests 0.286s/0.349s/0.294s); reused log frozen-004fc4d.log (0d0d959b…) | next: work (reopen T-04, T-05, T-06; set status to executing and current_step to 3; fix P017-REV-01..04 in the existing worktrees and re-submit for final review)

2026-12-03 · stage: work | plan_id: PLAN-017 | plan_revision: r2 | outcome: execution_done | worktree_path: D:/autostack/.wt/scape-017/auto-scape (plus sibling worktrees D:/autostack/.wt/scape-017/auto-get, D:/autostack/.wt/scape-017/auto-os) | branch: codex/plan-017-dev | base_commit: auto-scape 221f99f / auto-get c3ff7e2 / auto-os bcb15f3 | code_commit: auto-scape 004fc4d316d4323ea649436368c5486013c1e875 (preceded by a2c2b98) / auto-get b1f8b7bf867e5bcdd8ae0c91178b38cf3f399bf5 / auto-os e5f00841fa315466468f9711b45ebcb097e93ada | dependency_revisions: upstreams.json 固定（auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6；Cargo.lock b40100df…） | task_ids: T-01–T-06 完成；T-07、T-08 待执行 | acceptance_results: AC-01–05 经 T-06 冻结提交 004fc4d 实跑通过（40/40，新增每例均 <10s；真实 ui-desktop.exe 启动 AutoGet 窗口与物理鼠标 SendInput 边界已如实声明） | evidence: §8 T-04/T-05/T-06 与日志 D:/autostack/plan-artifacts/auto-scape/plan-017/t06/frozen-004fc4d.log (0d0d959b…) | next_responsible_role: review（独立上下文执行 T-07 复审）

2026-12-03 · stage: new | plan_id: PLAN-017 | plan_revision: r2 | from: executing (r1) | to: executing | outcome: pass | next: work T-03。用户指明产品模型为统一下载体系（同一批任务的两个视图），并决定在本计划内修订、不另立计划。已完成的 r1 工作（身份核验、凭据约束、失败回退、固定依赖）继续有效；r1 的原生确认与结果提示、交接路径与对应验证标为被取代，保留为历史。跨仓改动（AutoGet 提交接口与授权、AutoOS `app://` 规则）的归属待用户确认，见 §10。

2026-12-01 · stage: new · PLAN-017 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。生产联验仍受服务身份接口约束。

2026-12-02 · stage: goal | plan_id: PLAN-017 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-017/auto-scape | commit: 0475f0d | next: work。用户以「按顺序完成计划 017、018、019」授权执行。

2026-12-02 · stage: work | plan_id: PLAN-017 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-017/auto-scape | branch: codex/plan-017-dev | base_commit: 0475f0d | code_commit: f61756f | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01、T-02 完成；T-03、T-04、T-05 未完成 | acceptance_results: AC-01 的原生确认与结果提示经隔离验证（真实输入待桌面可交互）；AC-02 只有隔离负控，正式入口未验；AC-03 未验 | evidence: §8 T-02，日志在 D:/autostack/plan-artifacts/auto-scape/plan-017/ | blockers: 桌面宿主（AutoUI `osconfig_daemon.rs`）投递 `AUTO_GET_DAEMON_PID` 并在投递凭据前核对监听进程，即关闭 OS082-DAEMON-IDENTITY；AutoOS 为 `auto-scape` 主体配置 `fp-policy.json` | next_responsible_role: 用户与 AutoUI/AutoOS 的所有者；上游交付后回到 work 执行 T-03

## 10. 待澄清事项

2026-12-03（r2）：

- 已决定（用户，2026-12-03）：AutoGet 的提交接口与授权、打开另一应用的通道，都并入本计划执行。两者已实施，见 §8 T-03、T-04。
- 服务不可达或身份不符时回退为浏览器原下载：沿用 r1 已验的行为并已实现（V-06、V-07），用户未对此单独表态。
- 已完成（2026-12-03，复审修复冻结提交 `e470f10` / AutoGet `8f3e0ed` / AutoOS `e5f0084`）：
  - 网页页签上的下载快速面板原生浮层（`AutoScapeDownloadsPopupClass`）与 `.at` 内联面板图形进度条均已补齐并在 V-03/V-04 含 520×700 窄窗下验证通过。
  - 空闲机器下整套 V-01–V-07 复跑通过，全部用例自入口至清理结束的完整挂钟耗时 3.02s–6.20s（远低于 10 秒上限）；V-05 经真实命名管道桌面协议验证 `activate\tauto-get` 上行与宿主命令解析。
- 仍保留的外部真机边界：
  - 真实桌面外壳进程（`ui-desktop.exe`）实际启动/聚焦 AutoGet 窗口本身，以及真实物理鼠标 `SendInput` 点击，待可交互桌面会话复核。
  - 三仓的合入顺序：AutoGet（`8f3e0ed`）、AutoOS（`e5f0084`）与 AutoScape（`e470f10`）的分支经 T-07 复审通过后在 T-08 一并 `--ff-only` 合入各自主干并归档。
  - PLAN-018 此前落在本分支的 `6276efb` 已完整保底到独立分支 `codex/plan-018-dev`，不随 PLAN-017 合入。

以下为 r1 的记录，仍然有效的条目保留：

- AutoGet 没有打开或定位下载中心的接口。r2 用 AutoOS 的 `app://` 规则取代「任务深链接」的提法。
- 真实输入未验：本会话桌面不交付鼠标输入。要在可交互桌面上复跑。
- 两个既有用例的问题不属本计划，供其所有者处理：`p001_v03_seven_regions_narrow_shortcuts_and_focus` 的菜单计数自 016 起过期；`revoking_from_settings_reprompts_the_site` 贴近自己的 9.1 秒截止。

r1 用户决定（2026-12-02）：身份绑定留给 AutoUI / AutoOS 两仓负责（受管服务身份与凭据投递），AutoScape 只负责消费接口、身份核验失败后的浏览器下载回退以及正式桌面联验。不跨仓实施，也不由本仓代为关闭 `OS082-DAEMON-IDENTITY`。
