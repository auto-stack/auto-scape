# ASE M0：AutoScape 最小原型实施路线

> 2026-12-22 · r38 · **§4.9 三项性能/测试技术债完成治理**：`auto-lang` 修复 widget 持久缓存命名空间预算满自恢复（后台异步 GC + 缓存根目录隔离 + `idx_artifacts_payload_chunk` 索引消除 GC 级联全表扫描，`393077da99`/`23a8cc04c1`/`923b3dfee4`）；`auto-ui` 修复 `ui980` 全局 `h.current` 在并行宿主 open/apply 时跨线程串会话（线程本地当前会话优先覆盖，`4c8591678`）；本仓完成 `AutoscapeWindow` 自适应空闲 tick、测试定向 `push_session_event`、确定性导航/渲染等待、真实窗口测试跨进程文件互斥锁、`GetExtendedTcpTable` FFI `ulAf` `u32` ABI 修正、`p008`/`p014` 过期基线断言修正。验证：热启动 47 个 Sync handler 全部缓存命中（约 0.1–0.25s），`p025` 20 轮默认并行全过，`lib` 73/73、9 个受影响集成套件 48/48 全过。详见 §4.9。
> 2026-12-22 · r37 · **PLAN-053 ~ PLAN-057 全部完成并归档，空闲 tick 与快捷键懒编译优化合入 `main`**：补登 053（状态栏溢出/失败 URL 保留/本地代理协议自动识别）、054（统一设置页 Chrome 化与默认 SOCKS5 `127.0.0.1:10808`）、055（页签整体 pill 悬停高亮）、056（WebView2 流式渐进加载：ContentLoading 即揭示、控制器预热与 `audit_profile` 缓存、精准 `WebResourceRequested` 过滤与主题背景色）、057（GUI 线程证据快照去每拍化、Bounds/Visibility 变化下发与 Zoom 去重）；另合入自适应 ShellTick（事件驱动唤醒 + 空闲降频）与快捷键提取懒编译（`417fead`、`2cfbdda`）。同步修正 §4.5 的 017/018、OS-082 身份核验过期状态与归档链接、1138/075 归档链接，并在 §4.9 登记未立项增量与新发现的性能/测试技术债。
> 2026-12-22 · r36 · **PLAN-052 已完成并合入 `main`**：修复 WebView2 运行时切换代理的 `0x8007139F` 同 UDF 锁竞态与自动重载、SOCKS5 下补充 `--disable-quic` 与远端 DNS `--host-resolver-rules`、支持 `http://`/`socks5://` 前缀容错并自动同步 ZeroOmega `"proxy"` 端口。
> 2026-12-22 · r35 · **Design 36（PLAN-049~051）全部完成并合入 `main`**：日用体验打磨（无黑框 GUI 子系统、多分辨率图标、页签截断 `...` + hint、收藏栏仅新标签页显示、实时 URL 与动态加载态）、内建极简代理（`https=socks5://host:port` + 总开关 + `proxy_manage`），以及基于 `ape.plugin/v2` + `browser.proxy` 的官方 **ZeroOmega APE 插件**（`plugins/zero-omega/`，7 类情景模式、6 类匹配条件、AutoProxy/Base64 RuleList、URL 匹配测试器、标准 `.bak` 导入导出、`zero_omega_manage` MCP 工具，总计 53 工具，0 warnings；顺手修复 `has_capability` 未校验 `is_authorized` 的撤权漏洞）。
> 2026-12-22 · r34 · **PLAN-049 & PLAN-050 已完成并合入 `main`**：完成 GUI 子系统无黑框、多分辨率图标、页签截断 `...` + hint、收藏栏仅新标签页显示、实时 URL 与动态加载态（PLAN-049），以及完整内建代理（`ProtocolMap` `https=socks5://host:port`、总开关记忆与状态栏快捷切换、`reqwest` 代理 URL 导出、`proxy_manage` MCP 工具，总计 52 工具，0 warnings）。
> 2026-12-22 · r33 · **Design 36（PLAN-049~051）立项**：日用体验打磨（无黑框 GUI 子系统、多分辨率应用图标与标题栏 Logo、页签截断 `...` + hint、收藏栏仅新标签页显示、实时 URL 与动态加载态）、内建极简代理（`https`→`socks5` 与总开关）及 APE 版 ZeroOmega 插件复刻。见 [Design 36](../autoscape/36-daily-ux-polish-and-zeroomega-proxy.md) 与 §4.8。
> 2026-12-22 · r32 · **PLAN-048 已完成并合入 `main`**：网页活体闭环——WebView2 划词右键菜单（划词翻译/高亮批注并剪藏/AutoLens 采集选区）、导航完成自动探测登录表单并在状态栏弹出快捷填充/保存提示（零明文、零 Z-order 遮挡）、`settings.ai.embedding_url` 接入 `PageMemoryIndex` 混合向量记忆（支持 HTTP/HTTPS OpenAI 兼容 `/v1/embeddings` 与维度失配/离线平滑回退），新增 `page_live_action` MCP 工具（总计 51 工具，0 warnings）。
> 2026-12-21 · r31 · **PLAN-047 已完成并合入 `main`**：WebView2 浮层 Z-order 避让（右侧栏预留与居中模态自动隐藏）、HTML5 视频全屏（`ContainsFullScreenElementChanged` + `F11`）、无痕窗口隔离（`--inprivate` 零历史/零会话/零记忆）、多窗口启动与页签重排/复制/循环快捷键、`window_manage` MCP 工具（总计 50 工具，0 warnings）。
> 2026-12-21 · r30 · **PLAN-046 已完成并合入 `main`**：统一设置页（`app://auto.settings/`、`Ctrl+,`、状态栏 `⚙`）、`settings.json` 持久化（脱敏视图零 API Key 泄漏）、真实 OpenAI 兼容模型接入 Copilot 与双语翻译（失败平滑回退离线）、命令行 URL 启动参数（`--startup-url` / 位置 URL）与 `settings_manage` MCP 工具（总计 49 工具，0 warnings）。
> 2026-12-21 · r29 · **PLAN-045 已完成并合入 `main`**：Chrome 风格首页常用网站（frecency Top Sites + 置顶/隐藏/恢复持久化）、收藏快捷区、浏览历史按日期分组与按时间段清除（1 小时/24 小时/7 天/全部），新增 `history_query` / `top_sites_manage` MCP 工具（总计 48 工具，0 warnings）。
> 2026-12-20 · r28 · **Design 35（PLAN-041~044）已完成并合入 `main`**：凭据自动填充 UI 与严格同源 WebView2 注入、真双栏分屏渲染与混合 WebView2 几何裁剪、离线剪藏批注与 AutoNotes FeaturePack (`notes.fpack/1`) 桥接、AutoLens 区域/结构采集与混合 BM25 + 向量 RRF 记忆引擎（46 MCP 工具，0 warnings）。
> 2026-12-04 · r23 · [Windows 独立窗口浏览 MVP](#44-windows-独立窗口浏览-mvp)及交互补齐已交付，接续 [Windows 日用浏览](#45-windows-日用浏览与并行依赖) 与 [扩展体系与双内核 DevTools](#47-扩展体系ape-宿主与双内核-devtools-路线)。路线正文维护在 AutoScape 仓。[AutoScape 001](../../plans/archived/001-autoscape-auto-shell.md) 已交付 `.at` 七区浏览器外壳与独立/AutoOS 双入口，规范见 [Auto 外壳规范](../../specs/auto-shell.md)。[AutoLang 1138](../../../../auto-lang/docs/plans/archive/1138-autoscape-independent-app-migration.md) 已完成应用源码推送，公开冷构建待固定依赖可获取。[AutoOS 077](../../../../auto-os/docs/plans/077-autoscape-native-app.md) 已验证本地原生应用接入。[AGE 1099](../../../../auto-lang/docs/plans/archive/1099-age-av-mixed-showcase.md) 已归档，混合 Gallery 按其已验边界和实际 SDK 版本另行验接入。实施顺序见 §4.2–§4.7。
> 上位：[Design31](../31-autoscape-autoweb.md)、[原生 Gallery 设计](autoscape-native-gallery.md)、[扩展体系与 DevTools 设计](../autoscape/extensions-and-devtools.md)、[APE 交付路线](../../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md)。各 Plan §5–8 为任务/验收权威，本路线只组织依赖与完成边界。

## 1. 命名与范围

用户确定框架总名为 **Auto Scape Engine（ASE）**，涵盖应用解析与装载、前台会话/导航/嵌入、后台服务绑定及其运行生命周期。**AutoScape** 保留为浏览器产品名。ACE、AGE、ASE 可作为三条引擎线并称，但不表示三者具有相同成熟度或必须同时签章。

| 名称 | 归属 |
|---|---|
| ACE | 受检语言编译、执行、制品与公共宿主基础 |
| AGE / AutoUI | UI/2D/3D 呈现、布局输入与设备资源；实际能力按各 owner 合同 |
| ASE | 复用 ACE/AGE/通信/安装能力，组织应用身份、Provider、Realm/Session、AutoFrame、前后台绑定与生命周期 |
| AutoScape | 消费 ASE 的浏览器产品；Gallery 是首个应用访问场景 |
| AutoWeb | Design31 的网络应用交付及服务设计。`autoweb://` 仅指已交原型的兼容入口。 |
| auto-web | 现有服务框架仓，提供 ASE 可消费的服务/HTTP 能力；不更名，不被 ASE 重新实现 |

原文 AutoWeb Runtime 对应 ASE 内的共享应用运行时职责，本文新增总称而非全仓机械重命名。ASE 不成为另一套编译器、UI 引擎、RPC 框架或包管理器。本轮不创建独立 ASE 仓；M0 用语言仓独立实验 workspace 与 UI owner 的薄适配器验证，未来仓界单独决定。

## 2. M0 的三个递进成果

| 切片 | 回答的问题 | 可以宣称 | 不能宣称 |
|---|---|---|---|
| M0-H 无窗口加载实验 | 稳定 app 身份能否选择独立源码并走当前 ACE 公共执行链 | Resolver＋真实 AV 一次执行；错误/编辑/重新执行有记录 | 可视浏览器、持久 AppSession、UI/服务/GPU 接线完成 |
| M0-T 两页文字浏览器 | 两份独立 AutoUI 源能否经 ACE 显示到可切换的公共视口 | 原生验证宿主内，A/B文字、重新打开/关闭、失败与导航代次成立 | 按钮业务状态、保留会话、全 Gallery、AGE 混合图形完成 |
| M0-I 交互会话原型 | 业务状态、视口与执行实例能否独立管理 | 双 Counter 的真实输入、保留/关闭重开、同 app 双会话隔离与资源回收 | 后端本地绑定、持久化/休眠恢复、网络沙箱、全产品发行完成 |

**M0 最终完成以 M0-I 为终点，包含已验 M0-H/M0-T 与现状基线，不能仅凭 Resolver 或文字首窗签 M0。** 首平台为 Windows x64，可信本地应用、一个原生窗口、至多两个存活应用会话；生命周期控制预算是实验 profile，不是未来产品上限。暂不承诺零尺寸、DPI/IME/弹层全能力；实际使用的文字与按钮输入、有效 resize、焦点转移和销毁后旧事件必须验证。

当前可视/交互原型已经存在；1023原收据曾记M0完成，但其观察口没有排除同owner内部的历史重放（2026-11-19更正）。**2026-11-20：1106已交付修复**——引擎重接AV增量事件会话（一次编译/独立状态根/每事件恰一次handler派发/读取零派发/卸载释放），执行层oracle与同owner重放/重建/getter负控闭合M0-SESSION无重放子门（`D-ASE-1023-REPLAY` closed，合同见[组件事件会话](../../../../auto-lang/docs/specs/ace-migration/component-event-sessions.md)）；1023行为/窗口证据保留。

M0 不切换现有 Gallery 默认入口，不启动专用 HTTP 服务，不修改旧演示业务以制造可比收益。单原生验证宿主可由 Rust/Iced 提供控制按钮，但子应用文字/计数业务必须来自普通 Auto 源与 ACE，不能由 Rust 或旧 VM 代算。这里是验证工具，尚非完整 AutoUI 编写的浏览器产品。

## 3. M0 与后继计划

| Plan | 独立交付 | 当前状态 | 后继消费与进入条件 |
|---|---|---|---|
| [1020：基线与接口就绪调查](../../../../auto-lang/docs/plans/archive/1020-ase-m0-baseline-and-interface-readiness.md) | 历史 Gallery 路径/实测与接口调查 | 已归档8/8，不重开 | 旧版本基线只证明当时结果；未来性能对照另测适用版本 |
| [1021：Resolver 与无窗口 AV](../../../../auto-lang/docs/plans/archive/1021-ase-m0-resolver-and-headless-av.md) | 两身份解析、真实AV冷执行、拒绝与编辑恢复 | 已归档9/9，不重做 | 后续在专属树消费当前ACE时，定向复验现有完整`cargo t ase-m0`；由1022/T-01负责，不回写1021完成记录 |
| [1022：文字浏览器与公共嵌入](../../../../auto-lang/docs/plans/archive/1022-ase-m0-text-browser-and-embedding.md) | Node A/B文字、同宿主frame切换/关闭，1021当前兼容复验 | 已归档9/9，保持交付身份 | 实际消费Spec与收据可复用，未承诺页内业务增量执行 |
| [1023：交互会话与M0验收](../../../../auto-lang/docs/plans/archive/1023-ase-m0-interactive-sessions-and-acceptance.md) | 双应用对象、3/7行为、同app隔离、代次/限额/关闭与UI差量 | 已归档10/10，原收据及更正保留 | 增量执行与状态根释放子门以1106证据为准 |
| [1106：真实增量事件与验收修复](../../../../auto-lang/docs/plans/archive/1106-ase-incremental-event-sessions-and-replay-audit-repair.md) | 保留受检程序/模型、仅执行新handler、执行层反例与闭合收据 | 已归档 10/10（2026-11-20） | 交付、冻结组与预存红详见归档 §9；1023 子门按证据恢复 |
| [1109：原生 Clock 页签生命周期](../../../../auto-lang/docs/plans/archive/1109-ase-clock-tab-lifecycle.md) | 原生同窗 Clock＋Counter，隐藏停更、切回校时、关闭撤销 | 已归档 7/7（2026-11-20） | [可见页签定时规范](../../../../auto-lang/docs/specs/ase/visible-tab-timers.md)记录单槽唤醒、真实 AV 派发及关闭释放 |
| [1111：本地 Todo 服务绑定](../../../../auto-lang/docs/plans/archive/1111-ase-local-todo-service.md) | 无窗口、真实 013 后端，typed 调用、按需激活、租约与零 demo listener | 已归档 7/7（2026-11-23） | [本地绑定规范](../../../../auto-lang/docs/specs/ase/local-service-binding.md)记录 Realm 复用、首次请求激活和末租约回收 |
| [1112：原生 Todo 页签与持久化](../../../../auto-lang/docs/plans/archive/1112-ase-native-todo-and-persistence.md) | 同源原生 013、真实重启恢复、可比的 Gallery 成本数据 | 已归档 8/8（2026-11-23） | [原生 Todo 持久化规范](../../../../auto-lang/docs/specs/ase/native-todo-persistence.md)记录独立验证窗口中的真实输入、共享 Store、typed 完成和显式数据根 |
| [1118：本地浏览器七区外壳](../../../../auto-lang/docs/plans/archive/1118-autoscape-native-browser-shell.md) | Windows 真窗用 Counter、Clock、Gallery 验地址栏、历史、收藏及导航生命周期 | 已归档 8/8（2026-11-22） | [本地浏览器外壳规范](../../../../auto-lang/docs/specs/ase/local-browser-shell.md)记录公共导航、取消和视口；真窗自动面已验，物理输入和真人走查按原收据 |
| [1119：HTTPS 只读访问](../../../../auto-lang/docs/plans/archive/1119-autoweb-https-readonly-navigation.md) | 真实 HTTPS 与 `autoweb://`、部署描述、原生 AutoDown 文档、条件缓存及取消 | 已归档 8/8（2026-11-23） | [HTTPS 只读导航规范](../../../../auto-lang/docs/specs/ase/autoweb-https-readonly.md)记录 Windows TLS、只读准入、`304` 复验和取消边界。远程制品与业务服务按后继合同 |
| [1128：AutoScape 原生 Gallery 首批整合](../../../../auto-lang/docs/plans/archive/1128-autoscape-native-gallery-first-integration.md) | 七区同窗打开原 013 Todo、按需装载、持久化和真实教程/源码版本核验 | 已归档 8/8（2026-11-25） | [原生 Gallery 整合规范](../../../../auto-lang/docs/specs/ase/native-gallery-integration.md)记录三项冻结登记、懒准备计量、包视图输入、显式根跨进程重启与修订核验负控。全目录与混合样例按后继合同 |
| [1138：AutoScape 独立应用迁移](../../../../auto-lang/docs/plans/archive/1138-autoscape-independent-app-migration.md) | 独立仓承接启动入口与七区产品界面，锁定现有 ACE/AGE 依赖并复验 Gallery 与 HTTPS | 已归档（status: archived / delivered） | 独立仓迁移已交付并归档；旧入口保留作过渡参照 |
| [AutoScape 001：外壳 Auto 化](../../plans/archived/001-autoscape-auto-shell.md) | `.at` 七区浏览器外壳、ACE/AV 派发、`<outlet>` 视口挂载与独立/AutoOS 双入口 | 已交付归档 6/6（2026-11-26） | [Auto 外壳规范](../../specs/auto-shell.md)记录 `.at`/ASE/宿主所有权、输入/聚焦/快捷键接缝与双模式入口；公开冷构建与 AutoOS pin 刷新待上游发布 |
| [AutoScape 002：浏览器顶部布局](../../plans/archived/002-browser-toolbar-layout.md) | 窗口内容首行页签，第二行导航与三点菜单 | 已归档 4/4（2026-11-26） | Windows 浅深主题、窄窗和 AutoOS 桌面协议已验 |
| [AutoScape 003：原生界面视觉适配](../../plans/archived/003-native-shell-visual-design.md) | 按生成参考图调整主题页签、工具栏、菜单、收藏/状态带及 Gallery 外观 | 已归档 5/5（2026-11-26） | [Auto 外壳规范](../../specs/auto-shell.md#2-七区与交互合同)记录页签/图标/菜单/收藏/状态带的视觉合同；浅深主题与窄窗真窗已验 |

既有 ASE 原型计划、规范和实验样例由 AutoLang 持有，UI 宿主实现归 AutoUI。AutoScape 仓维护 ASE/AutoScape 的设计、路线与新的浏览器产品计划，从 001 起独立编号。AutoOS 桌面、安装及组合侧的计划在 AutoOS 登记。

1020–1023 既有独审、落地和清理收据保留。1023 的 archived/r2/10-of-10 与追加更正记录分别追溯，1106 承载修复证据。实施、独审和清理遵同组专属工作树流程。

## 4. 与 ACE / AGE M2 的实施顺序

当前依据为 [M2-A认证](../../../../auto-lang/docs/specs/ace-migration/m2-certification.md)、[UI已交规范](../../../../auto-lang/docs/specs/ace-migration/m2-autoui.md)、[会话规范](../../../../auto-lang/docs/specs/ace-migration/m2-sessions.md)、[执行前门](../../../../auto-lang/docs/specs/ace-migration/m2-facade.md)及原owner交付收据。M2A-08已成立；967/968/969/970/978/979已归档，980已交HELLO、STATE与MIN-A-UI，完整UI/Widgets/产品及AC/A2R余量仍按B波关闭。原r1关于它们尚为草案的观察只作历史，不再用于排程。

### 4.1 已交接口与不能代替的事实

| 正式来源 | 已交可复用面 | ASE仍须验证/边界 |
|---|---|---|
| 1021、960 | `compile_package_product`→`PackageAvTarget::cold/run_value`无窗口冷执行 | 1022已在其交付树定向复验；后续真实输入/依赖变化才补验，不重做历史调查 |
| 967/F0、969/E0、978/B0及归档扩面 | 受检FFI、`run_ace`/显式授权与结果分态、最小宿主闭包 | 只消费适用profile；E0一次执行不代持久UI模型，不要求完成所有发行/退役 |
| 979/H0与Schema、980/HELLO、1022 | Node文本/真实AV窗口及ASE单宿主frame | 复用已交路径，widget只为显式兼容，不另做文字浏览器 |
| 980/MIN-A-UI、1023、1106 | `NodeDesktopBridge`、`ui_open/ui_apply_*/ui_poll_event/ui_close`、typed 队列、选中车道和真实 AV 增量会话 | 1109 验显式定时事件、可见代次和撤销；沿用选中车道与执行层观察 |
| 968、970 | 公共调度/取消、`ace_session_create/op`与单owner、变量携带/关闭 | 970参考宿主限scalar int/bool、携带与恢复有具体机制，不证明任意Node对象图或UI会话已接入 |
| 981/980 当前事件消费 | 无参与已交载荷支持以正式 Spec 和源码为准 | M0 Counter 用 Inc/Dec/Reset；1109 的整数 Tick 走真实 typed 派发，接线已在原生窗和 AV 审计验证 |
| [AutoUI 105 归档](../../../../auto-ui/docs/plans/archived/105-autoui-u03-local-interactive-apps-av-vue.md)、1112 | 105 验了原 013 装载和 `ToggleAll`；1112 r2 补齐共享 Store、原生交互及本地 typed 回传 | 1128 消费 1112 落地后的真实包宿主和原生输入，验证七区入口 |
| 1118、1119 | 本地七区导航及只读 HTTPS AutoDown 已交。网络结果按页签和代次提交，缓存限当前会话 | 1128 接入 Todo、目录与真实教程/源码。远程执行、认证和服务调用保留各自进入条件 |

### 4.2 现在的实施排序

| 上游前沿 | ASE 排程 | 不新增的等待 |
|---|---|---|
| 1020–1023 和 1106 已交 | 双 Counter 原型与执行层审计作为后继基线 | 原 M0 验收收据按适用版本复用 |
| 1109 已交 | 原生 Clock 定时、可见代次、切回校时和释放已验，结束 ASG-09 的 Clock 子项 | 自动真窗证据已落，物理前台/真人档沿原收据 |
| 1118 → 1119 已完成 | 七区外壳正式交付后完成 HTTPS 只读导航，保留相同地址栏、历史、收藏和内容区 | 对应归档和已验规范作为后继起点 |
| 1111 → 1112 已完成 | 013 服务绑定、共享 Realm、原生 Todo 与真实重启恢复均已验收 | 1128 沿已交包视口、原生输入和数据根合同整合 |
| 1128 已归档 | 七区窗口内原 013 的真实包视图、文本输入、本地完成回传、三项目录/懒装载与教程/源码修订核验均已过档 | 消费已交 ACE AV、AGE/AutoUI 与 ASE 宿主接口。无需等待 1099、完整 M2 或 AutoOS 默认入口切换 |
| 1128 → 1138 | 七区界面、产品入口及浏览器回归已移入 `auto-stack/auto-scape`，共享 ACE/AGE 宿主继续由各自上游维护 | 新仓公开构建需要固定版本可获取 |
| 1138 → AutoScape 001 | Rust 外壳作为行为基线，先用 Counter/Clock 验 `.at` 外壳的地址提交、选中页变化和真实视口 | 以冻结 ACE/AGE 的实测输入、状态回传与宿主挂载接缝决定七区实施条件 |
| AutoScape 001 → 002 → 003 | 先交付 Auto 外壳与两行布局，再按参考图做视觉适配 | 003 从现有 ACE/AGE 固定版本开始核验原生样式能力 |
| AGE 1099 已归档 | 混合场景已验范围供后续 Gallery 样例接入 | 组合、区内输入、挂卸与 SDK 可用面按实际消费版本核验，001 先用已验本地样例 |
| Gallery 与浏览器后继 | 全目录、默认入口及远程制品/服务按各自合同进入 | 1128 验首批本地样例，混合样例和远程能力各按对应验收 |

图示只标关键交接，不省略上游原有依赖：

```mermaid
flowchart TD
    H[1020–1023 原生双 Counter 基线] --> D[1106 增量执行与状态释放 已交付]
    D --> C[1109 原生 Clock 页签已交付]
    U[980/981 已交 AV 与 UI 接缝] --> C
    C --> T[1111 本地 Todo 绑定 已归档]
    C --> L[1118 本地浏览器外壳 已归档]
    L --> N[1119 HTTPS 只读访问 已归档]
    B[AutoUI 105 已交 013 AV 基础] --> P[1112 原生 Todo 与持久化 已归档]
    T --> P
    S[973/1064 AV 存储接缝] --> P
    N --> Q[1128 原生 Gallery 首批整合 已归档]
    P --> Q
    Q --> R[1138 独立应用已推送]
    R --> A[AutoScape 001 外壳 Auto 化 已归档]
    A --> S2[AutoScape 002 顶部布局 已归档]
    S2 --> S3[AutoScape 003 原生界面视觉适配 已归档]
    G[AGE 1099 混合场景 已归档] --> M[按消费版本验收混合样例]
    Q --> M
```

没有“ASE 全部完成→ACE/AGE 才验收”的反向依赖。需要的最小公共能力在原967–981中交付，本批只实现消费适配和验证工具；发现需要扩展上游语义时修订原owner合同，不能在ASE复制实现。冻结已审分支仅在原合同允许时供准备，正式验收仍取已落地来源，不能借新集成分支跳过门。

### 4.3 网络访问首批可行性验证

003 已交付的 Auto 外壳作为共同基线。地址语义见 [Design31 §4.1](../31-autoscape-autoweb.md#41-scheme-分工) 和 [网络访问设计](../autoscape/autoweb-service-protocol.md)。`app://` 打开本地或远程应用，远程可交付 Auto 源码包和 ACE 字节码包。`add://` 直接读取 HTTPS 的 AutoDown 正文。普通网页由系统 WebView 显示，确认的 HTTPS AutoDown 响应可由原生视口渲染。历史兼容保留 1119 的证据和旧入口。

| 计划 | 已归档结论 | 后继 |
|---|---|---|
| [004 · Windows 系统 WebView](../../plans/archived/004-system-webview-feasibility.md) | 独立窗 WebView2 Evergreen 已通过网页、输入、导航和退出探针。普通网页仍需探针开关，网页子 HWND 会遮挡重叠的菜单。 | 008 推进默认路径，解决普通 URL、菜单和混合历史。 |
| [005 · AutoOS 虚拟桌面合成](../../plans/archived/005-autoos-webview-composition-feasibility.md) | 已通过代理表面探针。真实网页同窗在当前 AutoOS/AutoUI 公共接口上受阻，缺外部表面、层级裁剪、输入和收口接缝。 | 按归档 G-01–G-04 与 [AutoOS 075](../../../../auto-os/docs/plans/archive/075-ace-age-single-window-desktop-composition.md) 的实际交付明确共享合成接口。在 AutoOS/AutoUI 分线并行推进。 |
| [006 · ADD 直读 AutoDown](../../plans/archived/006-add-autodown-document-feasibility.md) | `add://` 一次 HTTPS 请求后原生渲染，WebView2 探针能将普通 HTTPS 的同一次 AutoDown 响应交原生视图，旧收藏兼容已验。 | 008 将单响应转交、直接文档及旧收藏接入默认浏览和混合历史。 |
| [007 · 远程应用包](../../plans/archived/007-remote-app-package-feasibility.md) | 受信回环 TLS 的源码包可打开真实交互会话。ACE 字节码下载与验证已验，装载 AGE 会话仍受阻。 | 源码分发、ACE/AGE 字节码装载和公网准入各按其接口推进。 |

### 4.4 Windows 独立窗口浏览 MVP

| 计划 | 交付结果 |
|---|---|
| [008 · Windows 独立窗口浏览 MVP](../../plans/archived/008-windows-standalone-browser-mvp.md) | 默认惰性 WebView2、标准 URL 解析、菜单覆盖与应用、文档和网站的混合历史均已交付。 |
| [009 · 网页新页签](../../plans/archived/009-webview-new-tab-and-context-menu.md) | 网页新窗口请求和链接右键动作进入 AutoScape 新页签。 |
| [010 · 新页签及地址栏](../../plans/archived/010-blank-new-tab-tab-height-and-omnibox.md) | 首签 Gallery、新页签 `about:blank`、协议图标和裸域名补全。 |
| [011 · 独立窗口控制](../../plans/archived/011-frameless-titlebar-and-window-controls.md) | Windows 一体化标题栏、窗口按钮、拖拽与缩放。 |
| [012 · 地址栏聚焦与输入](../../plans/archived/012-omnibox-focus-select-all-and-auto-input-shift.md) | 地址栏聚焦与 `Ctrl+L` 全选，修复 CUAS Shift 切换。 |
| [013 · Windows 浏览会话恢复与故障隔离](../../plans/archived/013-browser-session-recovery.md) | 会话快照与单写入者锁、显式恢复/放弃、后台页签惰性装载；WebView2 进程故障隔离、重试与环境重建。 |

### 4.5 Windows 日用浏览与并行依赖

[013 · Windows 浏览会话恢复与故障隔离](../../plans/archived/013-browser-session-recovery.md) 已归档，交付正常与异常重启后的页签快照、Gallery 上的显式恢复/放弃、后台页签惰性装载，以及 WebView2 进程故障隔离与重试。

[014 · Windows 浏览历史](../../plans/archived/014-browsing-history.md) 已归档，交付独立于会话快照的全局访问记录与原生历史页（`app://auto.history/`），覆盖三点菜单与 `Ctrl+H` 入口、查询、按原路由重开、删除与确认清空及跨重启持久化。

[AutoScape 015](../../plans/archived/015-browser-download-handoff.md) 与 [GET-007](../../../../auto-get/docs/plans/archived/007-browser-download-handoff.md) 已归档，交付 WebView2 下载候选、用户确认、幂等交接、继续浏览器下载与交接恢复。生产托管与受管身份基础见 [GET-004](../../../../auto-get/docs/plans/archived/004-desktop-hosting-provider.md)、[OS-082](../../../../auto-os/docs/plans/archive/082-auto-get-explorer-desktop-integration.md) 和 [OS-083](../../../../auto-os/docs/plans/archived/083-autoscape-autosget-handoff-consumer.md)。当前 `pac.at` 已声明 AutoGet 服务依赖。前置安全核验 `OS082-DAEMON-IDENTITY` 已于 2026-12-02 关闭（AutoUI PLAN-141，见 [DEBTS · OS-082](../../../../auto-os/docs/plans/DEBTS.md) 关闭实证 V-01–V-04，含真实 `auto-scape.exe` 交接下载验证）；下游生产托管消费的剩余条件是使用包含该修复的 AutoUI/AutoOS 及刷新至 `auto-get >= c3ff7e2` 的 `downloads-service.exe` 发布件，并复核 `fp-policy.json` 三主体配置。真实桌面外壳（`ui-desktop.exe`）物理鼠标聚焦/点击整链复核仍待可交互桌面会话。

| 后续计划 | 状态与实施顺序 |
|---|---|
| [016 · Windows 网页站点权限](../../plans/archived/016-site-permissions.md) | 已归档。交付独立窗 WebView2 权限提示、按站点管理和失效请求收口。 |
| [017 · AutoGet 下载交接的界面与生产验收](../../plans/archived/017-download-product-integration.md) | 已归档（2026-12-03 r2）。交付下载快速面板原生浮层、凭据只发担保进程、提交/打开桌面协议与回退浏览器下载，V-01–V-07 复跑通过；前置服务身份核验后续已由 AutoUI PLAN-141 关闭。外部边界：真实桌面物理鼠标点击整链待可交互桌面会话复核。 |
| [018 · Windows 可安装预览版](../../plans/archived/018-windows-installable-preview.md) | 已归档（2026-12-03）。交付 Inno Setup 每用户安装器、载荷清单与真实安装/升级/卸载验收（按用户批准的变通方案在本机完成并剥离工具链 PATH 验证）。遗留发布前边界：裸机缺 VC++/WebView2 的在线下载与 UAC 提权分支未实测、安装包未代码签名。 |
| [019 · Windows 浏览数据与隐私管理](../../plans/archived/019-browsing-data-privacy.md) | 已归档。交付按站点清除 Cookies 与站点存储、按 profile 清除网页缓存的原生面板；Cookie 按主机、存储按来源（含端口）、缓存按 profile，各有实测边界。 |
| [020 · Windows 内建代理与自动切换可行性](../../plans/archived/020-browser-proxy-feasibility.md) | 已归档（2026-12-08）。WebView2 `158.0.4370.61` 实证直连/SOCKS5/HTTP/PAC、PAC 不可达静默回退直连风险、`0x8007139F` 同 UDF 冲突与 `BrowserProcessExited`（6.55s）重建后 Cookie 保留及下载归属；确定 Phase 2 宿主托管代理 + 重建方案。 |

### 4.6 现有设计的剩余范围

| 设计项 | 现状与进入条件 |
|---|---|
| AutoOS 虚拟桌面内的普通网页 | [005](../../plans/archived/005-autoos-webview-composition-feasibility.md) 已定位外部表面、裁剪、输入与收口接缝。AutoOS/AutoUI 可并行立接口任务，真实同窗等待可消费接口，随后复验遮挡、IME、焦点与关闭。 |
| 远程 `app://` | [007](../../plans/archived/007-remote-app-package-feasibility.md) 证实受信源码包路径；[024](../../plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md) 已交付 ACE→AGE 纯 ABC 零源码编译远程挂载接缝与 Tier 2 扩展宿主进程隔离；[030](../../plans/archived/030-public-app-sandbox-and-remote-services.md) 已交付安全沙箱、Ed25519 发布者验签、网络执行隔离、`AppCacheManager` 缓存配额/更新检测与 `RemoteServiceBinding` 租约原语。剩余未立项项为公网生产托管/上线、可写远程服务绑定的生产接入与公网真网验收，沿 [访问设计](../autoscape/autoweb-service-protocol.md) 增量推进。 |
| 原生 Gallery 扩面 | 首批 Counter、Clock、Todo 已验。完整目录、混合样例的组合与输入证据、各 demo 教程/源码版本对应及旧默认入口切换按 [Gallery 设计](autoscape-native-gallery.md) 分批验收。 |
| 更多浏览器用法与发行 | 多窗口与会话范围、站点数据管理、地址栏建议、其他系统端的具体产品范围和优先级仍需后续确定。站点数据首批见 019；扩展体系（APE 宿主）与双内核 DevTools 架构及分期路线见 §4.7 与 [扩展体系与 DevTools 设计](../autoscape/extensions-and-devtools.md)。Windows 预览版先有 018 的独立安装合同。 |

### 4.7 扩展体系（APE 宿主）与双内核 DevTools 路线

上游 [Design 70 · Auto Plugin Engine](../../../../auto-lang/docs/design/70-auto-plugin-engine.md) 与 [APE 交付路线图](../../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md)（Wave I–V 及 [PLAN-1227](../../../../auto-lang/docs/plans/archive/1227-ape-product-last-mile-e2e.md)）已交付多贡献包 `.apepkg`、按需激活、能力门控、常驻安全点热更、`ui.panel/v1`/`ui.status/v1`/`ui.settings/v1`、通用宿主 SDK 及 [APE 宿主规范](../../../../auto-lang/docs/specs/ace-migration/ape-host.md)。AutoScape 原生直跑 `ace-av-core` + `auto-ape`（开发 `.at`、发布签名 `.abc`，零 WASM 损耗），按 [扩展体系与 DevTools 设计](../autoscape/extensions-and-devtools.md) 分四阶段推进，具体计划将在 `auto-scape` 仓按 `PLAN-021+` 独立编号立项：

| 候选阶段 | 目标与范围 | 进入条件与并行关系 |
|---|---|---|
| **Phase 1 · APE 宿主接入与双页签切片** | [021](../../plans/archived/021-autoscape-ape-host-phase1.md) 已归档（2026-12-08）。`auto-scape` 接入 `auto-ape`（`av`）与 `AutoscapeApeHost`，落实三层解耦、后台 AV 工作线程与 `ShellAppKind::ApeToolTab` 双原生工具页签（独立状态、共享设置、单页回收、超预算保留上一正常帧）。 | 已归档（[021](../../plans/archived/021-autoscape-ape-host-phase1.md)）。 |
| **Phase 2 · `browser.proxy` 原语与 Proxy 工具插件** | [022](../../plans/archived/022-browser-proxy-primitive-and-ape-plugin.md) 已归档（2026-12-08）。交付 `ProxyManager` + `LocalPacServer` 宿主原语、`"browser.proxy"` 权限门控、故障保留上一有效策略与撤权自动回退，并在真实 WebView2 实证 APE Proxy 插件驱动分流及同 UDF 重建。 | 已归档（[022](../../plans/archived/022-browser-proxy-primitive-and-ape-plugin.md)）。 |
| **Phase 3 · ADP 协议与双内核 DevTools 插件** | [023](../../plans/archived/023-adp-and-dual-kernel-devtools.md) 已归档（2026-12-08）。交付 `adp/v1` 六大原生诊断域（Elements/Console/State/Network/Profiler/Application）、`"browser.devtools"` 权限门控、双内核分流路由及 WebView2 `OpenDevToolsWindow()` 实测验证。 | 已归档（[023](../../plans/archived/023-adp-and-dual-kernel-devtools.md)）。 |
| **Phase 4 · 硬崩溃进程隔离与纯 ABC 远程应用** | [024](../../plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md) 已归档（2026-12-08）。交付 Tier 2 独立扩展宿主进程（`auto-scape --ape-ext-host`、跨进程故障保留 `last_good_view` 并递增 `epoch` 重启恢复），并跨仓打通 [007](../../plans/archived/007-remote-app-package-feasibility.md) 的 ACE→AGE 纯 ABC 零源码编译远程 `app://` 挂载接缝。 | 已归档（[024](../../plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md)）；Phase 1–4 全部闭环。 |

### 4.8 日用打磨、ZeroOmega 代理与 WebView2 性能演进（PLAN-049 ~ PLAN-057）

| 计划 | 目标与范围 | 状态 |
|---|---|---|
| **PLAN-049 · GUI 子系统、图标、页签与加载体验** | `#![windows_subsystem = "windows"]` + CLI `AttachConsole`、多分辨率 `.ico`（PE + `WM_SETICON` + 标题栏 Logo）、页签视觉宽度截断（`...` + `\u{EE03}` hint）且固定 `×`、收藏栏默认仅新标签页/首页显示、实时 pending URL 与动态“加载中”主视图。 | 已归档 |
| **PLAN-050 · 完整内建代理与 HTTPS→SOCKS5 开关** | `ProxyConfig::ProtocolMap`（支持 `https=socks5://host:port`）、总开关记忆上次策略、WebView2 与 `reqwest` 同策略联动、工具栏代理徽章与快捷开关。 | 已归档 |
| **PLAN-051 · ZeroOmega APE 插件完全复刻** | 官方插件 `plugins/zero-omega/`（`ape.plugin/v2` + `browser.proxy`）：Direct/System/Fixed/PAC/Switch/RuleList/Virtual 全情景模式、AutoProxy 列表解析、URL 匹配测试器、一键添加条件、标准 ZeroOmega `.bak` JSON 导入导出与撤权回退。 | 已归档 |
| **PLAN-052 · WebView2 在线代理切换修复** | 修复 `0x8007139F` 同 UDF 锁竞态与自动重载、SOCKS5 下 `--disable-quic` 与远端 DNS `--host-resolver-rules`、代理协议前缀容错与 ZeroOmega 端口同步。见 [052](../../plans/archive/052-fix-webview2-live-proxy-rebuild-and-socks5.md)。 | 已归档 |
| **PLAN-053 · 状态栏布局、失败 URL 保留与代理协议自识别** | 状态栏文本宽度约束与按钮不再被挤出、导航失败保留待编辑 URL、本地代理协议自动检测。见 [053](../../plans/archive/053-status-bar-layout-and-proxy-protocol-autodetect.md)。 | 已归档 |
| **PLAN-054 · 统一设置页与默认 SOCKS5 代理** | 代理/扩展/浏览数据/站点权限改为统一设置页签（Chrome 风格，消除全屏遮罩遮挡网页），默认代理收敛为 `socks5://127.0.0.1:10808`。见 [054](../../plans/archive/054-unified-settings-tab-and-default-socks5-proxy.md)。 | 已归档 |
| **PLAN-055 · 页签整体悬停高亮** | 页签标题去掉内层嵌套小框，整颗 pill（含 `×`）统一 hover 高亮。见 [055](../../plans/archive/055-tab-whole-pill-hover-highlight.md)。 | 已归档 |
| **PLAN-056 · WebView2 流式渐进加载** | `ContentLoading` 即揭示 WebView2（保留 AutoDown/错误/加载前视图合同）、预热 1 个备用控制器并按 `env_generation` 缓存 `audit_profile`、精准 `WebResourceRequested` 过滤与跳过非顶层响应处理、默认背景色跟随主题。见 [056](../../plans/archive/056-webview2-progressive-streaming-load.md)。 | 已归档 |
| **PLAN-057 · 切页卡顿与 GUI 线程证据去每拍化** | 证据快照改为消费者按需拉取并跨线程缓存、诊断数组有界化、`SetBounds`/`SetIsVisible` 变化下发、`SetZoomFactor` 去重。见 [057](../../plans/archived/057-webview2-ui-thread-evidence-and-switch-lag.md)。 | 已归档 |
| **PLAN-057 后续直接合入优化** | 事件驱动唤醒 + 自适应/空闲 ShellTick（消除空闲 20ms tick 固定 CPU 地板及多窗口线性叠加）与快捷键提取懒编译（`417fead`、`2cfbdda`）。 | 已合入 `main` |

### 4.9 未立项增量与性能/测试技术债（2026-12-22 盘点登记）

| 项目 | 现状与关闭方向 | 状态 |
|---|---|---|
| 启动期 `sync_from_host` 逐个懒编译 `Sync*` 处理器 | **已修复（2026-12-22）**。根因实证：共享持久缓存 `%LOCALAPPDATA%\auto-lang\ace-widget-cache` 达 256MiB 命名空间预算上限（无 root 旧包块累积且无人调用 GC），导致 bridge 与 47 个懒 handler 的缓存包每次写入均 `resource exhausted`、每次启动全量冷编译。`auto-lang` 修复：写入遇命名空间预算满时按 store 根目录隔离触发后台异步 GC（主线程不阻塞、GC 期间同 store 写入快速跳过），并为 `artifacts(payload_chunk)` 补索引消除 GC 级联/清理的 O(N²) 全表扫描。实测同机热启动 bridge HIT（约 80ms）+ 47 个 handler 全部 CACHE-HIT（合计约 0.1–0.25s），0 次冷编译、0 次保存失败。 | 已完成 |
| 桌面合成与非默认窗口残留固定 20ms tick | **非默认 `AutoscapeWindow` 已修复（2026-12-22）**：`tick_interval_ms` 由硬编码 `Some(20)` 改为复用 `shell_tick_interval_ms(override_ms)`（空闲 200ms / Clock 100ms / 忙 20ms），新增 `tests/autoscape_window_tick_policy.rs` 覆盖。桌面端 `AutoscapeAutoWindow` 原本已走自适应间隔；AutoOS 虚拟桌面同窗真实合成接口 `desktop_composition_seam_missing` 仍属 §4.6 跨仓未立项范围。 | 已完成（AutoOS 合成接缝见 §4.6） |
| 测试基线与并行稳定性 | **已修复（2026-12-22）**：① 根因级修复上游 `ui980` 并行串会话（`auto-ui 4c8591678`：`ui_apply_*` FFI 无 session 参数、读全局 `h.current` 导致并行宿主 open/apply 写错会话报 `BAD_SLOT(-3)`，改为线程本地当前会话优先 + 桥接入口显式 `select_host_session`）；② 测试内 `push_event` 改为按会话定向 `push_session_event`（7 处）；③ `p025` 消除单步导航/查找假设改为带诊断的有界墙钟等待；④ 真实窗口 WebView 测试共用 `tests/common/` 独占锁文件跨进程互斥（避免遮挡节流/焦点互抢），未用 180s 超时固定端口方案（实测 47821 被外部软件占用）；⑤ `p014_v01` 硬编码 `<10s` 调为 30s 防挂死上限并补诊断，`p014_v04` 菜单点击改为按命令实时矩形中心定位（不再写死第 7 行），`p008_v01a` 改为断言 `webview_created=false/live_controllers=0`；⑥ 顺带修复 `GetExtendedTcpTable` FFI `ulAf` 误声明 `u16`（应为 `u32`）导致的生产/测试下载身份核验恒失败。验证：`p025` 20 轮默认并行全过、`push_session_event` 套件连跑全过、`lib` 73/73、9 个集成套件 48/48 全过。 | 已完成 |
| DevTools `Sources` 与 AV 断点/步进 | `extensions-and-devtools.md` 中 Sources 维度写明“后续补 AV 断点与步进”；Phase 1–4 已交付六大诊断域基础，AV 断点/步进与 Sources 深度视图未单独立项。 | 未立项（后续候选） |
| AutoLens 外部 OCR / 视觉端点 | `src/autolens.rs` 当前 `live_ocr` 恒为 `false`（无外部 OCR/视觉端点配置），Design 35 仅要求诚实报告。接入真实 OCR/视觉服务为可选增量。 | 未立项（可选增量） |

## 5. 接口准入与研究截止点

每个接口进入实施前记录：主责仓/Plan/切片、版本/ABI/profile、落地SHA、实际验证入口和覆盖范围、关闭/取消语义、ASE消费点。以原Plan为权威，不在路线维护第二套完成勾选。frontmatter `depends_on` 表示涉及的Plan并集，局部消费前置由各Plan §5任务明确，不把切片描述误成整包已完成。

1022/1023已消费`NodeDesktopBridge`/公共宿主并形成原型；保留实际UI-FFI与frame证据，不把原HELLO字节事实等同UI效果。1106在同一公共owner上修底层执行接缝，不复制浏览器。Schema/profile/ABI变化仍使旧proof/缓存按规则MISS或拒绝，旧PASS不自动适用新闭包。

1021允许在孤立实验中直接消费已公开的 `PackageAvTarget` 等有限入口，只证明一次执行；不冒充未来969正式产品门面，也不承诺磁盘缓存命中零编译。迁入文字宿主后统一走E0及UI owner接口，不向产品输出永久低层依赖。

1022同窗frame已交，不重复比较；沿原架构继续禁止合并子应用源码/伪造旧VmBridge/另写renderer。上游Hello、frame嵌入与业务增量分别验，不能相互代替。

1023 的行为与窗口证据覆盖 3/7 隔离、关开归零、迟到拒绝和资源上界。1106 替换了原在线场景重放链。受检程序和每实例状态根保留在线，仅执行新事件的 handler，读回同一模型并通过 `ui_apply_*` 提交显示。运行时合同与执行次数以[组件事件会话规范](../../../../auto-lang/docs/specs/ace-migration/component-event-sessions.md)为准。

1109 已交付前台定时事件。验收同时对账时间唤醒、可见代次、真实 AV handler、frame 差量和资源释放。切回产生一条新的校时事件，隐藏时的旧工作没有业务或显示效果。采用 012 的数字时钟行为作为样例来源，原项目的完整 AV/A2Vue 迁移继续由 AutoUI PLAN-105 负责。标准为 [1109 §5–8](../../../../auto-lang/docs/plans/archive/1109-ase-clock-tab-lifecycle.md)。

013 Todo 的原后端为内存服务。1111 已验证本地绑定与服务生命周期；1112 使用同一业务交付原生 Store、视图及显式持久根。1128 验证七区入口的按需装载与重启恢复。性能对照按实际可比业务和拓扑计数，耐久写入成本单列。

## 6. M0 的完成与后续边界

| 门 | 最低实际结果 | 现值与关闭责任 |
|---|---|---|
| M0-BASE | 历史Gallery真实路径与版本化基线 | 1020历史交付保留，不冒当前性能 |
| M0-LOAD | 11/22/12、严格解析/拒绝/修复 | 1021及1022兼容复验保留 |
| M0-TEXT | 独立Node中英文本、同窗frame、改源/错态/迟到拒绝 | 1022正式交付保留 |
| M0-SESSION | 3/7隔离、归零/限额/迟到，并且热事件只运行新handler、读取/切回不重编/初始化/重放 | 1023外部行为保留；无重放与真实模型子门**1106已闭**（执行层oracle+负控，2026-11-20） |
| M0-CLOSE | 原型有效resize/焦点及原owner关闭证据，未来增量状态根/任务最后owner释放也需实证 | 原车道/对象证据保留；增量状态根释放（会话close/Drop+20轮对账）与修复独审/正式交付**1106已闭**（2026-11-20） |

1106 已关闭以上待修子门并落地相关规范。真人鼠标/键盘、完整 IME/DPI 等仍以原收据的待验证与排除范围为准。

1109 已交付 ASG-09 的 Clock 子项，1111/1112 已交付 Todo 本地服务与持久化，1118/1119 已交付本地浏览器外壳和 HTTPS 只读访问。1128 已交付并归档首批本地整合和 ASG-11 的 Todo 教程/源码版本对应（已验范围见 [规范](../../../../auto-lang/docs/specs/ase/native-gallery-integration.md)）。全量 Gallery、混合样例、Native/RQ 发行与远程应用依对应计划扩展。

M0测量报告分阶段编译/初始化/首交互、进程/线程/listener、资源与关闭走势，不预设无依据的速度倍数。新样例与复杂旧demo不可直接作总体提速对照；只比较相同业务的有效格。自动注入和人工原生输入分别记录，未执行/缺环境/pending不算PASS。

## 7. 本轮交付与下一动作

2026-11-12 r1 建路线，11-17 r2 刷新 M2-A 接口，11-19 的 1022/1023 形成可视交互原型；r3 增加 1106 修复计划，保留 1023 归档及验收更正。2026-11-20 r4–r7 依次记录 1106 落地、1109 交付，并登记 1111/1112、1118/1119。2026-11-23 r8 同步 1118/1119 归档，r9 同步 1111/1112 归档并登记 1128。2026-11-25 r10 记录 1128 首批整合过档（work 6/8、复审 pass、归档 8/8）与首批达成规范。

2026-11-25 r11 登记 1138 的独立应用源码迁移。r12 将正文迁入 AutoScape 仓，核对 AutoOS 077 与 AGE 1099 的状态，登记 [AutoScape 001](../../plans/archived/001-autoscape-auto-shell.md)。001 的第一道验收是独立原生窗口从 `.at` 地址栏打开 Counter，再开 Clock 并切回 Counter。混合 Gallery 接线按独立验证范围安排。

2026-11-26 r13 [AutoScape 001](../../plans/archived/001-autoscape-auto-shell.md) 交付并归档：七区 `.at` 外壳（`src/front/app.at` + `src/front/types.at`）经 ACE/AV 运行并与 `AutoscapeHost`、`<outlet>` 及独立/AutoOS 双入口接通，规范见 [Auto 外壳规范](../../specs/auto-shell.md)。

2026-11-26 r14 记录 [AutoScape 002](../../plans/archived/002-browser-toolbar-layout.md) 归档，以及 [AutoScape 003](../../plans/archived/003-native-shell-visual-design.md) 的界面参考和视觉适配草案。

2026-11-26 r15 [AutoScape 003](../../plans/archived/003-native-shell-visual-design.md) 交付并归档：冷蓝灰页签带、靛蓝活动标记、Lucide 线性工具栏、分组浮层、卡片内源码入口与贴底状态栏落地；浅深主题、常规/窄窗独立窗口和 AutoOS 桌面协议已验。规范见 [Auto 外壳规范](../../specs/auto-shell.md#2-七区与交互合同)。

2026-11-26 r16 确认本地及远程 `app://`、`add://` 文档和普通网页三类路径。新增 004–007 可行性计划，登记 AutoOS 075 的实际接口依赖。当前仅更新设计和路线，计划均待启动。

2026-11-27 r17 记录 004–007 归档与实际能力边界，登记 [008](../../plans/archived/008-windows-standalone-browser-mvp.md) 草案及 AutoOS 同窗、远程应用的并行依赖。本轮只更新文档与计划。

2026-11-27 r18 补记 008–012 的归档交付，登记 [013](../../plans/archived/013-browser-session-recovery.md) 草案与后续排程。2026-11-27 补记 013 归档交付。

2026-11-29 r19 登记 [014](../../plans/archived/014-browsing-history.md) 草案，核对 AutoGet 及 AutoOS 的生产依赖并更新后续下载排程。

2026-12-01 r20 核对 014、015 与 GET-007 归档，登记 016–018 草案、AutoGet 生产验收依赖和剩余设计范围。

2026-12-02 r21 核对 [019](../../plans/archived/019-browsing-data-privacy.md) 归档：浏览数据与隐私面板已交付并合入（`a883b69`）。017 的界面与身份客户端约束已交付，正式桌面联验按用户决定等 AutoUI / AutoOS；018 的载荷可离开源码运行，安装器与干净 Windows 验收按用户决定待释放。

2026-12-02 r22 登记 020 内建代理可行性草案，明确独立窗验证范围与原生代理界面的进入条件。

2026-12-04 r23 新增 [扩展体系与 DevTools 设计](../autoscape/extensions-and-devtools.md) 与 §4.7 分期路线（含 [APE 交付路线](../../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md) 指针），明确包/会话/视图三层解耦、AV/ABC 同进程到独立进程分级演进、Proxy 分层及双内核 ADP DevTools 定位，供后续在 AutoScape 仓单独立项实施。

2026-12-08 r24 完成 AutoScape APE Phase 1–4 全部落地归档：[021](../../plans/archived/021-autoscape-ape-host-phase1.md)（APE 宿主接入与双原生工具页签）、[022](../../plans/archived/022-browser-proxy-primitive-and-ape-plugin.md)（`browser.proxy` 与 Proxy 插件）、[023](../../plans/archived/023-adp-and-dual-kernel-devtools.md)（ADP 六大域与双内核 DevTools）、[024](../../plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md)（Tier 2 独立扩展宿主进程隔离 + ACE→AGE 纯 ABC 零源码编译远程 `app://` 挂载）。

2026-12-20 r25 新增 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../autoscape/32-daily-browser-and-ai-headless.md)，按三梯队七个独立计划推进：

| 梯队 | Plan | 状态 | 范围 |
|---|---|---|---|
| Tier 1A | [025 · 外壳产品化补齐、高频快捷键与日用浏览体验](../../plans/archived/025-shell-daily-browsing-and-ui-wiring.md) | 已归档 | Proxy/APE/DevTools UI 接入、全套快捷键、页内查找、页面缩放、撤销关闭页签、搜索引擎与地址栏联想 |
| Tier 1B | [026 · 页面输出、书签树、阅读模式与收口](../../plans/archived/026-export-bookmarks-reader-and-tabs.md) | 已归档 | PDF/文档导出、书签树与 HTML 导入导出、阅读模式、页签固定/分组/静音、PLAN-017/018 收口 |
| Tier 2A | [027 · ADP v2、CDP 桥接与 Headless 模式](../../plans/archived/027-adp-v2-cdp-bridge-and-headless.md) | 已归档 | 跨进程 JSON-RPC/WS 网关、WebView2 CDP 桥接、`--headless`、省流阻断与并发隔离上下文池 |
| Tier 2B | [028 · 内置 MCP Server 与 LLM 语义快照](../../plans/archived/028-mcp-server-semantic-snapshot-som-trace.md) | 已归档 | MCP 工具集、AXTree/VTree/BlockTree Ref ID 快照与 Diff、SoM 标注截屏、AutoDown 蒸馏、智能等待与 Trace |
| Tier 2C | [029 · AI 安全护栏、HITL 接管与 Copilot 插件](../../plans/archived/029-ai-guardrails-hitl-copilot-recorder.md) | 已归档 | 域名白名单/审批闸门/注入隔离、Live Handoff、官方 AI Copilot 侧边栏 APE 插件与录制回放 |
| Tier 3A | [030 · 公网 `app://` 安全沙箱与远程服务绑定](../../plans/archived/030-public-app-sandbox-and-remote-services.md) | 已归档 | 目录沙箱、SQLite、特权关闸、Ed25519 验签、缓存配额/换装 UI、远程 ServiceBinding |
| Tier 3B | [031 · 多窗口/无痕、`browser.netRequest` 与跨平台](../../plans/archived/031-multiwindow-netrequest-and-crossplatform.md) | 已归档 | 多窗口/InPrivate/多 Profile、扩展权限、内容拦截原语与广告拦截插件、`WebEngineBackend` 抽象 |

2026-12-20 r26 新增 [Design 33 · 超越 Chrome 的五波结构性演进设计](../autoscape/33-surpass-chrome-evolution.md)，按五个独立计划推进：

| 波次 | Plan | 状态 | 范围 |
|---|---|---|---|
| Wave 1 | [032 · 工作区、分屏、命令面板与智能休眠](../../plans/archived/032-workspaces-splitview-palette-hibernation.md) | 已归档 | 工作区持久化、双栏分屏、`Ctrl+K` 模糊命令面板、智能页签休眠与零警告治理 |
| Wave 2 | [033 · 实时隐私护盾、HTTPS-Only 与真拦截](../../plans/archived/033-privacy-shield-https-and-live-netrequest.md) | 已归档 | URL 追踪参数剥离、HTTPS-Only（豁免回环）、指纹防御、WebView2 `netRequest` 真阻断 |
| Wave 3 | [034 · 本地零知识凭据库、TOTP 与加密同步](../../plans/archived/034-zero-knowledge-vault-totp-and-sync.md) | 已归档 | RFC 4231 HMAC-SHA256、PBKDF2 AEAD、RFC 6238 TOTP、严格源隔离、AI 零泄漏、便携加密同步 |
| Wave 4 | [035 · 本地多语言语义页面记忆与跨页签 RAG](../../plans/archived/035-local-page-memory-and-cross-tab-rag.md) | 已归档 | 中英文 BM25 分块检索、InPrivate/敏感页豁免、按域遗忘、`Ctrl+K` 知识检索、跨页签合成 |
| Wave 5 | [036 · 多 Agent 并发工作流与实时 Copilot UI](../../plans/archived/036-multi-agent-workflow-and-copilot-ui.md) | 已归档 | 有界并发编排、护栏/HITL 联动、AutoDown 压缩入库、`.at` AI Copilot 侧栏与全量回归 |

2026-12-20 r27 新增 [Design 34 · 第二批演进设计（日用替换 Chrome）](../autoscape/34-batch2-daily-chrome-replacement.md)，按四个独立计划推进：

| 批次 | Plan | 状态 | 范围 |
|---|---|---|---|
| Batch 2A | [037 · Chrome / Edge / Firefox 一键迁移向导](../../plans/archived/037-chrome-edge-firefox-migration-wizard.md) | 已归档 | Profile 探测、嵌套书签 JSON、RFC 4180 CSV 密码直入零知识库、引擎/历史导入 |
| Batch 2B | [038 · 沉浸式双语对照翻译与划词百科](../../plans/archived/038-immersive-bilingual-translation.md) | 已归档 | 语言检测、离线词表 + 可选 OpenAI 兼容、AutoDown 保代码块双语、划词入库 |
| Batch 2C | [039 · 内置任务管理器（`Shift+Esc`）与资源监控](../../plans/archived/039-task-manager-and-resource-monitor.md) | 已归档 | 聚合主进程/三内核页签/APE/AI 上下文、休眠与终止保护、`Shift+Esc` 浮层 |
| Batch 2D | [040 · 整页长截屏、矢量标注与第二批收口](../../plans/archived/040-full-page-capture-and-annotations.md) | 已归档 | CDP 整页/区域截图参数、Base64 PNG 校验、SVG 矢量标注、37 MCP 工具与全量回归 |
