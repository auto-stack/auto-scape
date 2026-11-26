---
plan_id: PLAN-004
status: drafting
feature_name: Windows 系统 WebView 浏览页签可行性
author: [Codex]
created_at: 2026-11-26
updated_at: 2026-11-26
plan_revision: 1
current_step: 0
total_steps: 4
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-004] Windows 系统 WebView 浏览页签可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

在 AutoScape 默认 Auto 外壳的 Windows 独立窗口中，用 WebView2 Evergreen 打开普通 HTTP/HTTPS 网页。验证最小页签和导航接线，输出给 005 的窗口与输入要求。

## 2. 架构方案

`.at` 继续定义浏览器工具栏及动作。Windows 宿主适配器持有 WebView 和 profile，地址栏、标题、历史与状态经现有宿主投影回 Auto。网页渲染、脚本、站点 Cookie 由 WebView 处理。网页进入前关闭宿主对象和原生消息桥，站点发起的自定义 scheme 不能直接激活 ASE 会话。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-004/auto-scape` 和 `codex/plan-004-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-004/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。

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

- [ ] T-01 核独立窗口与 WebView2 环境
  - owner_stage: work。读 `src/main.rs`、`src/auto_shell.rs`，确认句柄、线程、运行时和视口接缝，固定测试页与执行入口。AC-01、AC-02。
- [ ] T-02 运行独立窗最小探针
  - owner_stage: work。用隔离 fixture 跑 V-01–03，并按实测说明独立窗可行性及叠菜单限制。AC-01、AC-02。
- [ ] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
- [ ] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-004 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

## 10. 待澄清事项

在 T-01 选择 WRY 或直接 WebView2 接口，并冻结首个最小 profile。若受固定运行时或窗口接口限制，注明受阻项和可用的替代路径。
