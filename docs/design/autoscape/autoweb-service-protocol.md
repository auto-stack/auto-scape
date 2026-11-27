# AutoScape 网络访问与 AutoWeb 服务设计

> 2026-11-26 · 设计更新。普通网页、AutoDown 文档和远程应用复用标准 HTTP/HTTPS，按内容类型和启动意图区分。以下为目标设计，执行顺序见 [ASE 路线](../strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证)。
> [PLAN-1119](../../../../auto-lang/docs/plans/archive/1119-autoweb-https-readonly-navigation.md) 已于 2026-11-23 归档 8/8。Windows 真窗已接入受控 HTTPS、`autoweb://` 别名、只读 AutoDown、同源校验、条件缓存和导航取消。实际媒体类型、取消边界和文档支持范围见 [HTTPS 只读导航规范](../../../../auto-lang/docs/specs/ase/autoweb-https-readonly.md)。该归档仍是已交现状，保留旧别名与部署描述的兼容验证范围。

## 1. 地址和传输

| 地址 | 处理方式 |
|---|---|
| `http://` / `https://` | 普通网站交系统 WebView。确认 HTTPS 顶层响应是 `text/vnd.autodown` 时转入原生 AutoDown。HTTP 普通网页在界面标明不安全。 |
| `add://docs.example.org/guide` | AutoDown Document。解析后按等价 `https://docs.example.org/guide` 请求，原生渲染 AutoDown 正文。 |
| `app://auto.demo.clock/` | 打开稳定的本地应用身份，由 Registry/Resolver 解析。 |
| `app://apps.example.org/clock/` | 示例远程应用地址。Resolver 从明确的发布来源经 HTTPS 下载 Auto 源码包或 ACE 字节码包。 |
| `autoweb://` | 1119 原型兼容入口，保留其旧只读部署描述路径。 |

`add://` 与远程 `app://` 使用标准 HTTPS 传输、证书和缓存。根据已解析 URL 构造实际请求。片段留给客户端，用户信息不参与可导航地址。解码、重定向、缓存和来源身份沿各自 handler 的边界执行。[HTTP 语义 RFC 9110](https://www.rfc-editor.org/rfc/rfc9110.html) · [URL Standard](https://url.spec.whatwg.org/)。

## 2. 文档响应和远程应用发布

### 2.1 AutoDown 文档

专用 `add://` 请求声明 `Accept: text/vnd.autodown`。服务可以直接返回 `200 OK`、`Content-Type: text/vnd.autodown; charset=utf-8` 和 AutoDown 正文。若同一路径还提供 HTML，服务按 `Accept` 选择表示，并发 `Vary: Accept`。正文入口无新增格式定义。内容类型错误、TLS 失败、取消、超限和只读准入失败均有独立导航结果。

普通 HTTP/HTTPS 的 HTML 由 WebView 处理。普通 HTTPS 响应转交以已确认的实际顶层媒体类型为准。首批验证由 WebView 回调和响应体归属决定怎样交接，考虑重定向、Cookie 与缓存。每个网页先额外请求一次探测的方式会增加负载，也可能得到与 WebView 不同的认证结果。已保存的旧 HTTPS 收藏和 `autoweb://` 以旧 1119 路径做迁移样本。

### 2.2 应用包与部署描述

远程 `app://` 的候选发布地址提供应用制品，可附部署描述供选择和校验。描述可以声明应用身份、发布者、版本、制品地址及摘要、ACE profile/ABI、AGE Schema、所需能力和逻辑服务。正式制品格式、表述和候选选择规则在 [007](../../plans/archived/007-remote-app-package-feasibility.md) 绑定实际 ACE/AGE 公共入口。

| 制品 | 接纳链 |
|---|---|
| Auto 源码包 | 获取源码闭包和 AGE 界面声明，经 ACE 公开编译、验证及宿主接口启动应用。 |
| ACE 字节码包 | 获取预编译字节，校验发布来源、完整性及运行时兼容，经 ACE 公开验证与装载接口启用，AGE 挂载其应用界面。 |

首批使用受信且可重放的测试发布来源。公网执行依赖发布者认证、权限、编译/运行隔离、资源限额和缓存更新；字节下载成功与真实应用接纳分别验收。保留首批只读文档原型的 JSON 格式和证据，应用分发格式以后继实证冻结。

## 3. 服务绑定

应用声明服务逻辑名与版本/接口身份，比如 Todo；前端调用业务操作，运行时由已验证的部署描述选择物理绑定。首版服务候选使用 AutoWeb 的现有 HTTP JSON 路由与统一类型转换。一个应用可以在可信本地场景使用 1111 的 typed 同进程服务，远端发布时由 AutoWeb 服务端接 HTTPS。

| 边界 | 首版服务候选 |
|---|---|
| 绑定描述 | 逻辑名、服务版本、接口摘要、同源相对端点、所用协议 `https-json`。服务操作的方法、路径、输入和输出按原服务合同声明。 |
| 调用例 | `Todo.list` → `GET /api/todos`，`Todo.create` → `POST /api/todos`，按已声明的结构验证。实现复用已有 API 生成、绑定和请求取消接缝。 |
| 失败 | 区分描述/接口不匹配、权限、HTTP 状态、格式、业务错误、超时与调用取消。取消会撤销页面的完成投递；服务端可能已经提交的写入由读取业务真值确认，写操作不盲目重试。 |
| 认证 | 网络只读原型是匿名公共资源。私有应用和可写服务在认证、凭据分区、权限及请求保护具备后开放；首版隔离不同网络来源和各 app 的凭据与存储。 |

HTTP 框架和服务端路由归 auto-web；语言类型和制品验证归 ACE；原生显示与输入归 AGE / AutoUI；ASE 管理 Resolver、会话、绑定、版本选择与生命周期。浏览器外壳显示网络/本地来源及错误。[auto-web 架构](../../../../auto-web/docs/specs/architecture.md)、[Gallery 服务绑定阶段](../strategy/autoscape-native-gallery.md)。

## 4. 来源、安全与缓存

- 使用最终的规范 HTTPS origin（scheme、host、有效 port）划分网络权限；app ID 进一步区分同源的不同应用。由客户端从解析和受验证的会话真值建立来源，描述中的 app ID 或容器标题不能变更来源。别名、HTTP 重定向与描述中的 URL 解析均接受同一套校验。原生文档与应用制品首批自动请求限同源 HTTPS，拒绝降级、跨源获取和本地文件或系统地址。普通网页由 WebView 处理标准 Web 导航，页面不继承 ASE 应用权限。
- 描述沿标准 HTTP 验证器更新。匹配原地址与请求表示的有效描述可用 `If-None-Match` 验证；`304` 复用该条已缓存的有效表示，再检查当前策略及制品有效性。HTTP `Cache-Control`、`Vary` 和权限条件按原语义处理。制品缓存按内容摘要查找字节，按发布者/来源、目标、profile/ABI/Schema、能力重新决定装载资格。新版本先验证完整内容再原子切换，失败不覆盖之前已验证的版本。本地与远程数据根分开。
- 一次导航拥有取消句柄和页签代次。按阶段记录解析、请求、描述验证、资源验证和呈现/激活结果；停止、同页签重新导航或关页会取消没有其他使用者的在途请求。切换页签后其余完成只更新原页签的合法状态，呈现仍由选中页签决定。首次连接和缓存重验证分别验收。离线运行、跨源服务授权、流式 RPC、远程语义帧及完整安装/更新另有各自能力合同。

## 5. 验证顺序

| 验证切片 | 首批要回答的问题 |
|---|---|
| [004 · Windows 系统 WebView](../../plans/archived/004-system-webview-feasibility.md) | 普通 HTTP/HTTPS 在独立窗口内能否与 Auto 工具栏、输入、历史和页签共存。 |
| [005 · AutoOS 合成](../../plans/archived/005-autoos-webview-composition-feasibility.md) | 网页表面是否能服从虚拟桌面的层级、裁剪、焦点与关闭。可先盘点接口，真实合成需 004 的表面证据。 |
| [006 · ADD 直读](../../plans/archived/006-add-autodown-document-feasibility.md) | 原生渲染直接返回的 AutoDown 正文，以及普通 HTTPS MIME 转交和旧书签兼容。直读可独立验证，普通 HTTPS 联验依赖 004。 |
| [007 · 远程应用包](../../plans/archived/007-remote-app-package-feasibility.md) | 源码包与真实 ACE 字节码包从下载到受检接纳和真实会话的公开路径及缺口。 |

1111 的本地服务继续按原合同运行。首批计划验证网页与应用的接缝，全量远程发行或业务服务待公用接口和接纳条件明确后再规划。
