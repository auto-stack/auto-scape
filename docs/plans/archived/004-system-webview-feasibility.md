---
plan_id: PLAN-004
status: archived
feature_name: Windows 系统 WebView 浏览页签可行性
author: [Codex]
created_at: 2026-11-26
updated_at: 2026-11-27
plan_revision: 1
current_step: 4
total_steps: 4
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-004] Windows 系统 WebView 浏览页签可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

在 AutoScape 默认 Auto 外壳的 Windows 独立窗口中，用 WebView2 Evergreen 打开普通 HTTP/HTTPS 网页。验证最小页签和导航接线，输出给 005 的窗口与输入要求。

## 2. 架构方案

`.at` 继续定义浏览器工具栏及动作。Windows 宿主适配器持有 WebView 和 profile，地址栏、标题、历史与状态经现有宿主投影回 Auto。网页渲染、脚本、站点 Cookie 由 WebView 处理。网页进入前关闭宿主对象和原生消息桥，站点发起的自定义 scheme 不能直接激活 ASE 会话。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-004/auto-scape` 和 `codex/plan-004-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-004/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。2026-11-26 `/goal 完成计划004` 授予端到端交付授权（工作树实施、复审、边界修复、规范确认、合并与归档）。

AutoScape `28a4d49`，固定依赖见 `upstreams.json`。`src/main.rs` 有独立与 desktop 两个入口，`src/auto_shell.rs::project_auto_view` 与 `render_outlet_content` 处理当前 Auto 页签视图，`src/browser_shell.rs::resolve_address` 当前把 HTTPS 交给 PLAN-1119 的只读 Provider。003 已归档。004 探针先用受控入口接入网页，正式替换 HTTPS 路由由 006 一起决定迁移合同。004 可先开工。

## 5. 详细设计

- Windows 首验用 [WebView2 Evergreen](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)。比较现有窗口句柄直连与 WRY 子视图能否满足边界、焦点和回调需求，选一个最小接法。探针不改默认启动路径。测试使用隔离的 profile 和可控制的 HTTP/HTTPS 页面，不绕过证书失败。纯本地页签打开时不创建 WebView。
- 最小网页页签支持真实链接点击、重定向、标题回流、后退前进、刷新/停止与关闭。网页段的历史由 WebView 管，外壳持有跨产品类型的历史段和当前页签。首验一个 Web 历史段与本地页签，完整多段历史、重启恢复、下载和站点权限另定产品计划。
- WebView 的可见性、尺寸、DPI、键鼠和 IME 由适配器消费。用窗口内菜单覆盖网页的对照记录子视图的层级限制，连同页签句柄、可见区域、焦点移交和关闭证据交 005。
- 导航回调按页签、导航代次采纳。Web Runtime 缺失只让网页打开失败，本地 Gallery 仍可用。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-02 | 真实独立窗口先开 Gallery，再分别打开受控 HTTP/HTTPS。网页可滚动、完成真实表单/中文输入，重定向后地址栏显示最终地址，HTTP 有不安全标识。记录纯 Gallery 与首个网页打开前后的进程和初始化阶段。 |
| V-02 | AC-02 · T-02 | 网页内部打开第二页，后退/前进观察内容与按钮状态；切到本地页签再切回。`Ctrl+L` 聚焦 Auto 地址栏，网页可取回焦点。关闭加载中的网页，迟到回调不改活动页签。 |
| V-03 | AC-02 · T-02 | 坏证书、缺 WebView 运行时、网页发起 `app://`/`add://` 分别验证独立失败分支，均无法启动宿主应用；Gallery 仍能打开。记录缩放、叠菜单、关闭前后的真窗和资源结果。 |

## 7. 验收标准

- AC-01 · work。在既有独立窗口路径见证真实 HTTP 与 HTTPS 内容，原生页签区仍由 Auto 外壳驱动，本地 Gallery 启动不用 WebView。
- AC-02 · work。观察真实历史回调、输入、切页和关页，记录导航失败及跨边界调用的具名拒绝，并给出 005/006 消费的表面、回调与释放接口清单。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。005 取得可复用的 WebView 生命周期与窗口状态记录。006 取得普通 HTTPS 的响应元数据、取消或转交可行性结论。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核独立窗口与 WebView2 环境
  - owner_stage: work。读 `src/main.rs`、`src/auto_shell.rs`，确认句柄、线程、运行时和视口接缝，固定测试页与执行入口。AC-01、AC-02。
  - 证据：主仓与依赖冻结版本 `auto-scape cc7c180` / `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86ac`；工作树 `D:/autostack/.wt/scape-004/auto-scape`（分支 `codex/plan-004-dev`，提交 `0d83d3d6`）。选用直连 `webview2-com = "0.39.1"` + `windows = "0.62"` + `windows-core = "0.62"`（未选 `wry`，因需要直接访问 `SetAreHostObjectsAllowed`、`SetIsWebMessageEnabled`、`SetIsBuiltInErrorPageEnabled`、`ICoreWebView2_2::add_WebResourceResponseReceived`、`WebErrorStatus`、`browser_executable_folder` 与 `CanGoBack`/`CanGoForward`/`Stop`）。本机 WebView2 Evergreen 运行时实测版本 `158.0.4370.33`。独立窗 `run_app_with_title::<AutoscapeAutoWindow>(Some("AutoScape"))` 在 Win32 STA UI 线程持有 `AutoScape` HWND（`EnumWindows` 按 PID + 可见性 + 标题 `"AutoScape"` 解析），`ShellTick` 在释放内部 `RefCell` 借用后执行非阻塞异步 COM 与 `SetBounds`/`SetIsVisible` 同步，避免 `GotFocus`/`LostFocus` 同步重入；默认启动路径不开启探针，由 `--webview-probe`、`--webview-profile`、`--webview-runtime-dir`、`--webview-spki-pin` 显式门控。
- [x] T-02 运行独立窗最小探针
  - owner_stage: work。用隔离 fixture 跑 V-01–03，并按实测说明独立窗可行性及叠菜单限制。AC-01、AC-02。
  - 证据：在 `tests/autoscape_webview_probe.rs` 用隔离 `--config-home`、`--webview-profile` 与本地回环 HTTP/HTTPS（`rcgen` + `rustls`）执行 5 个真实独立窗口用例，5/5 通过且每例均 `<= 10.000s`；默认外壳回归 `autoscape_auto_shell` 10/10 通过（含默认独立窗、Todo 持久化与 AutoOS 桌面协议）。
  - V-01 实测：`p004_v01a_pure_gallery_no_webview`（2.978s）验证纯 Gallery + Counter 零 WebView2 创建（`webview_created: false`/`null`）；`p004_v01b_http_redirect_cjk_and_https`（3.331s）验证 HTTP `302 /redirect -> /page1` 提交最终地址、`status_line` 含 `不安全` 标识、`init_ms=3`、进程快照 `after_env_ready(0) -> after_controller_ready(1, pid 650276) -> after_close_all(0)`、`scrollY > 0`、中文表单 `"中文测试"` 往返、以及 SPKI pin HTTPS `/secure` 正常加载（无 `不安全`）并在 `WebResourceResponseReceived` 采到 `status_code=200`、`Content-Type: text/html; charset=utf-8`、`Vary: Accept`；COM 回读确认 `host_objects_allowed: false`、`web_message_enabled: false`、`hostObjectKeysCount: 0`。
  - V-02 实测：`p004_v02_history_tab_switch_focus_and_close_loading`（3.914s）验证页内点击 `<a id="next-link" href="/page2">`、`HistoryChanged` 回调驱动 `can_go_back`/`can_go_forward` 与后退/前进、WebView2 `refresh`（`mode Refresh` -> `webview-commit`）与 `/slow` 加载中 `stop`、HTTP 页签 `status_line` 含 `"不安全"` 标识、切到本地 Gallery 新页签再切回、`focusaddr`（`host_hwnd_focused: true`）与 `focusweb`（`MoveFocus` `ok: true`）焦点往返、以及 `/slow` 加载中关闭页签后活动页仍保留 `/page2` 且 `closed_cleanly: true`。
  - V-03 实测：`p004_v03a_bad_cert_schemes_resize_and_menu_overlay`（3.613s）验证未授信证书被 WebView2 拒绝（`CERTIFICATE_IS_INVALID`, `web_error_status: 5`，`status_line` 呈现故障且已提交 `/page1` 不变，`SetIsBuiltInErrorPageEnabled(false)` + `SourceChanged` 门控）、网页内触发 `app://auto.demo.counter/` 与 `add://127.0.0.1/doc` 在 `NavigationStarting` 中被 `SetCancel(true)` 拦截且 `session_host` 保持 `live=[]`/`closed=[]`、窗口缩放到 `960x640` 更新物理像素 `RECT`（`[0,306,2560,1548] -> [0,306,1894,1157]`，DPI `2.0`）、展开三点菜单时测得菜单 `[743..935, 89..369]` DIP 与 WebView 区域 `[0..947, 153..578.5]` DIP 重叠（`overlaps: true`），确认子 HWND airspace 会遮挡父窗体 wgpu 渲染的 `z-50` 浮层；`p004_v03b_missing_runtime_keeps_gallery_usable`（3.349s）验证缺失运行时具名失败（`runtime_missing`）后仍可正常打开并操作 Counter。
  - 给 005/006 消费的接口清单：① 005（桌面合成）：当前独立窗使用 Win32 子 HWND（`Chrome_WidgetWin_0`）+ STA UI 线程、`SetBounds(RECT)`、`SetIsVisible(bool)`、`MoveFocus`/`SetFocus`/`AcceleratorKeyPressed`、`Controller::Close()`，存在子 HWND airspace 遮挡父画布浮层限制，AutoOS 同窗合成需改用弹出 HWND 菜单/裁剪或离屏/DirectComposition 表面接缝；② 006（ADD 与 HTTPS 内容路由）：`ICoreWebView2_2::add_WebResourceResponseReceived` 可获取 `Request.Uri`、`Response.StatusCode` 与 `Content-Type`/`Vary` 头并配合 `ICoreWebView2WebResourceResponseView::GetContent` 异步读取正文，`ICoreWebView2::add_NavigationStarting(SetCancel)` + `Stop()` 可完成取消与转交。
- [x] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
  - 证据：按冻结提交 `f03d34c359bbbe2f4f69e36c513bd857ddfa838a`（分支 `codex/plan-004-dev`）复核：① F-01 闭环确认（`tests/autoscape_webview_probe.rs` 已断言 HTTP `status_line` 含 `"不安全"`、WebView2 `refresh`/`stop` 与坏证书 `CERTIFICATE_IS_INVALID`）；② `autoscape_webview_probe` 5/5 通过（测试执行 `17.55s`、总墙钟 `18.798s`，5 例单耗 `3.190s`/`3.403s`/`3.914s`/`3.613s`/`3.349s`，均 `<= 10.000s`）；③ `autoscape_auto_shell` 10/10 通过（执行 `42.09s`、总墙钟 `42.861s`，自 `0d83d3d6` 复用，因 `0d83d3d6..f03d34c3` 仅修改 `tests/autoscape_webview_probe.rs`、`src/*` 未变）；④ 规范增量核对：`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）未改动，符合“无产品规范增量”批准结论；⑤ 边界说明：能力由独立窗口 DOM/Win32 自动化回环探针在同会话中验证，人工肉眼指针/键盘物理交互属于自动化测试框架之外的残余人工观察项，已记录子 HWND airspace 遮挡浮层限制供 PLAN-005 消化。
- [x] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。
  - 证据：`f03d34c359bbbe2f4f69e36c513bd857ddfa838a` 已通过 `wt-guard.ps1` 检查并 `git merge --ff-only codex/plan-004-dev` 合入本地 `main`；`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）核验无未批准偏差；主检出经 `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` 锁定构建（总 `167.383s` / cargo `1m 50s`，`target/auto-os/f03d34c359bb`，`target/debug/auto-scape.exe` SHA-256 `789c2aded7c7e0126d72c74c3d19b38c24ab538365f0d8ab86dc775b9845f49c`）；落地 smoke `--script 2:newtab --min-frames 8 --exit-on-script`（`4.014s`，exit 0，`shell_kind: auto`、`tabs: 2`、`webview_probe: null`、`shutdown.done: true`、`errors: []`）与 `p004_v01a_pure_gallery_no_webview`（`3.823s` 执行 / `6.352s` 总耗时，exit 0）均通过；归档于 `docs/plans/archived/004-system-webview-feasibility.md`，005/006 交接表面与限制见 §8 T-02。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-004 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

2026-11-27 · stage: work · PLAN-004 r1 · outcome: pass · worktree `D:/autostack/.wt/scape-004/auto-scape` · branch `codex/plan-004-dev` · base_commit `cc7c180` · code_commit `0d83d3d6d8b43dce6ae81cb51341d06cf1289917` · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86a` · tasks T-01..T-02 · next: review。

- AC-01/AC-02 work 结果：在既有独立窗口默认 `.at` 外壳路径中完成 WebView2 Evergreen `158.0.4370.33` 最小探针与隔离测试验证（V-01/V-02/V-03 5/5 通过），纯 Gallery 零创建，HTTP/HTTPS/重定向/中文表单/历史/切页/聚焦/关页、坏证书/缺运行时/非法 scheme 拦截及 005/006 消费接口清单均已落账；`auto-scape` 新增代码零编译警告。
- 测试执行计时表（本会话实测，dev/debug profile，Windows x64）：

| 测试模块 / 实际范围 | 结果（通过/失败/跳过） | 准备/构建 | 发现 | 执行 | 清理 | 总墙钟耗时 |
|---|---|---|---|---|---|---|
| `cargo build --offline --locked -j 4` | exit 0（0 errors，new warnings 0） | 11.616s（增量；首构建 165.427s） | — | — | — | 11.616s |
| `cargo test --offline --locked -j 4 --test autoscape_webview_probe -- --test-threads=1 --nocapture` | 5 passed, 0 failed, 0 ignored | 1.25s（test 编译） | — | 16.52s | 含在各例退出内 | 17.856s |
| `.\target\debug\auto-scape.exe --prep-only` + `ACE_NODE_DESKTOP_PREPARED_RUSTC="rustc 1.98.0 (88d9e12ae 2026-08-18)" AUTO_UI_ASE_M0_E2E=1 cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` | 10 passed, 0 failed, 0 ignored | 0.270s（ui980 prep）+ 0.68s（test 检查） | — | 42.09s | 含在各例退出内 | 42.861s |

- 新增测试用例计时表（均满足 `<= 10.000s`）：

| 新用例 ID | 验证行为与判定准则 | Profile | 实测耗时 | 结果 / `<=10s` 门禁 |
|---|---|---|---|---|
| `p004_v01a_pure_gallery_no_webview` | 纯 Gallery/Counter 启动不创建 WebView2 实例/进程 | dev/debug | 2.978s | Pass (`<=10s`) |
| `p004_v01b_http_redirect_cjk_and_https` | HTTP 302 重定向最终 URL、`不安全` 标识、滚动与中文表单、SPKI pin HTTPS 响应头元数据与安全开关回读 | dev/debug | 3.331s | Pass (`<=10s`) |
| `p004_v02_history_tab_switch_focus_and_close_loading` | 页内链接跳转、WebView2 `HistoryChanged` 后退/前进、切页隐藏/恢复、`Ctrl+L` 与 `MoveFocus` 焦点往返、加载中关页不污染活动页 | dev/debug | 3.517s | Pass (`<=10s`) |
| `p004_v03a_bad_cert_schemes_resize_and_menu_overlay` | 未授信证书拒绝且原页保留、`app://`/`add://` 在 `NavigationStarting` 取消且零 ASE 会话、缩放 `RECT` 与三点菜单 airspace 重叠实测 | dev/debug | 3.334s | Pass (`<=10s`) |
| `p004_v03b_missing_runtime_keeps_gallery_usable` | 指定缺失运行时路径具名报错后，同一窗口仍可打开并交互 Counter | dev/debug | 3.161s | Pass (`<=10s`) |

2026-11-27 · stage: goal | plan_id: PLAN-004 | plan_revision: r1 | round: 1 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-004/auto-scape | commit: 0d83d3d6d8b43dce6ae81cb51341d06cf1289917 | next: review

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 同会话规划复审（非独立会话；按冻结提交 0d83d3d6 与实测输出核对） | plan_id: PLAN-004 | plan_revision: r1 | outcome: needs_fix | worktree_path: D:/autostack/.wt/scape-004/auto-scape | branch: codex/plan-004-dev | reviewed_commit: 0d83d3d6d8b43dce6ae81cb51341d06cf1289917 | base_commit: cc7c180 | dependency_revisions: auto-lang c2dc31a5, auto-ui 050d70bd, auto-web 0cfc7c78, auto-down 456c86a | spec_inputs: docs/specs/auto-shell.md (SHA-256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b, 无产品规范增量) | acceptance_results: AC-01 partial, AC-02 partial | pending_closeout_gates: T-04 merge/archive/cleanup | findings: F-01 (`tests/autoscape_webview_probe.rs` 仅对 HTTPS 断言 `!不安全`，未在 HTTP 用例断言 `status_line` 含 `不安全`，且 `p004_v02` 未显式覆盖 WebView2 `refresh` 与 `stop`) | evidence: 源码、`cargo build`、`autoscape_webview_probe` 5/5（2.978s–3.517s）与 `autoscape_auto_shell` 10/10（42.09s）复核 | next: work（修复 F-01）

2026-11-27 · stage: goal | plan_id: PLAN-004 | plan_revision: r1 | round: 2 | from: review | to: work | status: executing | outcome: needs_fix | worktree: D:/autostack/.wt/scape-004/auto-scape | commit: 0d83d3d6d8b43dce6ae81cb51341d06cf1289917 | next: work

2026-11-27 · stage: work | PLAN-004 r1 | outcome: pass | worktree `D:/autostack/.wt/scape-004/auto-scape` · branch `codex/plan-004-dev` · base_commit `cc7c180` · code_commit `f03d34c359bbbe2f4f69e36c513bd857ddfa838a`（前次 `0d83d3d6`） · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86a` · tasks T-02 (F-01 repair) · next: review。

- F-01 修复闭环：`F-01 -> HTTP 不安全状态标识与 refresh/stop WebView 行为覆盖 -> tests/autoscape_webview_probe.rs (p004_v02 补齐 refresh/stop 与 HTTP status_line 含 "不安全" 断言；p004_v03a 断言 status_line 呈现 CERTIFICATE_IS_INVALID) -> 5/5 通过且均 <= 10.000s -> 无残余`。
- 本轮修复测试执行计时表（dev/debug，仅重跑受影响测试集，`src/*` 未改故复用 `0d83d3d6` 上的 `autoscape_auto_shell` 10/10 证据）：

| 测试模块 / 实际范围 | 结果（通过/失败/跳过） | 准备/构建 | 发现 | 执行 | 清理 | 总墙钟耗时 |
|---|---|---|---|---|---|---|
| `cargo test --offline --locked -j 4 --test autoscape_webview_probe -- --test-threads=1 --nocapture` | 5 passed, 0 failed, 0 ignored | 1.16s（test 重编） | — | 17.55s | 含在各例退出内 | 18.798s |
| `autoscape_auto_shell`（复用 `0d83d3d6` 未变 `src/*` 证据） | 10 passed, 0 failed, 0 ignored（reused） | — | — | — | — | 复用（原 42.861s） |

- 修复后新增用例逐例耗时（均 `<= 10.000s`）：

| 新用例 ID | 验证行为与判定准则 | Profile | 实测耗时 | 结果 / `<=10s` 门禁 |
|---|---|---|---|---|
| `p004_v01a_pure_gallery_no_webview` | 纯 Gallery/Counter 启动不创建 WebView2 实例/进程 | dev/debug | 3.190s | Pass (`<=10s`) |
| `p004_v01b_http_redirect_cjk_and_https` | HTTP 302 重定向最终 URL、滚动与中文表单、SPKI pin HTTPS 响应头元数据与安全开关回读 | dev/debug | 3.403s | Pass (`<=10s`) |
| `p004_v02_history_tab_switch_focus_and_close_loading` | 页内链接跳转、`HistoryChanged` 后退/前进、`refresh`、`stop`、HTTP `不安全` 标识、切页隐藏/恢复、焦点往返、加载中关页 | dev/debug | 3.914s | Pass (`<=10s`) |
| `p004_v03a_bad_cert_schemes_resize_and_menu_overlay` | 未授信证书拒绝（`status_line` 报错且原页保留）、`app://`/`add://` 取消、缩放 `RECT` 与三点菜单 airspace 重叠 | dev/debug | 3.613s | Pass (`<=10s`) |
| `p004_v03b_missing_runtime_keeps_gallery_usable` | 缺失运行时具名报错后仍可打开并交互 Counter | dev/debug | 3.349s | Pass (`<=10s`) |

2026-11-27 · stage: goal | plan_id: PLAN-004 | plan_revision: r1 | round: 2 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-004/auto-scape | commit: f03d34c359bbbe2f4f69e36c513bd857ddfa838a | next: review

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 同会话规划/执行复审（非独立会话；按冻结提交 f03d34c359bbbe2f4f69e36c513bd857ddfa838a 与实测输出核对；人工物理指针/键盘交互不在自动化测试范围内） | plan_id: PLAN-004 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-004/auto-scape | branch: codex/plan-004-dev | reviewed_commit: f03d34c359bbbe2f4f69e36c513bd857ddfa838a | base_commit: cc7c180 | dependency_revisions: auto-lang c2dc31a5, auto-ui 050d70bd, auto-web 0cfc7c78, auto-down 456c86a | spec_inputs: docs/specs/auto-shell.md (SHA-256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b, 无产品规范增量) | acceptance_results: AC-01 pass, AC-02 pass, AC-03 pass | pending_closeout_gates: T-04 merge/archive/cleanup | findings: F-01 closed at f03d34c3 (none remaining) | evidence: autoscape_webview_probe 5/5 (17.55s run / 18.798s total; each <=10s) + autoscape_auto_shell 10/10 (42.09s run / 42.861s total, reused from 0d83d3d6) | next: merge

2026-11-27 · stage: goal | plan_id: PLAN-004 | plan_revision: r1 | round: 3 | from: review | to: merge | status: reviewed | outcome: pass | commit: f03d34c359bbbe2f4f69e36c513bd857ddfa838a | next: merge

2026-11-27 · stage: merge | PLAN-004 r1 | outcome: delivered-pending-cleanup | prepared `reviewed f03d34c359bbbe2f4f69e36c513bd857ddfa838a` / spec `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` / delivery `f03d34c359bbbe2f4f69e36c513bd857ddfa838a` · landed `main` ff-only tip `f03d34c359bbbe2f4f69e36c513bd857ddfa838a` · canonical_verified `docs/specs/auto-shell.md` `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`（无产品规范增量） · archive `docs/plans/archived/004-system-webview-feasibility.md` · next: cleanup。

- 主检出落地构建与 smoke 计时表（dev/debug，Windows x64）：

| 落地检查项 | 结果（通过/失败/跳过） | 准备/构建 | 发现 | 执行 | 清理 | 总墙钟耗时 |
|---|---|---|---|---|---|---|
| `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` | exit 0（`target/debug/auto-scape.exe` SHA-256 `789c2aded7...`，0 new warnings） | 1m 50s（cargo build） | — | — | — | 167.383s |
| `.\target\debug\auto-scape.exe --script "2:newtab" --min-frames 8 --exit-on-script` | exit 0（`shell_kind: auto`, `tabs: 2`, `webview_probe: null`, `shutdown.done: true`, `errors: []`） | 复用上步二进制 | — | 4.014s | 临时 config/json 删除 | 4.014s |
| `cargo test --offline --locked --target-dir d:\autostack\auto-scape\target -j 4 --test autoscape_webview_probe p004_v01a_pure_gallery_no_webview -- --exact --nocapture` | 1 passed, 0 failed, 4 filtered out | 2.24s（test 编译） | — | 3.823s | 含在退出内 | 6.352s |

2026-11-27 · stage: merge | PLAN-004 r1 | checkpoint: cleaned | outcome: pass | delivery_commit `f03d34c359bbbe2f4f69e36c513bd857ddfa838a` | archive_commit `fa6100def5c20ea5fe8d6911046daa6832c7092e`（archive SHA-256 `2f36ffc3cd58c1a31491621889a77ad08a89963633ab4d58c8b172e3c8d4e14f`） | spec_sha256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` | cleanup: `D:/autostack/.wt/scape-004/`（1 个实现工作树 + 4 个固定依赖检出）已过 `wt-guard.ps1` 并移除，`codex/plan-004-dev` 分支已删除，`D:/autostack/plan-artifacts/plan-004/`（空暂存目录，无新增保留产物）已清理，无未解决问题保留 | next: none

2026-11-27 · stage: goal | plan_id: PLAN-004 | plan_revision: r1 | round: 3 | from: merge | to: done | status: archived | outcome: pass | commit: f03d34c359bbbe2f4f69e36c513bd857ddfa838a | archive_commit: fa6100def5c20ea5fe8d6911046daa6832c7092e | next: done

## 10. 待澄清事项

- T-01 已决选型：采用直连 `webview2-com 0.39.1` + `windows 0.62`（替代 `wry`），并冻结隔离测试 profile（`--webview-profile`）与本地回环测试 SPKI pin（`--webview-spki-pin`）。
- 已知能力边界：独立窗子 HWND 在 Win32 airspace 上会遮挡父窗体 wgpu 渲染的 `z-50` 菜单浮层（菜单覆盖时测试中观测 `overlaps: true`），后续产品化或 005 虚拟桌面合成需按弹出 HWND 菜单/裁剪或合成表面接缝处理。
