# AutoScape 扩展体系（APE 宿主）与双内核 DevTools 设计

> **日期**：2026-12-04 · **状态**：Phase 1–4 已交付（PLAN-021..PLAN-024 全部归档合入 main）；AV 断点与步进等后续增量见 [ASE 路线 §4.6](../strategy/ase-m0-delivery-roadmap.md#46-现有设计的剩余范围)
> **ASE 关联**：[Design 31](../31-autoscape-autoweb.md) · [AutoScape 浏览器外壳](browser-shell.md) · [AutoWeb 访问协议](autoweb-service-protocol.md) · [ASE 实施路线](../strategy/ase-m0-delivery-roadmap.md) · [PLAN-020 代理可行性](../../plans/archived/020-browser-proxy-feasibility.md) · [PLAN-021 APE Phase 1](../../plans/archived/021-autoscape-ape-host-phase1.md) · [PLAN-007 远程应用包](../../plans/archived/007-remote-app-package-feasibility.md)
> **APE 上游指针**：[Design 70 · Auto Plugin Engine (APE)](../../../../auto-lang/docs/design/70-auto-plugin-engine.md) · [APE 交付路线图](../../../../auto-lang/docs/design/strategy/ape-delivery-roadmap.md) · [APE 宿主规范](../../../../auto-lang/docs/specs/ace-migration/ape-host.md) · [PLAN-1227 APE 产品级最后一公里闭环](../../../../auto-lang/docs/plans/archive/1227-ape-product-last-mile-e2e.md)

---

## 1. 定位与四类对象职责归属

AutoScape（ASE 产品外壳）是原生多内核浏览器：同时承载原生 `app://` 应用、`add://` AutoDown 文档以及基于系统 WebView2 的普通 `http(s)://` 网页。为避免把所有页面都硬塞进“插件”或为浏览器重造另一套插件引擎，AutoScape 将**浏览器外壳、工具类扩展、原生内容页签、传统网页页签**严格分层：

| 对象类型 | 归属与承载方式 | 执行载荷 | 关键边界 |
|---|---|---|---|
| **AutoScape 外壳** | 原生 Rust + AutoUI 统一主渲染线程 | 原生编译 | 独占地址栏、页签栏、导航历史、权限审批弹窗与安全宿主原语（`browser.proxy`、`browser.devtools`/ADP）；**主 UI 渲染线程只接收输入并提交已校验的视图更新，不直接执行插件逻辑**。 |
| **工具类插件**（DevTools、高级 Proxy、阅读/导出工具等） | **APE 插件宿主**（贡献工具栏按钮、命令、侧/底 `ui.panel/v1`、状态指示 `ui.status/v1`、设置页 `ui.settings/v1`，以及单个插件打开多个原生工具页签） | 原生 AV：**开发期 `.at` 源码，发布期签名 `.abc` / `.apepkg`** | 按“插件包 → 执行会话 → 页签/面板视图实例”三层解耦（§2），受权限清单与资源预算约束。 |
| **ASE 原生应用/文档页签**（`app://`、`add://`） | **ASE 内容会话**（独立 `AppSession` / `AppRealm`：目录沙箱 + SQLite） | 当前走源码包；纯 ABC（类 WASM）远程分发按 [PLAN-007](../../plans/archived/007-remote-app-package-feasibility.md) 接缝独立演进 | **不做成插件**；应用与文档生命周期绑定于页签本身，APE 插件经授权后可为其提供辅助工具或打开方式。 |
| **传统网页页签**（`http(s)://`） | **系统 WebView2**（Chromium） | 传统 HTML / CSS / JS / WASM | 沿用 WebView2 自身多进程隔离与原生 Chromium DevTools，不重造 HTML/JS 引擎与全套 DevTools UI。 |

---

## 2. 三层对象解耦（Package / Session / View Instance）

借鉴 VS Code Extension Host 与浏览器多页签的解耦原则，APE 接入 ASE 时必须把三类对象分离建模：

1. **插件包（Plugin Package）**：确定插件身份、签名来源、版本、声明的贡献点与能力权限清单（`permissions`），持有跨实例共享的持久设置与按 `(host_id, plugin_id)` 隔离的插件 KV 存储。
2. **执行会话（Execution Session）**：持有 AV 运行状态、step/fuel/调用帧/内存槽/墙钟预算、取消标记、热更新代次与故障边界。
3. **视图实例（View / Tab Instance）**：由 ASE 外壳创建并管理标题、导航历史、当前目标、选区与未提交输入等每实例状态。
   - 同一插件安装一次，可同时打开多个工具页签或停靠面板（如两个独立的工具页签），共享插件级设置但彼此视图状态完全独立；
   - 关闭单个工具页签时，仅回收对应视图实例及其在途工作；
   - 导航切换、版本热更或关页后，外壳按请求代次丢弃旧请求的迟到结果。

---

## 3. 载荷统一与分级隔离模型

### 3.1 AV/ABC 统一，原生零 WASM 损耗

- AutoScape 本身是原生 Rust 进程，原生集成 `ace-av-core` 与 `auto-ape`，**不需要也无需绕道 `auto-ape-wasm`**（`auto-ape-wasm` 仅面向传统 Web 浏览器的 JS/Web Worker 宿主兼容，与桌面原生宿主共用同一份签名 `.apepkg`/`.abc` 包格式）。
- **开发与发布双态统一**：开发期可直接加载 `.at` 源码并配合 `auto ape dev --watch` 做安全点热重载；发布期由 `auto ape publish` 编译为紧凑 `.abc` 字节码并附带 Ed25519 签名（即“类 WASM”二进制交付），加载前经 `verify_abc` 静态校验，底层同跑一个 AV 引擎。

### 3.2 插件化与防硬崩分级演进（协议先行）

| 档位 | 运行形态 | 可隔离的故障 | 适用范围 |
|---|---|---|---|
| **Tier 1 · 同进程 AV 沙箱 + 统一 UI 渲染线程**（首期落地） | 插件跑在同进程受控 AV/ABC 后台工作线程；主 UI 线程只消费异步提交的声明式视图更新。 | 插件逻辑报错、ABC trap、死循环、超内存槽/超步数；单实例出错或超预算时，外壳保留上一正常帧或切换错误页，**不拖死外壳与其他页签**。 | 纯受检 `.at`/`.abc` 工具类 APE 插件。 |
| **Tier 2 · 独立执行进程**（按需演进） | ① **VS Code Extension Host 模式**：多个插件共用独立于界面的扩展宿主进程；② **Chrome Site Isolation 模式**：高隔离原生 `app://` 页签分配独立进程，复用 RenderQueue / Desktop Protocol v1 跨进程统一渲染。 | 原生扩展 / FFI / `unsafe` 引发的进程级硬崩溃与全局阻塞；单页硬崩只影响其自身页签并支持外壳单独重启恢复。 | 含原生扩展、高风险外部服务或要求单页硬崩隔离的 `app://` 会话。 |

> **协议铁律**：从第一天起，ASE 外壳与 APE 插件、以及 ADP 调试协议之间全部采用**异步、可序列化消息边界**，禁止共享可变宿主对象或裸指针，确保从 Tier 1 演进到 Tier 2 时上层插件零改动迁移。

---

## 4. 标杆场景一：Proxy（内建底座与 APE 工具插件分层）

- [PLAN-020（Windows 内建代理与自动切换可行性）](../../plans/archived/020-browser-proxy-feasibility.md) **已完成并归档**：实证 WebView2 的 PAC/网络栈应用、同 UDF 复用与断线语义，并将底层能力收敛为受控宿主原语 **`browser.proxy`**。
- **产品分工**：
  - **内建基础代理**：直连、跟随系统、手动命名 SOCKS5/HTTP 代理直接作为 AutoScape 内建基础能力开箱即用；
  - **APE Proxy 工具插件**：规则订阅导入、域名自动分流规则集、工具栏快切弹层与调试视图（ZeroOmega 形态）以 APE 插件接入 `browser.proxy` 权限与 `ui.panel/v1` / `ui.status/v1`。若插件规则脚本异常或超预算，AV 拦截故障，宿主维持上一份已生效网络策略不掉线。

---

## 5. 标杆场景二：双内核 ASE DevTools 与 ADP（Auto DevTools Protocol）

ASE DevTools 对标 Chrome DevTools 的全栈诊断心智，但采用**双内核分治**：
- **普通网页页签（`http(s)://`）**：直接一键呼出 WebView2 自带的完整 Chromium DevTools，ASE 侧仅补充跨引擎上下文（当前 Proxy 路由、AutoDown 交接状态、下载归属），不重复造一套 Chrome DevTools UI。
- **原生应用/文档页签（`app://`、`add://`）**：由 AutoScape 宿主暴露受控协议 **ADP（Auto DevTools Protocol）** 与 `browser.devtools` 权限，官方 **ASE DevTools** 作为 APE 插件挂载至底栏/右侧 `ui.panel/v1` 或独立工具页签（按需激活、支持 `auto ape dev` 热迭代、天然支持后续跨进程调试独立 `app://` 会话，且允许第三方插件向 DevTools 扩充自定义调试标签页）。

### Auto 原生全栈 DevTools 六大维度

| Chrome DevTools 维度 | ASE DevTools（`app://` / `add://`） | 与 JS/DOM 的核心差异与 Auto 优势 | 可复用的现有引擎底座 |
|---|---|---|---|
| **Elements** | **VTree & Style** | 检查 AGE VTree 节点树、组件边界、Aura/Tailwind 样式与布局盒，支持反查 `.at` 源码行号；`add://` 模式下展示 AutoDown 块树。 | `auto-ui-runtime`：`vtree_atom`、`snapshot_builder`、`debug_id_map`、`autodown_blocks` |
| **Console** | **Auto Console** | 聚合 `syslog`、组件事件流与未捕获错误；支持在当前 AppSession 的 AV 上下文求值 **Auto 表达式**并手动派发 `Msg`。 | `syslog`、`ace-av`、`ase_m0_sessions` |
| **Sources** | **AV Debugger & State** | 查看 `.at` 源码 / `.abc` 字节码、**Elm-style Model/Store 实时状态树与变更 Diff 时间线**、热更新代次，后续补 AV 断点与步进。 | `ace-av`、`ace_state_bridge`、`hot_reload` |
| **Network** | **Network & Services** | 统一观测 `native_http`、`remote_app` 下载审计、**Logical ServiceBinding RPC / SSE** 与 `app://` / `add://` 路由解析。 | `native_http`、`remote_app`、`autoweb_nav` |
| **Performance & Memory** | **AV & Frame Profiler** | 在同一时间轴对齐 **AGE 帧耗时 / VTree Diff 热点** 与 **AV 指标（fuel/steps、slot 内存、调度延迟）** 及各 APE 插件开销。 | `frame_bench`、`sched_diag`、`mem_guard`、`trace-runtime` |
| **Application** | **AppRealm & Sandbox** | 浏览当前 `app://` 的**目录沙箱文件、内置 SQLite 数据表**、权限授予（`site_permissions` / APE 能力）与本地包缓存。 | `ace_sqlite_bridge`、`site_permissions`、`browsing_data` |

---

## 6. 分期实施建议（供 AutoScape 仓单独立项）

具体实施计划将在 `auto-scape/docs/plans/` 下按需独立编号立项（`PLAN-021+`）并由独立 Agent 执行：

1. **Phase 1 · ASE 接入 APE 宿主 + 双原生工具页签最小切片（[PLAN-021](../../plans/archived/021-autoscape-ape-host-phase1.md)，已归档）**：已接入 `auto-ape` 宿主，落地三层解耦与后台 AV 异步消息边界，并通过 `autoscape_ape_host_phase1` 实证同插件双原生工具页签状态独立、设置共享、单页回收与超预算故障隔离。
2. **Phase 2 · `browser.proxy` 原语（衔接 [PLAN-020](../../plans/archived/020-browser-proxy-feasibility.md)）+ 首个实用 APE Proxy 插件（[PLAN-022](../../plans/archived/022-browser-proxy-primitive-and-ape-plugin.md)，已归档）**：已交付 `ProxyManager`/`LocalPacServer` 宿主原语与 `"browser.proxy"` 权限门控，并在真实 WebView2 上实证 APE Proxy 插件分流与同 UDF 切换。
3. **Phase 3 · ADP 调试协议 + 双内核 ASE DevTools 插件（[PLAN-023](../../plans/archived/023-adp-and-dual-kernel-devtools.md)，已归档）**：已交付 `adp/v1` 六大观测域、`"browser.devtools"` 权限门控、双内核 `open_dual_kernel_devtools` 路由与 WebView2 `OpenDevToolsWindow()` 桥接。
4. **Phase 4 · 硬崩溃进程隔离与 `app://` 纯 ABC 远程挂载（[PLAN-024](../../plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md)，已归档）**：已交付 `auto-scape --ape-ext-host` Tier 2 独立扩展宿主进程（强杀隔离、保留 `last_good_view` 与递增 `epoch` 重启恢复），并打通 [PLAN-007](../../plans/archived/007-remote-app-package-feasibility.md) 记录的 ACE→AGE 纯 ABC 零源码编译挂载接缝（`ComponentEventSessionProgram::from_abc_bundle` + `NodeDesktopBridge::load_bytecode`）。Phase 1–4 全部完成。
