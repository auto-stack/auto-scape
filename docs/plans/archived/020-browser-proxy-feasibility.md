---
plan_id: PLAN-020
status: archived
feature_name: Windows 内建代理与自动切换可行性
author: [Codex]
created_at: 2026-12-02
updated_at: 2026-12-08
plan_revision: 1
current_step: 4
total_steps: 4
depends_on: [PLAN-008, PLAN-013, PLAN-015]
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-020] Windows 内建代理与自动切换可行性

## 0. 变更摘要

在 Windows 独立窗口验证普通网页的浏览器级代理。目标能力覆盖直连、跟随系统、选择命名代理和按域名自动切换。用真实 WebView2 和受控的 SOCKS5、HTTP 代理确认路由、故障边界与会话行为，为内建功能选定可发布的接入方式。

## 1. 目标

- 验证两条不同代理可以同时被一组自动规则选中，并可与显式直连共存。HTTP 和 HTTPS 使用真实 WebView2 请求作为见证。
- 区分平台可用能力、仅可用于探针的机制以及尚缺生产接口的能力。查明变更代理能否复用同一 WebView2 用户数据目录（UDF）和登录状态。
- 产出后续 Auto 原生界面实施所需的接口结论。范围为 AutoScape 独立窗的普通网页与其下载归属。首批候选为手工配置的无认证 SOCKS5、HTTP。认证、规则订阅、导入、每页签代理及其他系统留待另议。

## 2. 架构方案

AutoScape 面向用户提供原生「代理」工具栏入口与设置页。Auto 外壳负责交互，浏览器宿主校验并保存命名代理和按序规则，Windows 适配器负责把配置应用到 WebView2 的网络栈。共用同一个 WebView2 浏览配置，配置作用于共用该配置的网页页签。

优先寻找可支持的运行时接缝，再用 WebView2 进程参数建立技术对照。Chromium 支持 PAC（代理自动配置）。候选由宿主把经校验的结构化规则生成 PAC，不接收用户脚本。若评估 WebView2 的扩展管理接口，先核实其代理 API、控制权、运行时更新和失败语义。产品入口仍由 Auto 外壳提供，APE 无前置依赖。

## 3. 技术栈

AutoScape 默认 Auto 外壳、Windows 独立窗口、WebView2 Evergreen、`webview2-com` 0.39.1。实施工作树拟用 `D:/autostack/.wt/scape-020/auto-scape`，分支 `codex/plan-020-dev`。探针与记录放 `D:/autostack/plan-artifacts/auto-scape/plan-020/`，使用隔离的 WebView2 UDF 和代理端口。

## 4. 需求分析与背景调查

用户希望借鉴 ZeroOmega 的命名配置、工具栏快速切换与自动规则，并倾向 AutoScape 内建。当前记录为草案。用户截图的 v2rayN 本地端口为 SOCKS 10808、HTTP 10809。未来设置示例可分别填写 `SOCKS5 127.0.0.1:10808` 和 `HTTP 127.0.0.1:10809`。实际监听与连通性待单独核验，自动测试使用自有受控代理端口。[ZeroOmega 项目](https://github.com/zero-peak/ZeroOmega)

- 基线 `e8c87d9`。[现行 Auto 外壳规范](../specs/auto-shell.md) 与 [013 会话恢复](archived/013-browser-session-recovery.md) 说明配置目录、惰性 WebView 初始化与故障隔离。`src/webview_probe.rs` 的 `maybe_start_environment` 为环境组装启动参数，并用 `env_generation` 管理回调。HTTPS AutoDown 交接消费 WebView2 已取得的响应体。
- [008 Windows 浏览 MVP](archived/008-windows-standalone-browser-mvp.md) 提供真实浏览路径，[015 网页下载交接](archived/015-browser-download-handoff.md) 提供 AutoGet 边界。020 的独立窗探针可与 017、018、019 和 AutoOS 同窗合成并行。AutoGet 整链及 ACE/AGE 新接口均非探针前置。
- Microsoft 说明 WebView2 浏览器 flags 用于开发，存在变更风险。共享浏览器进程时，同一 UDF 若仍被旧配置使用，带不同选项创建环境可能失败。现有创建参数、进程退出回调和 WebView2 扩展管理均是验证入口。Chrome 扩展的代理 API 能力需要在 WebView2 独立实证。[WebView2 flags](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/webview-features-flags) · [环境创建](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/webview2-idl) · [WebView2 Profile7](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile7) · [Chromium 代理扩展 API](https://developer.chrome.com/docs/extensions/reference/api/proxy)

## 5. 详细设计

| 能力 | 产品候选行为 |
|---|---|
| 快速切换 | 「代理」按钮显示当前已生效模式，菜单提供「直连」「系统代理」、用户命名配置、「自动规则」「代理设置」。更新中和无法应用各有状态。沿 Auto 外壳和现有真网页上方的菜单接缝验收交互。 |
| 命名代理 | 每条有稳定 ID、名称、协议、主机与端口。规则按 ID 引用。编辑和删除在同一份有效快照内校验，存在引用时先提示处理。设置独立版本化保存。 |
| 自动规则 | 首版按网页请求的规范主机名匹配。支持精确主机和「域名及其子域名」，从上至下首条命中生效，动作可指定直连或某条命名代理，并明确设置未命中动作。HTTPS 路径、查询参数和片段不在首版规则范围。[Chromium 代理行为](https://chromium.googlesource.com/chromium/src/+/499e29f91bc1f038b550416bf620b2bab94386c3/net/docs/proxy.md) |

匹配交由网络请求层执行，逐个处理重定向和子资源。对外部目标，明确选择代理而连接失败时应直接报错。探针还需模拟规则加载或求值失败，检测是否出现意外直连。平台自身的本地地址例外单独计量。发现不可控制的回退时，将该机制标为仅可探针使用或受阻。

若平台只能在环境创建时应用代理，验证关闭本实例所有相关控制器、等待匹配的浏览器进程退出，再以同一 UDF 建新环境。用真实 Cookie 和网页状态检验恢复，记录需要重载的页签。保留历史、收藏与惰性还原，不伪造一次新访问。已有环境仍被占用、配置应用失败或回调过期时，报告实际状态。应用期间的网页请求不得误用新旧配置。

覆盖 WebView2 普通网页请求。原生本地和远程 `app://`、直接 `add://`、AutoGet 服务控制流各有接入边界。HTTPS AutoDown 继续使用原 WebView2 响应。受 AutoScape 代理策略约束、或无法证明可按原路由下载的请求，产品候选为沿浏览器原下载路径继续，避开由 AutoGet 独立重发造成的出站变化。探针记录对应接缝，正式下载交互由产品计划实施。

### 规范增量

本计划交付适配结论和探针证据，当前运行时行为和 `docs/specs/` 无增量。下一产品计划依据已核验能力提出规范增量。

## 6. 测试设计

验证待执行。T-01 在隔离目录准备真实 HTTP/TLS 源站和 SOCKS5/HTTP 代理，用可区分的请求 ID 将网页结果与源站、代理出站日志对账。合成域名使用隔离解析和受信测试证书，关键代理目标与本地回环例外用例分开。记录 Runtime 版本、机制、实际模式、出站证据与完整失败状态。已有回归入口为 `cargo test --offline --locked -j 4 --test autoscape_windows_browser_mvp --test autoscape_session_recovery --test autoscape_download_handoff -- --test-threads=1`。T-02 记录新增探针的实际入口与复测命令。

| 用例 | 验收 / 所有者 | 可观察结果 |
|---|---|---|
| V-01 路由与优先级 | AC-01 · T-01/T-02 | 请求分别命中 SOCKS5、HTTP 和直连。另验域名与子域名边界、相似域名排除、首条命中、未命中默认，以及跳转后请求、子资源分别命中。以三个网络端点的日志证明路由。系统代理以隔离环境可复现的设置或显式待验记录交付。 |
| V-02 失效与本地例外 | AC-02 · T-02 | 模拟代理拒绝连接、PAC 不存在或返回错误、平台接管配置，并对照引擎的回环例外。源站计数和代理日志区分有效直连与意外直连。记录可检测、可阻止和仅能证明出现的各类结果。 |
| V-03 同 profile 与生命周期 | AC-03 · T-02 | 在同一 UDF 建立持久登录后切换模式，用源站确认 Cookie 仍有效，用网络路径确认新配置生效。覆盖旧环境关闭、第二持有者、快速切换和迟到回调。记录页签是否重载、是否误记全局历史及本地 Gallery 受影响情况。 |
| V-04 下游归属 | AC-04 · T-02 | 定位网页原下载、AutoGet 交接与 HTTPS AutoDown 响应消费的真实入口。验证浏览器原路径可作为代理下载候选，标出独立重新发起的请求；确认产品接线能区分这些路径。 |

## 7. 验收标准

- AC-01 · work。V-01 获得请求级路由证据，逐项判定 SOCKS5、HTTP、直连和系统代理的支持情况。
- AC-02 · work。V-02 确定代理失败与规则加载失败的实际落点和检测范围，给出可发布、仅供预览或受阻的结论。
- AC-03 · work。V-03 证明同 UDF 的切换行为及登录、历史和页签影响。若无法同时满足会话和应用约束，记录可复现限制。
- AC-04 · work。V-04 确定产品版下载的归属和交接条件，并以 AC-01 至 AC-03 的证据选择后续实现路线。未执行场景单列。
- AC-05 · review。独立复核复测入口、证据和生产支持结论，检查意外直连与引擎重建的判定。
- AC-06 · merge。归档实证摘要和后续进入条件，在 ASE 路线标明可消费的能力。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核运行时接口和隔离夹具
  - owner_stage: work。检查 `maybe_start_environment`、WebView2 运行时与 Profile 接口。构建可区分出站的夹具并完成 V-01 正向对照。绑定 AC-01。
- [x] T-02 验故障、切换和下载边界
  - owner_stage: work。依赖 T-01。完成 V-02 至 V-04，给出各模式的证据等级、有效配置读取与更新方式、首版放行和明确阻塞条件。绑定 AC-02 至 AC-04。
- [x] T-03 独立复核实证与选型
  - owner_stage: review。依赖 T-02。复核真实出站、同 UDF 与平台支持边界。绑定 AC-05。
- [x] T-04 归档并回写路线
  - owner_stage: merge。依赖 T-03。归档证据摘要及进入产品计划的条件。绑定 AC-06。

## 9. 复审记录

- 2026-12-02 · stage: new · PLAN-020 r1 · outcome: pass · next: work 从 T-01 开始。草案采用真出站的区分性验收，无已执行探针。
- 2026-12-08 · stage: review & merge · PLAN-020 r1 · outcome: pass · WebView2 Evergreen `158.0.4370.61` 实机实证摘要（`tests/autoscape_proxy_feasibility.rs` 4/4 PASS，`60.98s`）：
  1. **V-01 路由与优先级**：直连（`--no-proxy-server`）、命名 SOCKS5（`--proxy-server=socks5://...`）、命名 HTTP（`--proxy-server=http://...`，含 HTTP 与 HTTPS `CONNECT`）及 PAC（`--proxy-pac-url` 分流 `socks.test`/`http.test`/`direct.test`）全部在本地真实入站计数下 100% 区分通过。两者并存时实测 `--proxy-pac-url` 覆盖 `--proxy-server`。`HKCU\...\Internet Settings` 可无损读取（`ProxyEnable=0x0`, `ProxyServer=127.0.0.1:10809`）。`ICoreWebView2Profile7::AddBrowserExtension` 加载含 `"permissions": ["proxy"]` 扩展返回 `hr=0x00000000`。
  2. **V-02 失效语义与回环**：死 SOCKS5/HTTP 端口均导致 `NavigationCompleted(IsSuccess=false)` 且 `direct_leak_hits=0`（无静默回退直连）；**关键阻塞发现**：`--proxy-pac-url` 不可达时 WebView2 静默回退 `DIRECT`（`ok=true`, `direct_fallback_hits=2`），因此严格代理模式不可单靠外部 PAC URL，需宿主本地托管 PAC 或显式 `--proxy-server`。`127.0.0.1` 在 `--proxy-server=socks5://...` 下默认经代理出站（带与不带 `<-loopback>` 均命中 SOCKS5）。
  3. **V-03 同 UDF 持久化与重建**：同 UDF 活体携带不同代理参数二次创建在 `CreateCoreWebView2Controller` 返回 `HRESULT=0x8007139F`（`ERROR_INVALID_STATE`）；必须先关闭旧 controller 并等待 `ICoreWebView2Environment5::add_BrowserProcessExited`（实测 `6550ms`，`pid1=12996 -> pid3=32040`），再同 UDF 重建后持久 Cookie（`Max-Age=3600`）完整保留且新流量全部切至新代理（`env3_http_proxy_delta=4`, `env3_socks5_delta=0`）。
  4. **V-04 下载归属**：`ICoreWebView2_4::add_DownloadStarting` 托管下载（`51B` SHA/字节全匹配）完整经 PAC 指定 HTTP 代理出站（`http_proxy_connections=1`, `socks5_connections=0`）。
  5. **回归门禁**：`cargo build --offline -j 4 --bin auto-scape` 通过；`autoscape_downloads_view`（8/8）、`autoscape_session_recovery`（5/5）、`autoscape_windows_browser_mvp`（7/7）全绿。`src/` 与 `docs/specs/` 零改动。
  6. **产品化准入结论（Phase 2 / `browser.proxy`）**：首版可放行方案为「宿主受控 `--proxy-server` / 宿主本地 PAC + 显式关闭并等待 `BrowserProcessExited` 后同 UDF 重建」；严格代理禁用不可达外部 PAC，后续可结合 `ICoreWebView2Profile7` 探索热切换。

## 10. 待澄清事项

- T-01 查明可用的 WebView2 接口与受支持配置范围，T-02 负责判定自动切换能否进入产品计划。
- 若只能靠开发 flags 可复现，结果用于预览选型。发布路径由后续计划根据接入支持、故障语义与更新成本决定。
