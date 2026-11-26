---
plan_id: PLAN-007
status: drafting
feature_name: 远程 app:// 源码包与 ACE 字节码包可行性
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

# [PLAN-007] 远程 app:// 源码包与 ACE 字节码包可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

核实本地一条链与远程两条制品链的最小公共接口，明确哪类下载制品能创建真实 ACE/AGE 会话，以及未来公网上线的具体前置。

## 2. 架构方案

`app://` 保持应用身份与启动语义，Resolver 先区分已登记本地应用与明确的远程发布来源。远程通过标准 HTTPS 下载受控的 Auto 源码包或 ACE 字节码包，验证后进入真实 ACE/AGE 会话。源码通过 ACE 的公开编译/包路径生成可执行状态，字节码通过 ACE 的公开验证和装载入口。AGE 消费应用界面及运行期状态。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-007/auto-scape` 和 `codex/plan-007-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-007/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。

[外壳规范](../specs/auto-shell.md) 和当前 `resolve_address` 仅证明本地登记、根地址与真实 outlet。[ACE 969](../../../auto-lang/docs/plans/archive/969-ace-m2-facade.md)、[978](../../../auto-lang/docs/plans/archive/978-ace-m2-build.md)、[981](../../../auto-lang/docs/plans/archive/981-ace-m2-age.md) 是公共执行/制品/AGE 接缝调查入口。978 已交的 SDK/预编译消费只作为核实入口，字节码能否从下载字节打开真实 AGE 会话仍须单独证明。可从当前固定版本开始调查，独立窗或无窗口探针可同时展开，005 不构成前置。

## 5. 详细设计

- 采用明确注册的回环 HTTPS 发布者 fixture，例如 `app://apps.example.org/todo/` 在测试 Resolver 中映射至隔离发布来源。保持 `app://auto.*` 等本地身份及本地路线行为，未登记本地名不得隐式发起 DNS 或 HTTPS。正式远程地址的 authority、应用 route 与发布者校验由 T-01 核清后记录。
- 同一测试应用准备源码包（Auto 源码及 AGE 界面声明）和真实 ACE 字节码制品。描述可用于声明以何种目标、profile/ABI、Schema 和能力加载，可先采用受控制品元数据。以 ACE owner 的公开制品读写/验证义务为准。使用源码回退、把 IR 名称改成 bytecode 或把原生 EXE 当作字节码都不能证明二进制腿。
- 下载响应为受控、可重放样本，记录 HTTPS origin、发布者、app ID、版本、字节摘要、所用公开 API 与接纳结果。分离下载成功、格式/完整性校验、发布授权、兼容性、执行及挂载。关页、取消和不兼容均不能留下可启动态或改写旧会话。
- 用受信 fixture 验可行。公网远程执行还需要公开可验证制品、发布者认证、来源权限、编译/执行隔离、配额和缓存更新合同。未交的接口由 ACE、AGE/AutoUI 或 ASE owner 具名承接，先记录阻断及最小后继交付。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-02 | 以 Counter 类 fixture 先走本地同名/近邻身份，再用真实 HTTPS 下载源码。用公开 ACE/AGE 入口开会话，真实派发一次输入，看到视图状态和关会话结果。本地回归观察网络请求为零。 |
| V-02 | AC-01 · T-02 | 独立消费者只拿远程字节码包，隐藏源码和本次编译缓存。核证实际字节、公共验证/装载调用与真实交互结果，源码编译次数为零。若版本缺接缝，提交 API/作用域差额及复现，不以下载通过代替装载。 |
| V-03 | AC-02 · T-02 | 提交错摘要或未授权发布者、ABI/Schema 不兼容、迟到下载，再配一个已授权正控。验证拒绝发生在执行或挂载前、原活动页及先前有效版本可用、测试数据和本地 Realm 分离。 |

## 7. 验收标准

- AC-01 · work。对本地和远程源码、远程真实字节码三条链分别给出可重复结论、固定版本和适用平台。仅成功启动并驱动真实会话才认定该制品腿通过。
- AC-02 · work。验证真实入口的拒绝与回收，并具名列出公网准入前置、最小后继交付及 owner。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。计划交付受信 fixture 的独立结果，产品发布验证以后继计划为准。入 AutoOS 的普通原生视口可复用已验 AGE 路径。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [ ] T-01 识别远程身份及 ACE/AGE 公开入口
  - owner_stage: work。T-01 调查固定依赖与适用正式交付，冻结最小 fixture、实际 API、失败观测点和保留的未知项。AC-01、AC-02。
- [ ] T-02 执行两类制品接纳探针
  - owner_stage: work。依赖 T-01。用相同功能样本跑 V-01–03，分别记录通过或具名阻断；本地/源码腿可先完成。AC-01、AC-02。
- [ ] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
- [ ] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-007 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

## 10. 待澄清事项

若固定依赖仅支持源码到执行或原生工件，在 T-01 绑定字节码生产/验证/载入的实际缺口、owner 和可用版本。允许在不升级产品 pin 的隔离探针验证正式公开接口。
