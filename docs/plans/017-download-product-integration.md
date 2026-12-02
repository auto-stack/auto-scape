---
plan_id: PLAN-017
status: executing
feature_name: AutoGet 下载交接的界面与生产验收
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-02
plan_revision: 1
current_step: 2
total_steps: 5
depends_on: [PLAN-015]
supersedes_spec_components: [docs/specs/browser-download-handoff.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

---
plan_id: PLAN-017
status: executing
feature_name: 统一下载视图：点击即开始、工具栏下载入口与快速面板
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-03
plan_revision: 2
current_step: 3
total_steps: 7
depends_on: [PLAN-015]
supersedes_spec_components: [docs/specs/browser-download-handoff.md]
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
- [ ] T-04 以提交取代交接并验证直接开始
  - owner_stage: work。依赖 T-03 与 AutoGet 侧的提交接口、授权到位。
  - `src/download_handoff.rs`：`DownloadStarting` 改为取消浏览器传输并 `submit`，`request_id` 幂等，随任务带上 Cookie、Referer、User-Agent；移除提示窗、结果提示与 `prepare`/`confirm` 路径；保留身份核验、文件名净化、日志。
  - `src/front/app.at`、`src/auto_shell.rs`、`src/browser_shell.rs`：移除 `SyncDownload`、`AnswerDownload` 及对应状态。
  - 新增 `tests/autoscape_downloads_view.rs`：V-01、V-02、V-06、V-07。V-02 的来源站要求登录 Cookie。
  - 命令：`cargo test --offline --locked -j 4 --test autoscape_downloads_view -- --test-threads=1`，预期全部通过且单个不超过 10 秒。
  - 绑定 AC-01。
  - 进展（2026-12-03，未完成）：
    - 上游改动已交付并提交。AutoGet 工作树 `D:/autostack/.wt/scape-017/auto-get`（分支 `codex/plan-017-dev`，提交 `b1f8b7b`，基线 `c3ff7e2`）：`submit` 接受白名单请求头（`cookie`、`referer`、`user-agent`、`accept`、`accept-language`，其他名称返回 `invalid_request` 且不建任务）；服务按 `task_id` 把请求头放在内存里，该任务的每一次请求（单连接、范围探测、各分片、续传）都带上，不写任务库，完成或取消后丢弃，服务重启后续传的任务不带。`tests/test_service.py` 27/27（16.2 秒），新增 `RequestHeaderTests` 3 例。规范写入 `auto-get/docs/specs/download-center-and-featurepack.md`。AutoOS 工作树 `D:/autostack/.wt/scape-017/auto-os`（提交 `e5f0084`）：`fp_provision_downloads_policy.ps1` 给 `auto-scape` 主体 `submit`、`get`、`list`、`pause`、`resume`、`cancel`、`retry`、`receipt`，已重新签发。服务发布件 `auto-os/apps/auto-get/dist/downloads-service.exe` 换成新构建（`b4046e13…`，旧件备份在 `plan-artifacts/auto-scape/plan-017/auto-get/`）。
    - AutoScape 分支提交 `bdcaeb0`（主干已合入，`323523f`）。`src/download_handoff.rs` 改写为 `src/downloads.rs`：`DownloadStarting` 到达即向服务 `submit`（`request_id` 幂等；请求上下文取自 `WebResourceRequested` 里该文档请求的 `Cookie` 与 `Referer`，`User-Agent` 取自页面），服务确认后才取消浏览器传输；服务拒绝或不可达时浏览器照常下载并具名记入 `downloads.jsonl`；提示窗、结果提示、`prepare`/`confirm` 状态机与启动时的交接恢复全部移除。任务列表按需读取（面板打开每秒、有任务在跑每两秒），每页 200 条并读完全部分页，否则历史任务超过一页后最新任务会被挤掉。新增 `src/app_link.rs`：「在 AutoGet 中查看」把 `activate\t<id>` 交桌面总线，仅桌面模式可用，应用标识只接受小写字母、数字与连字符。
    - 验证结果（`tests/autoscape_downloads_view.rs`，对真实服务与真实策略，`t04/` 下的日志）：
      - 机器空闲时（`run-16.log`）：V-01 直接开始 7.26 秒、V-02 带 Cookie 7.58 秒、V-07 同接口错误监听者 8.86 秒、V-06 投递后服务不可达 8.16 秒，4/4 通过。V-02 证明受 Cookie 保护的文件由服务自己取回，来源站看到的每一次请求都带着 Cookie。
      - 随后机器进入高负载（CPU 96%、磁盘时间 120% 以上，来自资源管理器与系统管理类进程），同一个最小启动从 7 秒变为 22 秒，个别运行超过 100 秒（`run-19.log` 至 `run-27.log`）。这些轮次里失败全部是时限，没有功能断言失败。**计时结论只能在机器空闲时复核。**
      - V-03/V-04：`run-27.log` 里第一段完整跑通——面板打开、对刚发起的下载点暂停、面板该行为 `paused`、服务确认同一任务为暂停——只败在时限（21.8 秒）。第二段（经服务恢复后面板显示完成）尚未在修好证据缓存之后重跑成功，未验。
      - V-05 打开 AutoGet：只有单元测试（`app_link` 1 例）。没有在真实桌面上验证 `activate` 记录被宿主执行，未验。
    - 过程中发现并修掉的问题（都在本仓新代码里）：每个界面节拍都核对一次监听进程，系统调用拖慢整个界面；下载前端只在第一个网页页签创建时才初始化，没有网页就没有任务列表；列表只读第一页；脚本的控制步骤没有任务时被丢弃；一个提前的「无操作」分支吞掉了控制步骤。
    - 未完成：V-03/V-04 第二段；V-05 对真实桌面；机器空闲时整套复跑并记录每例耗时。
- [ ] T-05 工具栏图标、快速面板、任务同步与打开 AutoGet
  - owner_stage: work。依赖 T-04 与 T-03 的结论。
  - `src/front/app.at`：工具栏下载按钮、下拉面板、`SyncDownloads` 一类消息与暂停/继续/取消的 `Download*` 消息。`src/front/types.at`：任务记录类型。
  - `src/browser_shell.rs`、`src/auto_shell.rs`：任务列表状态、读取节流、操作转发、「在 AutoGet 中查看」的 `app://` 地址。
  - `src/webview_probe.rs`：脚本动作 `downloads:open`、`downloads:toggle`、`downloads:wait`，证据键 `downloads_panel`。
  - 扩展 `tests/autoscape_downloads_view.rs`（V-03、V-04、V-05）与 `tests/autoscape_auto_shell.rs`（按钮计数）。
  - 绑定 AC-02、AC-03、AC-04、AC-05。
  - 进展（2026-12-03，未完成）：
    - 已写（`bdcaeb0`）。`src/front/app.at`：菜单按钮左侧的下载按钮，有任务进行中或面板打开时为 `bg-accent text-primary`，否则普通颜色，没有任务且没有错误时隐藏；按钮下方的下拉面板（最新 5 行：文件名、状态与进度、暂停/继续/取消）与「在 AutoGet 中查看」。消息 `ToggleDownloadsPanel`、`DownloadControl`、`OpenDownloadCenter`、`SyncDownloads`、`ClearDownloadTasks`、`PushDownloadTask`；类型 `DownloadTask`。`src/browser_shell.rs`、`src/auto_shell.rs`：面板状态同步、控制转发、脚本步骤 `dlpanel:open|close`、`dlctl:<行>|last:pause|resume|cancel`、`dlstate:<状态>`、`dlcenter`、`dlwait:<步骤>`，证据键 `downloads`。
    - **尚未做，且是可用性缺口**：网页页签上，`.at` 的下拉面板会被网页窗口遮住（子窗口空域，见 `plan_005_interface_handoff.menu_overlay_limitation`）。窗口菜单与站点权限提示为此各有一个画在网页之上的原生浮层。下载面板在网页页签上现在看不到，必须补同样的原生浮层（T-05 剩余的主要工作）。
    - 按钮着色只在 `.at` 里实现，没有自动化证据证明颜色确实随任务状态变化（需要渲染快照）。
    - `tests/autoscape_auto_shell.rs`：9/10。`p001_v06_auto_os_desktop_protocol_launch` 在 6 秒内没等到客户端接入桌面；同一轮里最小启动也要 22 秒，与机器负载一致，但没有在空闲机器上复核，不能排除本分支的回归。
- [ ] T-06 正式桌面联验
  - owner_stage: work。依赖 T-05。经正式解析入口对真实服务运行 V-01–V-07，记录真实命令、版本、逐项结果与适用范围。
  - 绑定 AC-01–05。
- [ ] T-07 复审
  - owner_stage: review。独立上下文核对冻结实现、真实服务结果与规范增量。绑定 AC-06。
- [ ] T-08 落地并归档
  - owner_stage: merge。归档实际交付范围、版本和规范，收尾专属工作树。绑定 AC-07。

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
    - **上游兼容计划（已交付归档）**。由 [AutoUI 143「AutoScape 原生消费接口兼容」](../../../auto-ui/docs/plans/archived/143-autoscape-native-consumer-compat.md) 完成并归档：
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

2026-12-03 · stage: new | plan_id: PLAN-017 | plan_revision: r2 | from: executing (r1) | to: executing | outcome: pass | next: work T-03。用户指明产品模型为统一下载体系（同一批任务的两个视图），并决定在本计划内修订、不另立计划。已完成的 r1 工作（身份核验、凭据约束、失败回退、固定依赖）继续有效；r1 的原生确认与结果提示、交接路径与对应验证标为被取代，保留为历史。跨仓改动（AutoGet 提交接口与授权、AutoOS `app://` 规则）的归属待用户确认，见 §10。

2026-12-01 · stage: new · PLAN-017 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。生产联验仍受服务身份接口约束。

2026-12-02 · stage: goal | plan_id: PLAN-017 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-017/auto-scape | commit: 0475f0d | next: work。用户以「按顺序完成计划 017、018、019」授权执行。

2026-12-02 · stage: work | plan_id: PLAN-017 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-017/auto-scape | branch: codex/plan-017-dev | base_commit: 0475f0d | code_commit: f61756f | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01、T-02 完成；T-03、T-04、T-05 未完成 | acceptance_results: AC-01 的原生确认与结果提示经隔离验证（真实输入待桌面可交互）；AC-02 只有隔离负控，正式入口未验；AC-03 未验 | evidence: §8 T-02，日志在 D:/autostack/plan-artifacts/auto-scape/plan-017/ | blockers: 桌面宿主（AutoUI `osconfig_daemon.rs`）投递 `AUTO_GET_DAEMON_PID` 并在投递凭据前核对监听进程，即关闭 OS082-DAEMON-IDENTITY；AutoOS 为 `auto-scape` 主体配置 `fp-policy.json` | next_responsible_role: 用户与 AutoUI/AutoOS 的所有者；上游交付后回到 work 执行 T-03

## 10. 待澄清事项

2026-12-03（r2）：

- 已决定（用户，2026-12-03）：AutoGet 的提交接口与授权、打开另一应用的通道，都并入本计划执行。两者已实施，见 §8 T-03、T-04。
- 服务不可达或身份不符时回退为浏览器原下载：沿用 r1 已验的行为并已实现（V-06、V-07），用户未对此单独表态。
- 仍未验或未定：
  - 计时。机器空闲时整套复跑并记录每例耗时（见 T-04 进展）。
  - V-05 对真实桌面：「在 AutoGet 中查看」发出 `activate` 记录之后，桌面是否聚焦或启动 AutoGet。
  - 网页页签上的面板可见性（见 T-05 进展）。
  - 三仓的合入顺序：AutoGet 与 AutoOS 的提交在各自的工作树分支上，尚未合入各自主干；AutoScape 的 T-08 归档时一并处理。

以下为 r1 的记录，仍然有效的条目保留：

- AutoGet 没有打开或定位下载中心的接口。r2 用 AutoOS 的 `app://` 规则取代「任务深链接」的提法。
- 真实输入未验：本会话桌面不交付鼠标输入。要在可交互桌面上复跑。
- 两个既有用例的问题不属本计划，供其所有者处理：`p001_v03_seven_regions_narrow_shortcuts_and_focus` 的菜单计数自 016 起过期；`revoking_from_settings_reprompts_the_site` 贴近自己的 9.1 秒截止。

r1 用户决定（2026-12-02）：身份绑定留给 AutoUI / AutoOS 两仓负责（受管服务身份与凭据投递），AutoScape 只负责消费接口、身份核验失败后的浏览器下载回退以及正式桌面联验。不跨仓实施，也不由本仓代为关闭 `OS082-DAEMON-IDENTITY`。
