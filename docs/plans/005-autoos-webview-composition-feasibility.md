---
plan_id: PLAN-005
status: drafting
feature_name: AutoOS 虚拟桌面 WebView 合成可行性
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

# [PLAN-005] AutoOS 虚拟桌面 WebView 合成可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

确定 WebView 页签能否作为 AutoOS 虚拟窗口的一部分合成，给出可复用的宿主接口或具名缺口与归属。

## 2. 架构方案

AutoScape 的 `.at` 外壳仍经 Desktop broker/DisplayList v2 提交。AutoOS 决定窗口位置、层级、遮挡和输入，AutoUI 提供共享合成能力。WebView 内容需要能由该宿主控制的表面及输入路径。候选是宿主已公开的 Compose/原生表面接口，或能纳入宿主裁剪和层级的合成视觉。Windows Composition 接口能否跨现有进程边界消费，须实测。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针以 AutoScape 专属工作树为主，按现有公开接口读取、调用 AutoOS 与 AutoUI。拟用 `D:/autostack/.wt/scape-005/auto-scape` 和 `codex/plan-005-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-005/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。

依据 [AutoOS 077](../../../auto-os/docs/plans/077-autoscape-native-app.md) 的桌面启动实证、[桌面规范](../../../auto-os/docs/specs/shell/desktop-app-launch.md) 和 [AutoOS 075](../../../auto-os/docs/plans/075-ace-age-single-window-desktop-composition.md)。004 依赖只约束真实网页联合探针。005 T-01 可与 004 并行，检查已交裁剪、层级、坐标和关闭接口，并以受控代理表面试探；其结果只能证明宿主机制。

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

- [ ] T-01 盘点桌面合成与输入接缝
  - owner_stage: work。T-01 可并行。核 077、075 与当前 AutoOS/AutoUI 接口，可用代理表面隔离验证。AC-01。
- [ ] T-02 验证真实 WebView 合成和关窗
  - owner_stage: work。依赖 T-01 与 004 的真实表面要求。有公开接缝就跑 V-02/03，无接缝则交最小缺口与分工。AC-02。
- [ ] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
- [ ] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-005 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

## 10. 待澄清事项

AutoOS/AutoUI 对外部表面、同步与输入的接纳状态需 T-01 实查。独立窗浏览能力不受这条桌面合成依赖限制。
