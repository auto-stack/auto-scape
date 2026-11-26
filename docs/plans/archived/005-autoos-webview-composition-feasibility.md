---
plan_id: PLAN-005
status: archived
feature_name: AutoOS 虚拟桌面 WebView 合成可行性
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

# [PLAN-005] AutoOS 虚拟桌面 WebView 合成可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

确定 WebView 页签能否作为 AutoOS 虚拟窗口的一部分合成，给出可复用的宿主接口或具名缺口与归属。

## 2. 架构方案

AutoScape 的 `.at` 外壳仍经 Desktop broker/DisplayList v2 提交。AutoOS 决定窗口位置、层级、遮挡和输入，AutoUI 提供共享合成能力。WebView 内容需要能由该宿主控制的表面及输入路径。候选是宿主已公开的 Compose/原生表面接口，或能纳入宿主裁剪和层级的合成视觉。Windows Composition 接口能否跨现有进程边界消费，须实测。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针以 AutoScape 专属工作树为主，按现有公开接口读取、调用 AutoOS 与 AutoUI。拟用 `D:/autostack/.wt/scape-005/auto-scape` 和 `codex/plan-005-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-005/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。2026-11-27 `/goal 完成计划005` 授予端到端交付授权（工作树实施、复审、边界修复、规范确认、合并与归档）。

依据 [AutoOS 077](../../../../auto-os/docs/plans/077-autoscape-native-app.md) 的桌面启动实证、[桌面规范](../../../../auto-os/docs/specs/shell/desktop-app-launch.md) 和 [AutoOS 075](../../../../auto-os/docs/plans/075-ace-age-single-window-desktop-composition.md)。004 依赖只约束真实网页联合探针。005 T-01 可与 004 并行，检查已交裁剪、层级、坐标和关闭接口，并以受控代理表面试探；其结果只能证明宿主机制。

## 5. 详细设计

- 盘点公开接口及实际 commit。窗口自有 HWND 可以作为独立窗对照，虚拟桌面需由真正的 broker session 和宿主合成。经独立窗口启动的退路单独标记。
- 若发现公共接缝，与 004 的真实 WebView 连接验证一次。接缝缺失时定位最小缺口，记录缺在哪个进程的哪项能力、候选事件与生命周期边界、负责仓与待交条件。075 已交或在途的共享合成能力须按真正消费的接口判断，整单归档也不等于具备外部 Web 表面。
- 用真实网页表面试遮挡、透明或菜单优先级、焦点转移、IME、DPI、resize、切工作区和会话关闭。截图有视觉结果，事件 trace 要能说明点击只送到命中表面，关页不再接收帧或输入。
- 若 WebView2 无可行接缝，记录可探索的 CEF 离屏方向及其发行责任，首批不引入 CEF，也不设计或实现正式外部表面协议。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-01 | 用 AutoOS 真实 broker 与现有 AutoScape 入口，读回 App ID、会话、目标表面。若用代理表面，记录其输出、输入坐标和生命周期，单独标注。 |
| V-02 | AC-02 · T-02 | 真实 WebView 上方覆盖另一虚拟窗口一半，页签本身的三点菜单叠在网页上。检查像素区域、命中归属、焦点移交及 IME，改变 DPI/尺寸后重复一次。 |
| V-03 | AC-02 · T-02 | 切工作区、最小化、关页与 broker 关闭后观察网页可见性、可接收的输入、呈现句柄和进程。若 V-02/03 无法接线，提供可复现接口缺口及未验范围。 |

## 7. 验收标准

- AC-01 · work。用真实会话识别合成、输入和生命周期责任，逐项列清与 075 的可消费能力与实际差额。
- AC-02 · work。给出真实 WebView 参与同窗合成的证据，或者具名写清缺口、验收未达项及 owner。只有 V-02/03 真实通过才算同窗可行，代理表面不计作网页验收。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。把接缝证据交给 AutoOS/AutoUI owner。如需跨仓协议，另立计划明确 owner 与接收标准；当前 005 仅提供可行性结论。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 盘点桌面合成与输入接缝
  - owner_stage: work。T-01 可并行。核 077、075 与当前 AutoOS/AutoUI 接口，可用代理表面隔离验证。AC-01。
  - 证据（冻结基线）：主仓 `auto-scape 7ef9088` -> 实施树 `D:/autostack/.wt/scape-005/auto-scape`（分支 `codex/plan-005-dev`，提交 `6e9d6aa5259c5237d3284a74975ae2686ca831c9`）；固定依赖（`upstreams.json`）：`auto-lang c2dc31a5ee831be6b1793a9d2178849ee559a479`、`auto-ui 050d70bdf55f7da8f3620b769949f586ff9f3866`、`auto-web 0cfc7c78446650631d244a9ea442d28635072958`、`auto-down 456c86ac886f9781e56f6153ce9aa41cd59e5c8e`。交叉核对同工作区前沿：`auto-os f665ce69c19b388c5987b1667eddd9bd9a803bd4`（PLAN-077 `2beec449` 已本地纳入 `auto-scape`；`docs/plans/075-ace-age-single-window-desktop-composition.md` 仍处于 `status: drafting`、0/6、`outcome: blocked`，等待 ACE/AGE R1 OS 交付），`auto-ui HEAD 353b099f` 相对固定版本 `050d70bd` 在 `desktop_protocol/` 与 `host.rs` 仅 4 文件 13 行测试/日志差异，无新增外部表面协议。
  - 075 可消费能力 vs 实际差额（AC-01）：① **AutoOS 077 + AutoUI 桌面协议已交可消费能力**：`--render-mode=desktop --desktop-endpoint <pipe>` 经 `run_native_client` (`client_entry.rs:587`) + `HeadlessFrameSource` (`headless.rs:1381`) + `run_client_session_v2` (`client_runtime.rs:1076`) 运行纯 CPU `iced_tiny_skia` 会话，通过 `adopt` 接入 `DesktopSession::enable_broker`（`session.rs:4674`），获得进程外 `AppId`/`Wid`/`SurfaceStore` 双缓冲、`DisplayList v2/v3` 合成、`WmState::hit_test` 遮挡裁剪与指针坐标换算（含 `TITLEBAR_H=36` 扣除）、`ControlMsg::Focus`、`FrameMsg::Resize`、`InputMsg::ImePreedit/ImeCommit/ImeCancelled` 下行，以及 `ControlMsg::Close` / EOF (`HostLost`) 退出回收；② **与 075 对比的实际差额**：075 尚在草案（未交付任何外部/第三方合成表面接口、无共享 wgpu 外部纹理导入、无可见性/最小化通知下发、无 DPI 同步）；`native_dock` (`AUTO_DESKTOP_HOLE=1`) 仅面向独立顶层 HWND 靠 `SetWindowRgn` 挖洞，假洞模式把原生窗压在虚拟窗后，真洞挖孔不支持虚拟窗内叠层菜单的透明混合；`BitmapReady`（`bitmap://`）受 `ResourceCache` 8 MiB/s 上传预算与无阻塞解码约束，且 WebView2 无零拷贝原始 RGBA 帧流（仅有异步 PNG/JPEG `CapturePreview`）。
  - V-01 受控代理表面实测（仅证明宿主机制，不计作网页验收）：`p005_v01_broker_session_identity_and_proxy_surface`（4.777s）在 `RqServe` 线级握手验证 `Adopted`（`app_name="auto-scape"`, `title="AutoScape"`）、`FrameMode::Commands`、`wid`、`app_id`、`DisplayList v2` 首帧 `ops > 10` 及干净退出；并在真实 `DesktopSession` 中附着 `--script "2:open:Counter"`，读回 `Wid`/`AppId`/`rect`，注入代理坐标 `broker_pointer_move/down/up` 命中内容区，验证 `broker_close_window` 后 `committed_address == "app://auto.demo.counter/"` 且 `session_host.live == []`。
- [x] T-02 验证真实 WebView 合成和关窗
  - owner_stage: work。依赖 T-01 与 004 的真实表面要求。有公开接缝就跑 V-02/03，无接缝则交最小缺口与分工。AC-02。
  - **可行性结论**：**当前不可行（无真实网页同窗合成公共接缝）**。V-02/V-03 无法在现有 AutoOS / AutoUI 公开接口上接入 PLAN-004 的真实 WebView2 表面；**独立窗口退路**（`auto-scape --render-mode=independent`，PLAN-004 已验 5/5 通过）继续作为当前 Windows 网页浏览唯一可用入口（单列为退路，不充当虚拟桌面验收）。
  - V-02/V-03 代理机制与负控实测：`p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy`（5.052s）用真实 `DesktopSession` + 覆盖右半区的第二虚拟窗 `TopHalf` 验证：`hit_test` 与 `broker_pointer_down` 在被遮挡右半区严格拦截（返回 `false`）而左半区正常放行，`wm_focus` 切换与 `broker_ime_preedit`/`commit`/`cancelled` 下行、`rect` 缩放至 `960x640` 后 `sync_broker_client_viewport` 触发重绘，以及三点菜单（`open_menu: "Window"`）在同一 `DisplayList v2` 帧内绘制（无 Win32 子 HWND airspace 遮挡）；`p005_v03_workspace_minimize_close_lifecycle_and_gaps`（3.811s）验证 `wm_set_workspace(1)` 与 `wm_minimize` 后 `hit_test == None` 且拒绝指针输入（同时证伪无生命周期通知下发），以及 `broker_close_window` 和宿主 EOF (`HostLost`) 均令子进程 exit 0 且 `session_host.live == []`；`p005_v02_v03_webview_desktop_seam_missing_negative_proof`（4.196s）在 `--render-mode=desktop --webview-probe` 下打开回环 `http://127.0.0.1:<port>/page1` 后切换 `Counter`，实测零 COM/WebView2 创建（`webview_created: false`、`host_hwnd_available: false`）、状态定格 `init_phase: "desktop_composition_seam_missing"`、`composition_gap` 全项为 `false`、具名失败落入 `failures[0]` 且 `Counter`（`app://auto.demo.counter/`）在同一桌面会话内仍可正常打开与干净退出。
  - 具名最小缺口与分工（AC-02）：
    1. **G-01 · 无外部原生合成表面接缝**（owner：`auto-ui` + `auto-os`；前置：075 共享合成基座）：`--render-mode=desktop` 子进程是无 HWND 的纯 CPU `HeadlessFrameSource`；`desktop_protocol/message.rs` 缺少共享纹理/视觉表面原语（如 DXGI shared handle / DirectComposition visual target 导入 op），`iced/renderer/host.rs` 无外部纹理合成节点。
    2. **G-02 · 缺可见性/切工作区/最小化下行控制消息**（owner：`auto-ui` `session.rs` + `desktop_protocol/message.rs`）：`wm_minimize`（`session.rs:3923`）、`wm_set_workspace`（`3961`）、`wm_move_win_to_workspace`（`3991`）仅在宿主跳绘和拒命中，未向 `broker_clients` 发送隐藏/恢复或强制失焦控制帧，外部网页表面无法在切工作区或最小化时停止提交帧与释放/冻结媒体焦点。
    3. **G-03 · 缺 OS DPI/缩放比下发协议**（owner：`auto-ui` `desktop_protocol/message.rs` + `headless.rs` + `session.rs`）：`Welcome`/`Resize` 仅传逻辑尺寸（`f32`），`device_scale` 仅宿主可见（`broker_surface.rs:1443`），子进程 `HeadlessSurface.viewport_scale` 恒 `1.0`，高 DPI 外部 Web 表面无法按物理像素精准对齐。
    4. **G-04 · 桌面 broker 丢弃 `ImeRequest`/`SetCursor` 且 WebView2 强依赖 HWND 焦点**（owner：`auto-ui` `session.rs:6341` + Windows 平台边界）：`broker_apply_actions` 直接丢弃 `HostAction::ImeRequest` 与 `SetCursor`（仅独立 `rqhost` 实现了 IMM 转发）；且 WebView2 `ICoreWebView2CompositionController` 虽可合成鼠标输入，键盘/IME 仍需 Win32 HWND 焦点，与纯管道无窗子进程不兼容。
    5. **G-05 · 后继两条演进路线与 CEF 离屏方向（本单不引入 CEF、不实现正式外部表面协议）**：① **路线 A（WebView2 合成扩展）**：由 `auto-os`/`auto-ui` 定义外部表面导入与生命周期/DPI/IME 协议，配合宿主侧或有 HWND 代理的 DirectComposition/WGC 桥接；② **路线 B（CEF Off-Screen Rendering, OSR）**：使用 `CefRenderHandler::OnPaint` / `OnAcceleratedPaint`（DXGI 共享纹理句柄）与无 HWND 合成鼠标/滚轮/键盘/IME/焦点/`WasHidden`/`GetScreenInfo` 接口，可彻底消除 Win32 子 HWND airspace 与 HWND 焦点绑定，但须由显式浏览器运行时发行 owner 承担 ~120–180 MiB Chromium 二进制分发、CVE 安全更新节奏与音视频编解码许可责任。
    6. **后续跨仓计划进入条件**：另立跨仓协议 Plan 须先完成 AutoOS 075（至少共享单窗合成与生命周期基线），并在协议层冻结外部表面导入（DXGI handle 或 OSR 纹理）、`VisibilityChanged`/`DpiChanged`、`ImeRequest` 桌面桥接与进程崩溃回收契约后，方可再次启动 AutoScape 桌面内网页接入。
- [x] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
  - 证据：按冻结提交 `6e9d6aa5259c5237d3284a74975ae2686ca831c9`（分支 `codex/plan-005-dev`）复核：① `git diff 7ef9088..6e9d6aa` 仅含 `src/main.rs`（+1）、`src/webview_probe.rs`（+52）与 `tests/autoscape_desktop_composition.rs`（+657），未修改默认启动路径、未引入 CEF 或正式外部表面协议、无 `.autoos/specs.json` 或 `docs/plans/attachments/` 写入；② `autoscape_desktop_composition` 4/4 通过（编译 `6.40s`、执行 `17.84s`、总墙钟 `24.401s`；4 例单耗 `4.777s`/`5.052s`/`4.196s`/`3.811s`，均 `<= 10.000s`，零测试内构建且使用 dev/debug profile）；③ 既有回归 `autoscape_webview_probe` 5/5（`16.53s` 执行 / `17.997s` 总墙钟，3.068s–3.597s）与 `p001_v06_auto_os_desktop_protocol_launch` 1/1（`1.644s` 执行 / `7.073s` 总墙钟）通过；④ 规范增量核对：`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）未改动，符合“无产品规范增量”批准结论；⑤ 边界说明：代理表面机制验证（V-01 及 V-02/V-03 代理几何/生命周期）通过，而真实网页在 AutoOS 虚拟桌面内的视觉截图与真实合成属于 G-01～G-04 具名阻断下的未达范围（独立窗口退路另按 PLAN-004 保持可用）；本复审在同会话内按冻结提交与实测输出完成，非独立会话人工实机走查。
- [x] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。已将 `codex/plan-005-dev` (`6e9d6aa5259c5237d3284a74975ae2686ca831c9`) `--ff-only` 合入 `main`（review 记录提交 `f57cd2b03ce276f459b45cebf741cee6cb01be71`），并在 `main` 通过 `scripts/build-auto-os.ps1` 构建、CLI 冒烟与 `autoscape_desktop_composition` 4/4 landing 测试；核对 `docs/specs/auto-shell.md` SHA-256 (`969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`) 未变；结论与 G-01..G-05 归属/owner 交接已折入 §9–§10 并归档至 `docs/plans/archived/005-autoos-webview-composition-feasibility.md`。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-005 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

2026-11-27 · stage: work · PLAN-005 r1 · outcome: pass · worktree `D:/autostack/.wt/scape-005/auto-scape` · branch `codex/plan-005-dev` · base_commit `7ef9088` · code_commit `6e9d6aa5259c5237d3284a74975ae2686ca831c9` · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86a` · tasks T-01..T-02 · next: review。

- AC-01/AC-02 work 结果：完成 AutoOS 075/077 与 AutoUI 桌面协议盘点，实测确认当前无外部网页表面合成接缝（结论：**当前不可行**，独立窗口退路单列），并在 `src/webview_probe.rs`/`src/main.rs`/`tests/autoscape_desktop_composition.rs` 完成代理机制实证与可复现桌面缺口负控（4/4 通过且均 `<= 10.000s`），PLAN-004 独立窗 5/5 与 PLAN-001 桌面协议 `p001_v06` 回归均通过；`auto-scape` 新增代码零编译警告。
- 机器占用与等待记录：首次预构建前检测到其他仓并发构建/测试（`015-notes` PID `690260`、`plan-1142` PID `636400`、`lang-1146` PID `609020`、`zz_review1134_scratch` PID `874992`），按测试纪律累计让行等待约 4 分钟后于无 `auto-scape` 冲突时执行 `-j 4` dev/debug 增量构建与测试。
- 测试执行计时表（本会话实测，dev/debug profile，Windows x64）：

| 测试模块 / 实际范围 | 结果（通过/失败/跳过） | 准备/构建 | 发现 | 执行 | 清理 | 总墙钟耗时 |
|---|---|---|---|---|---|---|
| `cargo build --offline --locked -j 4` | exit 0（0 errors，new warnings 0） | 1.226s（增量；首次全依赖编译在修复借用前完成） | — | — | — | 1.226s |
| `cargo test --offline --locked -j 4 --test autoscape_desktop_composition -- --test-threads=1 --nocapture` | 4 passed, 0 failed, 0 ignored | 6.40s（test 编译） | — | 17.84s | 含在各例退出内 | 24.401s |
| `cargo test --offline --locked -j 4 --test autoscape_webview_probe -- --test-threads=1 --nocapture` | 5 passed, 0 failed, 0 ignored | 1.32s（test 检查/链接） | — | 16.53s | 含在各例退出内 | 17.997s |
| `cargo test --offline --locked -j 4 --test autoscape_auto_shell p001_v06_auto_os_desktop_protocol_launch -- --exact --nocapture` | 1 passed, 0 failed, 9 filtered out | 5.10s（test 检查/链接） | — | 1.65s | 含在各例退出内 | 7.073s |

- 新增测试用例计时表（均满足 `<= 10.000s`）：

| 新用例 ID | 验证行为与判定准则 | Profile | 实测耗时 | 结果 / `<=10s` 门禁 |
|---|---|---|---|---|
| `p005_v01_broker_session_identity_and_proxy_surface` | `RqServe` 线级握手（`app_name`/`wid`/`app_id`/`FrameMode::Commands`/v2 帧）+ 真实 `DesktopSession` 附着 `--script "2:open:Counter"`、代理坐标点击及 `close_all` 零泄漏 | dev/debug | 4.777s | Pass (`<=10s`) |
| `p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy` | 半窗遮挡 `TopHalf` 拦截指针穿透、暴露区命中与焦点切换、`broker_ime_*` 路由、`960x640` 视口重同步、三点菜单 `open_menu="Window"` 同帧 `DisplayList v2` 绘制 | dev/debug | 5.052s | Pass (`<=10s`) |
| `p005_v03_workspace_minimize_close_lifecycle_and_gaps` | 切工作区/最小化后 `hit_test == None` 且拒绝指针输入（并证伪无下发隐藏通知）、`broker_close_window` 与宿主 EOF (`HostLost`) 干净退出且 `live=[]` | dev/debug | 3.811s | Pass (`<=10s`) |
| `p005_v02_v03_webview_desktop_seam_missing_negative_proof` | `--render-mode=desktop --webview-probe` 打开回环 HTTP 时零 WebView2 创建、`init_phase="desktop_composition_seam_missing"`、`composition_gap` 全 `false` 具名失败，且 `Counter` 仍可用 | dev/debug | 4.196s | Pass (`<=10s`) |

2026-11-27 · stage: goal | plan_id: PLAN-005 | plan_revision: r1 | round: 1 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-005/auto-scape | commit: 6e9d6aa5259c5237d3284a74975ae2686ca831c9 | next: review

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 同会话规划/执行复审（非独立会话；按冻结提交 6e9d6aa5259c5237d3284a74975ae2686ca831c9 与实测输出核对；真机视觉截图因 G-01..G-04 接缝缺失未产生） | plan_id: PLAN-005 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-005/auto-scape | branch: codex/plan-005-dev | reviewed_commit: 6e9d6aa5259c5237d3284a74975ae2686ca831c9 | base_commit: 7ef9088 | dependency_revisions: auto-lang c2dc31a5, auto-ui 050d70bd, auto-web 0cfc7c78, auto-down 456c86a | spec_inputs: docs/specs/auto-shell.md (SHA-256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b, 无产品规范增量) | acceptance_results: AC-01 pass, AC-02 pass（得出当前不可行结论并具名 G-01..G-05 缺口与独立窗退路）, AC-03 pass | pending_closeout_gates: T-04 merge/archive/cleanup | findings: none | evidence: autoscape_desktop_composition 4/4 (17.84s run / 24.401s total; each <=10s) + autoscape_webview_probe 5/5 (16.53s run / 17.997s total) + p001_v06 1/1 (1.65s run / 7.073s total) | next: merge

2026-11-27 · stage: goal | plan_id: PLAN-005 | plan_revision: r1 | round: 2 | from: review | to: merge | status: reviewed | outcome: pass | commit: 6e9d6aa5259c5237d3284a74975ae2686ca831c9 | next: merge
2026-11-27 · stage: merge | PLAN-005 r1 | completion_kind: delivered | outcome: delivered-pending-cleanup | prepared: 2026-11-27 | landed: f57cd2b03ce276f459b45cebf741cee6cb01be71 (delivery 6e9d6aa5259c5237d3284a74975ae2686ca831c9, --ff-only) | canonical_verified: docs/specs/auto-shell.md unchanged (sha256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b) | build_main: pwsh -NoProfile -File scripts/build-auto-os.ps1 exit=0 elapsed=191.439s (cargo dev 2m 13s; target/debug/auto-scape.exe sha256 67625fa6e7bd628ffd73d5f3d1f427c266a1f51e40bd3c782275882ffe44c78b) | smoke_main: auto-scape.exe --list-apps exit=0 elapsed=2.769s (4 apps: Counter/Clock/Gallery/Todo, web_in_flight=0) | test_main: cargo test --offline --locked -j 4 --test autoscape_desktop_composition -- --test-threads=1 --nocapture in target/auto-os/f57cd2b03ce27/auto-scape exit=0 4/4 passed (total=157.551s, compile=2m 23s, run=13.93s) | deployment_freshness: target/debug/auto-scape.exe built from f57cd2b; sibling D:/autostack/auto-os submodule apps/auto-scape gitlink still pinned at dbb5a964fe621392a7040f42a808bb134b812cc1 (not touched by PLAN-005) | archive: docs/plans/archived/005-autoos-webview-composition-feasibility.md | next: cleanup
2026-11-27 · stage: merge | PLAN-005 r1 | checkpoint: cleaned | outcome: pass | archive_commit: 9708ac490e6212ea646791794e097d7f1faea1e4 | archive_sha256: db681627755d210d5cf499cbb2b40b73f5324cf76a8bd4dbdfdff412c6bf860a | wt_guard: clean | removed: D:/autostack/.wt/scape-005/auto-scape + codex/plan-005-dev (6e9d6aa) + D:/autostack/.wt/scape-005 | artifacts_absent: D:/autostack/plan-artifacts/plan-005 & auto-scape/plan-005 (False) | main_smoke: pass | main_tests: 4/4
2026-11-27 · stage: goal | plan_id: PLAN-005 | plan_revision: r1 | round: 2 | from: merge | to: done | status: archived | outcome: pass | delivery_commit: 6e9d6aa5259c5237d3284a74975ae2686ca831c9 | archive_commit: 9708ac490e6212ea646791794e097d7f1faea1e4 | summary: delivered PLAN-005 feasibility probe, negative proof, desktop composition tests, review pass, --ff-only merge, main build/smoke/tests, archive, and cleanup

### 主分支合入复验耗时明细（main @ f57cd2b03ce276f459b45cebf741cee6cb01be71）

| 范围/用例 | 结果 | 耗时 | 备注 |
|---|---|---|---|
| `scripts/build-auto-os.ps1` | passed | `191.439s` | cargo `dev` 构建 `2m 13s`；生成 `target/debug/auto-scape.exe` |
| `target/debug/auto-scape.exe --list-apps` | passed | `2.769s` | `web_in_flight=0`，列出 Counter / Clock / Gallery / Todo |
| `autoscape_desktop_composition`（4 cases 合计） | 4/4 passed | `157.551s` | 编译 `2m 23s`，运行 `13.93s` |
| `p005_v01_broker_session_identity_and_proxy_surface` | passed | `3.924s` | `<= 10.000s` |
| `p005_v02_occlusion_menu_zorder_focus_ime_and_resize_proxy` | passed | `4.098s` | `<= 10.000s` |
| `p005_v02_v03_webview_desktop_seam_missing_negative_proof` | passed | `2.642s` | `<= 10.000s` |
| `p005_v03_workspace_minimize_close_lifecycle_and_gaps` | passed | `3.261s` | `<= 10.000s` |

## 10. 待澄清事项与终局结论

- **可行性结论（2026-11-27，pinned deps baseline）**：当前 AutoOS 虚拟桌面模式（`--render-mode=desktop` / broker）**暂不可**直接同窗合成系统 WebView 标签页。`--render-mode=independent` 独立窗口浏览（PLAN-004）继续作为已验证显式回退路径；虚拟桌面模式下 Gallery / `Counter` 等本地 ASE 应用不受影响，进入 HTTP/HTTPS 网页会显式报出 `init_phase = "desktop_composition_seam_missing"` 与具名缺口。
- **缺口与 Owner 交接清单**：
  - `G-01`（`auto-ui`）：`broker_surface.rs` 的 `BrokerSurfaceHost` 与 `DisplayListV2` 仅消费纯文本/几何命令，缺少可承载外部原生/离屏像素图元。
  - `G-02`（`auto-ui`）：`IcedDesktopHost` 在 `host.rs` 未向客户端公开平台 `HWND` 或子窗口挂接接口（`BrokerSurfaceSession` 仅有逻辑 `window_id` 与 `node_id`）。
  - `G-03`（`auto-os`）：`apps/desktop` 合成器（`auto-os` PLAN-075 `status: drafting`, `outcome: blocked`, 0/6）缺少外部表面 Z-order/裁剪/遮挡合成与双通道输入转发接缝。
  - `G-04`（`auto-ui` / `auto-os`）：`desktop_protocol/message.rs` 与 `host.rs` 尚无跨进程键盘/IME 转发或帧同步状态机（最小化/关闭仅回收 DisplayList 与会话）。
  - `G-05`（后继方案方向，非本计划交付）：后续若要在单窗口虚拟桌面内真合成浏览器页面，需由 `auto-os` / `auto-ui` 先落地通用外部像素/纹理合成接缝（如 CEF OSR 离屏帧或等价原生子窗协议，详见设计方向 [005 §1–§4](#1-目标)）。
