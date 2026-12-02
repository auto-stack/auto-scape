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

# [PLAN-017] AutoGet 下载交接的界面与生产验收

## 0. 变更摘要

见 [ASE 日用浏览与并行依赖](../design/strategy/ase-m0-delivery-roadmap.md#45-windows-日用浏览与并行依赖)。本计划是独立的 Windows 产品交付切片。

## 1. 目标

将 015 的系统消息框替换为 AutoScape 原生下载确认与结果提示。继续消费 AutoGet `downloads.fpack/1` 和 `autoscape.handoff/1`。生产接入后验证实际托管、服务身份、唯一任务和浏览器继续下载路径。

## 2. 架构方案

Auto 壳显示候选和选择，既有 `src/download_handoff.rs` 保有事件、任务状态、交接日志和异步交接顺序。AutoGet 下载中心及其 FeaturePack 仍负责队列与控制。AutoOS/AutoUI 管理按 App 授权、可信服务实例和生产投递。

## 3. 技术栈

AutoScape 默认 Auto 外壳、现用 Windows 宿主与 WebView2。实施拟用 `D:/autostack/.wt/scape-017/auto-scape`、`codex/plan-017-dev`，材料位于 `D:/autostack/plan-artifacts/auto-scape/plan-017/`。固定依赖按 `upstreams.json` 实际版本记录。

## 4. 需求分析与背景调查

用户授权规划后续方案，本轮只更新文档。开始实施时按实际接入版本确认依赖。

基线 `130b327`。[AutoScape 015](archived/015-browser-download-handoff.md)、[GET-007](../../../auto-get/docs/plans/archived/007-browser-download-handoff.md)、[OS-083](../../../auto-os/docs/plans/archived/083-autoscape-autosget-handoff-consumer.md) 已归档，已验候选、决定、部分真实点击与回退。GET-007 的终态记录确认服务身份门仍开放，见 [OS082-DAEMON-IDENTITY](../../../auto-os/docs/plans/DEBTS.md#os-082-下载服务身份核验open)。`pac.at` 已声明 `daemon: "auto-get"`。当前 `MessageBoxW`、本地日志、`DownloadStarting` 接线与测试位于 `src/download_handoff.rs`、`tests/autoscape_download_handoff.rs`。

## 5. 详细设计

- T-01/02 可先用隔离测试身份、受控 AutoGet 或已审测试替身验证界面。原生提示显示文件名、来源、已知大小、交给 AutoGet 或继续浏览器下载。网页 HWND 上及窄窗真点可见。沿用已验交接顺序、截止与幂等规则，提示关闭、页签退出、超时均走同一状态机。
- 下载列表、任务控制和结果以 AutoGet 为权威。浏览器提示可引导到下载中心，稳定定位接缝先由 T-01 核正式接口；采用存在的支持范围并记录需独立立项的嵌入 FeaturePack 或任务深链接差额。
- 正式生产开关必须等待 AutoOS/AutoUI 提供已验证的下载服务身份绑定。客户端在可识别被托管服务身份后才使用受管凭据。服务缺失或身份不匹配时走浏览器原下载，并具名记录。不用本地地址或 health protocol 版本单独代表服务身份。正式桌面启动须绑定受管服务、消费 app ID、用户配置和固定各仓版本。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 验收 |
|---|---|---|---|---|
| SD-01 | modify | `docs/specs/browser-download-handoff.md` | 记录 Auto 原生确认、产品事件收口，以及经验证的生产启用和失败回退条件。 | AC-01–04 |

## 6. 测试设计

下列验证尚未执行。拟复用 `cargo test --offline --locked -j 4 --test autoscape_download_handoff --test autoscape_windows_browser_mvp -- --test-threads=1`。正式桌面联验的注册、启动与受管配置由 T-01 在实际 AutoOS/AutoUI 文件和发布件上钉定，测试替身结果只用于 T-02。 记录真实命令、版本、逐项结果与适用范围。

| 用例 | 验收 / 所有者 | 区分性验证 |
|---|---|---|
| V-01 | AC-01 · T-02 | 真网页点 GET 下载，验证真窗确认、继续、超时和关页；覆盖窄窗和原生提示遮挡。记录每个候选的终态及落盘结果，回归 015 原有取消/确认顺序。 |
| V-02 | AC-02 · T-03 | 通过交付后的 AutoOS 正式入口验证可信服务正控、同接口错误监听者与服务不可达负控。失败时与受管凭据相关的请求数为零，浏览器原下载仍可完成。 |
| V-03 | AC-03 · T-03 | 正式桌面验真实点击接受、受管来源唯一 task_id、AutoGet 下载中心实际显示/定位及最终文件校验。复跑下载先完成、未证实取消和关闭页签，必要时复核真实重启恢复。 |

## 7. 验收标准

- AC-01 · work。AutoScape 原生确认及结果提示通过 V-01，现有交接契约和文件落点可观察。
- AC-02 · work。只向可验证的受管 AutoGet 服务使用凭据；真实负控明确回退。此验收随上游身份接口关闭。
- AC-03 · work。正式桌面生产入口通过 V-03，证据涵盖一个候选、一个任务及真实下载中心。
- AC-04 · review。核对冻结实现、产物与实际结果，确认 SD-01 只陈述已验能力。
- AC-05 · merge。归档经审交付、规范和验证范围，登记可消费版本及遗留边界。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核托管身份与提示接口
  - owner_stage: work。读 015、GET-007、OS-083、身份债务及实际接口。圈定可独立验证的 Auto 层和生产联验入口。AC-01–03。
  - 证据（2026-12-02，只读核对源码与文档）：
    - 服务身份。桌面宿主投递凭据前只做健康探测：`auto-ui/crates/auto-ui-runtime/src/ui/osconfig_daemon.rs` 的 `probe_health` 比对 `interface` 字符串，健康即经 `host_backend_env_for_consumer` 注入 `AUTO_GET_DAEMON` 与凭据；`daemon_instance.rs::verify_owner` 的标记文件不参与身份判定。同接口版本的其他监听者会收到凭据。auto-os、auto-ui、auto-get 的现行与归档计划都没有认领 `OS082-DAEMON-IDENTITY`，该债务仍开放。
    - 交接合同。`auto-get/src/http_api.rs` 的路由与 `service.rs` 的 `HandoffView`：`prepare` 需 `interface_version`、`cred`、`handoff_id`、`url`、`target`，可选 `known_size`；凭据按请求读策略文件核验；`confirm` 后视图带 `task`（含 `task_id` 与 `managed_target`）。错误码 `404 handoff_not_found`、`409 handoff_conflict/expired/abandoned` 等。
    - 下载中心入口。`http_api.rs` 路由表是完整列表，没有打开、定位或深链接接口；`pac.at` 只声明应用本身，任务列表是 `POST /api/list`。按计划采用现有支持范围：结果提示不提供跳转，差额记入 §10。
    - 托管入口。`D:/autostack/auto-os/apps.manifest` 的 `auto-get` 条目给出 `host.consumer_credentials["auto-scape"]`；`pac.at` 的 `daemon: "auto-get"` 触发 `ensure_daemon_if_declared`。本机 `%APPDATA%/auto-get/data/fp-policy.json` 尚不存在。
    - 决定。Auto 层沿用 016 的自有浮层接缝（叠在网页 HWND 上的 owned popup），宿主持有候选与结果并校验回答，进入 015 的同一状态机。客户端身份合同定为：宿主投递 `AUTO_GET_DAEMON_PID`（它担保的服务进程号），客户端每次带凭据发请求前按系统 TCP 表核对回环端口的监听进程。
- [x] T-02 实现下载交互并在隔离环境验证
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
- [ ] T-03 消费受管身份并运行正式桌面联验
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
- [ ] T-04 复审产品入口及证据
  - owner_stage: review。依赖 T-03。核真实入口、负控和规范增量。AC-04。
- [ ] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实际交付范围、版本和规范，收尾专属工作树。AC-05。

## 9. 复审记录

2026-12-01 · stage: new · PLAN-017 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。生产联验仍受服务身份接口约束。

2026-12-02 · stage: goal | plan_id: PLAN-017 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-017/auto-scape | commit: 0475f0d | next: work。用户以「按顺序完成计划 017、018、019」授权执行。

2026-12-02 · stage: work | plan_id: PLAN-017 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-017/auto-scape | branch: codex/plan-017-dev | base_commit: 0475f0d | code_commit: f61756f | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01、T-02 完成；T-03、T-04、T-05 未完成 | acceptance_results: AC-01 的原生确认与结果提示经隔离验证（真实输入待桌面可交互）；AC-02 只有隔离负控，正式入口未验；AC-03 未验 | evidence: §8 T-02，日志在 D:/autostack/plan-artifacts/auto-scape/plan-017/ | blockers: 桌面宿主（AutoUI `osconfig_daemon.rs`）投递 `AUTO_GET_DAEMON_PID` 并在投递凭据前核对监听进程，即关闭 OS082-DAEMON-IDENTITY；AutoOS 为 `auto-scape` 主体配置 `fp-policy.json` | next_responsible_role: 用户与 AutoUI/AutoOS 的所有者；上游交付后回到 work 执行 T-03

## 10. 待澄清事项

T-01、T-02 可先行。T-03 等服务身份绑定证据及正式组合产物。由于 015/GET-007 已归档，本计划保留其原记录，用新证据补齐真实桌面验收与残余分支。

2026-12-02：

- 2026-12-02 用户决定：`OS082-DAEMON-IDENTITY` 由 AutoUI 与 AutoOS 各自交付，017 先不跨仓实施。桌面宿主按正式接口在凭据投递前核验受管下载服务进程，并交付可消费的进程身份及按 App 授权。等接口交付后由 AutoScape 实施 T-03 的正式桌面联验。缺少已核验身份时继续走浏览器下载。
- AutoGet 没有打开或定位下载中心的接口。结果提示里跳转到下载中心或具体任务需要 AutoGet 独立立项（任务深链接，或可嵌入的 FeaturePack）。
- 真实输入未验：本会话桌面不交付鼠标输入。V-01 的「真网页点 GET 下载」要在可交互桌面上以 `AUTOSCAPE_REAL_INPUT=1` 复跑。
- 两个既有用例的问题不属本计划，供其所有者处理：`p001_v03_seven_regions_narrow_shortcuts_and_focus` 的菜单计数自 016 起过期；`revoking_from_settings_reprompts_the_site` 贴近自己的 9.1 秒截止。

2026-12-02 · 用户决定：身份绑定留给 AutoUI / AutoOS 两仓负责（受管服务身份与凭据投递），AutoScape 只负责消费接口、身份核验失败后的浏览器下载回退以及正式桌面联验。本计划停在 T-01、T-02 的交付范围，T-03 及之后的复审、合入、归档待上游交付后在独立轮次继续；不跨仓实施，也不由本仓代为关闭 `OS082-DAEMON-IDENTITY`。
