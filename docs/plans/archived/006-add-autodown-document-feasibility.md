---
plan_id: PLAN-006
status: drafting
feature_name: ADD 直读 AutoDown 网页可行性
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

# [PLAN-006] ADD 直读 AutoDown 网页可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

验证 `add://` 通过 HTTPS 一次直接读取 AutoDown 正文并原生渲染。验证普通 HTTPS 的内容选择与历史兼容，让普通 HTML 交系统 WebView。

## 2. 架构方案

扩展文档导航的地址分类，复用现有 TLS、校验、取消和 AutoDown 原生渲染接缝。`add://` 发 `Accept: text/vnd.autodown`，HTTPS 顶层确定收到该媒体类型时进入文档渲染器。普通 HTML 保留在系统 WebView；文档转交以实际响应所有权为准，避免为每个网页另做请求，也避免把 HTML 交原生读取器。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-006/auto-scape` 和 `codex/plan-006-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-006/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。

[PLAN-1119](../../../auto-lang/docs/specs/ase/autoweb-https-readonly.md) 当前先取部署描述，再验证 `text/vnd.autodown` 文档。`src/browser_shell.rs` 的 `ShellAppKind::WebDoc`、`src/auto_shell.rs::render_outlet_content` 及 `tests/autoscape_auto_shell.rs::p001_v05_auto_shell_autoweb_https_and_cancel` 是复用入口。`Bookmark` 定义与恢复逻辑需核旧数据实样，不能假定旧 HTTPS 收藏均有打开方式字段。直接文档、TLS 和只读视口验证可独立推进，普通 HTTPS 响应转交用 004 的 WebView 探针；不需要 005。

## 5. 详细设计

- `add://` 由解析后的 URL 构造等价 HTTPS 请求，保留主机、端口、路径及查询，片段在客户端处理。使用既有 AutoDown 媒体类型。首验沿用受控同源重定向、证书校验、正文上限、只读准入与按页签/代次提交。正文不启动 ACE 应用会话，保留旧文档路径作为回归样本。
- 在同一路径可协商 HTML/AutoDown 的测试站观察实际请求和 `Vary: Accept`。普通 HTTP/HTTPS 的 HTML 由 WebView 导航。结合 004 探测已确认的顶层 HTTPS AutoDown 响应能否移交原生渲染，记录重定向、请求次数、响应状态和 Cookie/凭据归属。专用 `add://` 不能命中 HTML 后回落为普通网页。
- 为历史 `autoweb://` 保留 1119 原型路径。旧 HTTPS 收藏如果缺少类型字段，T-01 提取样本并拟定可保留原意的方案。用旧配置和一条新普通 HTTPS 收藏验证往返保存，禁止按 URL 扩展名猜类型，也避免将旧收藏静默变为普通网站。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-02 | 独立 `.at` 外壳输入受控 `add://host/guide`。TLS 服务记录只有 AutoDown 正文请求，最终内容页显示约定文本并有真实视口证据，guest 会话数不增加。 |
| V-02 | AC-01 · T-02 | 改为 HTML、过限响应或坏证书，观察具名失败和旧页保留；慢响应后关页或同页导航，迟到文档无提交。 |
| V-03 | AC-02 · T-02 | 复验旧 `autoweb://` 与旧 HTTPS 收藏读回；用 004 验普通 HTML 正常进 WebView，另用已知 MIME 的 HTTPS 文档试转交，记录是否只消费同一顶层响应，以及无法复用时的限制和后续边界。 |

## 7. 验收标准

- AC-01 · work。真实 `add://` 从 HTTPS 直接读取并原生渲染已知 AutoDown 正文，HTML/证书/限额与取消负控都能区别。
- AC-02 · work。输出普通 HTTPS 内容转交和旧收藏的可行合同，并用正常 HTML 与 AutoDown 样本验证区别。普通 HTTPS 自动进入原生视图只有实测转交成功才计为通过。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。交付直接文档可行性与内容转交决策，分别记录独立验证和与 004 的联验。产品化后再更新外壳规范的地址分流规则。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [ ] T-01 冻结 ADD 地址和旧记录样本
  - owner_stage: work。核 1119 的协议、渲染与收藏耐受边界，明确测试入口及可复用的 HTTP/AutoDown 组件。AC-01、AC-02。
- [ ] T-02 运行直接文档和内容路由探针
  - owner_stage: work。先跑 V-01/02 和旧数据复验，004 提供响应接口后做 V-03 的普通 HTTPS 联验。AC-01、AC-02。
- [ ] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
- [ ] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-006 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

## 10. 待澄清事项

普通 WebView 的响应体归属和旧 HTTPS 收藏的识别信息在 T-01 实查。首批范围为既有只读 AutoDown 安全子集。
