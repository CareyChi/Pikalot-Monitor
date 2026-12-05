# 后端 API 开发与上线

本文件是主控对外接口的契约、发版与上线步骤、功能开发与上线状态的唯一记录。模块实现与任务见 [dev-master.md](dev-master.md)、[dev-agent.md](dev-agent.md)、[dev-web.md](dev-web.md)。

- 新增或修改接口先改本文件，再改代码。
- 接口编号 `APIxx` 唯一，删除后不复用。
- 每个接口的“完成状态”取值为“未开始”“进行中”“✔ 完成”，实现并通过对应任务验收后才能标记完成。
- 上线状态只记在 §13，不在其他文档另建状态表。

## 目录

1. 通用约定
2. 公开数据与心跳
3. 会话与账号
4. 节点
5. 终端与文件
6. 监测、任务、通知与网络服务
7. 安全记录与令牌
8. 系统设置与主题
9. 扩展模块
10. 节点接入协议
11. 版本与发版
12. 部署与上线
13. 功能状态

## 1. 通用约定

### 1.1 基础路径

| 前缀 | 用途 | 缓存 |
| --- | --- | --- |
| `/data/v1/` | 公开数据，只读，不读取 Cookie 与认证头 | 可缓存 |
| `/api/v1/` | 认证接口与在线心跳 | `private, no-store` |
| `/agent/v1/` | 节点接入 WebSocket（§10） | 不缓存 |
| `/themes/<主题 ID>/<修订>/` | 主题静态资源 | 长期缓存 |
| `/mcp` | MCP 接入 | 不缓存 |
| 其余路径 | 内嵌的网页资源；未匹配到文件的页面路径返回 `index.html` | 带哈希文件 `immutable`，`index.html` 为 `no-cache` |

全部路径由主控在面板服务端口提供。`/api/`、`/data/`、`/agent/` 下不存在的路径返回 404，不返回 `index.html`。

### 1.2 认证与请求安全

- **会话**：登录成功后下发 Cookie `pikalot_session`（`HttpOnly`、`SameSite=Strict`、`Path=/`，经 HTTPS 访问时加 `Secure`）。值为 32 字节随机令牌，主控只保存其 SHA-256。是否经 HTTPS 访问按直连协议判断，来自可信代理的请求按 `X-Forwarded-Proto`。有效期 1 小时，续期接口（API11）把到期时间延到当前时间起 1 小时；过期后不能续期。会话绑定登录时的来源 IP，IP 不一致视为未登录（不计入限速）。
- **CSRF**：登录与会话查询返回 `csrf_token`。凭会话 Cookie 发起的 `POST`、`PUT`、`PATCH`、`DELETE` 须带请求头 `X-CSRF-Token`。例外：登录（API09）与在线心跳（API08）。API 令牌请求不校验 CSRF。
- **API 令牌**：请求头 `Authorization: Bearer pkl_<32 位随机串>`。令牌以创建者身份调用，权限不超过创建者（§7.1）。
- **WebSocket**：浏览器发起的连接（§5）校验会话，并要求 `Origin` 的协议、主机名与端口匹配请求的有效 HTTP/HTTPS 协议及 `Host`。有效协议与会话 Cookie 的 `Secure` 标记使用相同判定，可信代理范围见 §1.8；省略端口时使用对应协议的默认端口。

### 1.3 权限标记

| 标记 | 含义 |
| --- | --- |
| 游客 | 无需认证 |
| 登录 | 唯一管理员的有效会话，只涉及管理员个人资料、第三方绑定与 API 令牌 |
| 管理员 | 仅管理员 |

后台只认证唯一管理员。历史数据库保留 `users.role` 与资源 `owner_id` 关联；历史成员的凭据、会话和所属关联不构成后台权限，管理员仍可管理全部资源。新增资源归唯一管理员；覆盖范围、通知组等引用字段可引用管理员可操作的资源。

### 1.4 请求与响应

- 请求与响应体为 UTF-8 JSON，字段名用小写下划线。主题导入为 `multipart/form-data`。
- `/api/v1/` 成功响应为 `{"data": …}`；无返回内容时为 204。
- 失败响应为 `{"error": {"code": "…", "message": "…", "fields": {"字段名": "原因代码"}, "detail": "…"}}`。`code` 稳定不变，界面按 `code` 与 `fields` 显示文字；`fields` 只在校验失败时出现，嵌套字段的字段名为点号连接的路径，列表项用从 0 起的序号（如 `groups.0.name`）；`detail` 只放节点、外部服务或程序返回的错误原文。
- `/data/v1/` 直接返回文档规定的对象，不套 `data`。
- 请求体上限：普通接口 1 MiB，主题导入 20 MB，`/mcp` JSON-RPC 8 MiB；`/mcp/upload/<ticket>` 不受该 JSON 上限限制，按 API60 流式传输。

### 1.5 错误码

| HTTP | `code` | 场景 |
| --- | --- | --- |
| 400 | `BAD_REQUEST` | 请求体无法解析 |
| 401 | `UNAUTHENTICATED` | 未登录、会话过期、令牌无效或过期 |
| 401 | `LOGIN_FAILED` | 用户名或密码错误，或该账号禁用了密码登录 |
| 403 | `FORBIDDEN` | 角色或令牌权限不足 |
| 403 | `CSRF_INVALID` | CSRF 令牌缺失或错误 |
| 403 | `BLOCKED` | 来源 IP 处于封禁期 |
| 404 | `NOT_FOUND` | 资源不存在或无权查看；扩展模块未开放 |
| 409 | `CONFLICT` | 唯一值重复，或当前状态不允许该操作 |
| 409 | `NODE_OFFLINE` | 节点不在线 |
| 409 | `NODE_DISABLED` | 节点本机禁用了该操作 |
| 409 | `NODE_UNSUPPORTED` | 节点不具备该能力 |
| 411 | `LENGTH_REQUIRED` | 上传缺少 Content-Length |
| 413 | `PAYLOAD_TOO_LARGE` | 超过请求体上限 |
| 422 | `VALIDATION_FAILED` | 字段校验失败 |
| 429 | `RATE_LIMITED` | 超过频率限制 |
| 502 | `UPSTREAM_FAILED` | 节点或外部服务返回失败 |
| 503 | `NODE_RELEASE_UNAVAILABLE` | 无法查询节点端发布信息 |
| 504 | `NODE_TIMEOUT` | 节点 10 秒内未返回 |
| 500 | `INTERNAL` | 主控内部错误 |

下文各接口的“错误”只列本接口特有的情况。认证、权限、CSRF、封禁、解析与内部错误按本表，不重复列出。

### 1.6 ID、时间、列表与批量

- ID 为正整数。时间字段为 UTC 毫秒时间戳。纯日期（如流量到期日期）为 `YYYY-MM-DD`，按北京时间解释。
- 管理列表一次返回全部记录。只有在线用户与封禁记录分页：`limit`（默认 25，最大 100）、`offset`（默认 0），响应含 `total`。
- 节点、监测服务按权重从高到低排列，权重相同按 ID 从小到大。
- 批量删除请求体为 `{"ids": [...]}`，在一个事务内执行：任一 ID 不存在或无权操作时全部不执行。删除单条也使用批量接口。API25 带 `uninstall` 为 `true` 时，权限与存在性校验仍整体拒绝，通过后逐节点独立处理、逐节点返回结果，见 API25。
- 面向节点的批量操作（配置、强制升级）逐节点返回结果 `{"results": [{"id", "ok", "code", "detail"}]}`；权限校验仍是任一无权则整体拒绝。

### 1.7 缓存与压缩

`/data/v1/` 响应带 `ETag`（响应内容 SHA-256 的前 16 个十六进制字符），`If-None-Match` 命中返回 304。`/data/v1/` 与 `/api/v1/` 的 JSON 由主控压缩（br 与 gzip），按 `Accept-Encoding` 选择。

### 1.8 来源 IP、限速与封禁

- 主控配置项 `trusted_proxies`（CIDR 列表，默认只含本机回环地址）指定可信代理。只有连接来自可信代理时，才从系统设置的真实 IP 请求头读取来源地址；网页请求用“前端真实 IP 请求头”，节点接入用“节点真实 IP 请求头”。勾选“使用直连 IP”时一律取连接来源地址。
- 手动封禁按规范化来源 IP 持久化，启动时加载到内存，直到管理员解封。手动封禁的请求返回 403 `BLOCKED`；页面、API、Agent、MCP、内网穿透均检查手动封禁。`/data/v1/` 的普通公开缓存数据仍不检查来源地址。
- 密码登录失败（含未知用户名、禁用密码登录）后，仅限制同 IP 的密码登录 10 秒，首次失败返回 401 `LOGIN_FAILED`，冷却期间返回 429 `RATE_LIMITED`。不累计失败次数，不延长已有冷却，冷却到期自动解除；登录验证最多 2 个并发，同 IP 最多 1 个，无等待队列。
- 会话失效、令牌无效或过期、权限不足、CSRF 错误、Agent 密钥或归属不匹配、OAuth2 授权取消、回调或提供方错误不触发 IP 封禁。无效会话按未登录处理，会话查询与续期接口的会话失效响应清除旧 Cookie；其他私有接口仅返回 401，避免并行旧请求的响应清除新登录 Cookie。
- 会话与 Bearer 认证共享最多 64 个并发校验许可（请求取消后，已开始的校验仍占用许可直到结束；无效或过期 Bearer 令牌仅走只读索引查询），Agent 控制连接握手最多 64 个并发许可且每来源 IP 每 60 秒最多准入 64 次控制连接握手。认证与握手容量不足返回 429，不封禁其他入口；OAuth2 与 MCP 沿用各自的准入限制。在线心跳另按 API08 限制。
- 自动冷却与准入状态仅存内存，过期后清理并设置容量上限，不写数据库。封禁管理只展示当前生效的手动封禁与密码登录冷却。

### 1.9 节点远程操作

需要节点实时响应的接口（读写配置、终端、文件）按下列顺序判断：节点离线返回 `NODE_OFFLINE`；节点回报已禁用返回 `NODE_DISABLED`；缺少能力返回 `NODE_UNSUPPORTED`；10 秒内无响应返回 `NODE_TIMEOUT`。强制升级（API30）按离线与禁用的顺序判断后查询节点端发布并下发 `UpdateAgent`，不等待节点结果，结果经 `UpdateResult` 异步更新 `update_error`。节点离线时不排队、不补发（API25 的“上线后卸载”除外，见 API25）。

## 2. 公开数据与心跳

### API01 实时快照

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /data/v1/live.json` |
| 权限 | 游客；只含游客可见节点 |
| 请求 | 无 |
| 响应 | `v`=1；`seq` 为生成时刻的 UTC 毫秒值，进程内严格递增（取当前 UTC 毫秒与本进程上一值加 1 中的较大者，不持久化），主控重启后继续大于之前的值；`at` 生成时间；`meta` 当前公开 meta 哈希；`online` 在线人数；`nodes` 二维数组，列顺序见 meta 的 `columns` |
| 错误 | 无 |
| 幂等与副作用 | 幂等；请求路径只返回内存中现成字节。`Cache-Control: public, max-age=0, s-maxage=<生成周期秒数>` |
| 任务来源 | D01、D02、F01–F03 |
| 完成状态 | 未开始 |

列依次为：`id`、`online`（1 在线，0 离线）、`last_active`、`cpu`（%）、`mem_used`、`swap_used`、`disk_used`（字节）、`net_up_speed`、`net_down_speed`（字节/秒）、`net_up_total`、`net_down_total`（字节）、`uptime`（秒）、`load1`、`load5`、`load15`、`tcp_count`、`udp_count`、`process_count`、`temperature`（℃）。节点没有提供的值为 `null`：Windows 节点的负载、未启用或读不到的温度、被跳过的连接数与进程数。

### API02 公开元数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /data/v1/meta/<hash>.json` |
| 权限 | 游客 |
| 请求 | 路径 `hash`：16 个十六进制字符 |
| 响应 | 见下方结构 |
| 错误 | 404：哈希不存在或已淘汰 |
| 幂等与副作用 | 幂等。`Cache-Control: public, max-age=31536000, immutable`。主控保留最近 5 版；节点被隐藏或删除时，包含它的旧版本在下一生成周期起一并淘汰 |
| 任务来源 | D02、F03、F07、H03 |
| 完成状态 | 未开始 |

结构：`v`；`site`（`name`、`custom_code`、`hide_footer`（是否隐藏首页页脚）、`resource_history`（资源历史是否启用））；`poll_interval_secs`；`columns`（`live.json` 列名数组）；节点的 `platform` 只含发行版名称，不含系统版本号；`nodes`（每项 `id`、`name`、`weight`、`region`（生效地区两位代码，未知为 `null`）、`platform`、`arch`、`cpu_model`、`cpu_cores`、`mem_total`、`swap_total`、`disk_total`、`virtualization`、`boot_time`、`public_note`）；`theme`（`id`、`name`、`version`、`sdk_version`、`assets_base`、`settings`、`fallback_enabled`；内置默认主题的 `assets_base` 为 `null`，其 `id`、`name`、`version`、`sdk_version` 取 `web/src/themes/default/theme.json`，主控编译时嵌入该文件）；`extensions`（当前对外开放的模块名数组）。

### API03 公开 1 天网络历史

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /data/v1/node/<id>/net-1d.json` |
| 权限 | 游客；节点须游客可见 |
| 请求 | 路径 `id` |
| 响应 | `v`、`node_id`、`services`（`id`、`name`）、`series`（每项 `service_id`、`t` 时间数组、`d` 延迟数组，毫秒，两位小数，全失败以 0 表示且对应 `loss` 为 100%，成功的 0 毫秒为有效值；可选 `loss` 实际探测失败百分比数组，与时间数组等长，未知为 `null`）。仅包含当前覆盖该节点且在所选时间范围内有历史记录的监测服务，不含对游客隐藏的监测服务；按 [architecture.md](architecture.md) §5 降采样（分段 30 秒，`t` 为段起点） |
| 错误 | 404：节点不存在或对游客隐藏，两种情况响应完全相同 |
| 幂等与副作用 | 幂等；按需生成并缓存 60 秒，同一节点的并发请求合并生成。`Cache-Control: public, max-age=60` |
| 任务来源 | D02、D04、F10 |
| 完成状态 | 进行中 |

### API04 公开流量与到期数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /data/v1/ext/traffic.json` |
| 权限 | 游客；只含游客可见且已配置的节点 |
| 请求 | 无 |
| 响应 | `generated_at`；`nodes`（每项 `id`、`quota_bytes`（`null` 为无限）、`direction`（`in`、`out`、`both`）、`reset_day`、`expires_on`（可为 `null`）、`used_bytes`（含校准，无数据为 `null`）） |
| 错误 | 404：模块停用，或当前主题未声明依赖 |
| 幂等与副作用 | 幂等。`Cache-Control: public, max-age=60`，每 60 秒重新生成 |
| 任务来源 | T05 |
| 完成状态 | 未开始 |

### API05 公开卡片网络信息

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /data/v1/ext/netcard.json` |
| 权限 | 游客；只含游客可见节点 |
| 请求 | 无 |
| 响应 | `generated_at`；`window_start`（本次聚合所用时间窗起点，UTC 毫秒；窗口每日一次，窗口跨午夜时取前一日的起点）；`window_start_time`（时间窗起点时刻，`HH:MM`，北京时间，即 API75 的 `window_start`；浏览器据此按当前时钟计算当前时间窗起点，见 [extensions.md](extensions.md) §3.2）；`groups`（有序数组，每项 `key`、`name`，与 API75 一致）；`nodes`（以节点 ID 字符串为键，值为 `blocked` 与 `groups`；`groups` 以分组键为键，值为 `latency_ms`（保留两位小数的毫秒数或 `null`）、`loss`（百分数或 `null`））。无可用值的分组省略 |
| 错误 | 404：模块停用，或当前主题未声明依赖 |
| 幂等与副作用 | 幂等。`Cache-Control: public, max-age=60`，每 2 分钟重新计算 |
| 任务来源 | K04 |
| 完成状态 | 未开始 |

### API06 主题静态资源

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /themes/<id>/<revision>/<path>` |
| 权限 | 游客 |
| 请求 | `revision` 为“版本号-内容哈希前 8 位”；`path` 为主题包内相对路径 |
| 响应 | `settings.json` 与 `theme.json` 以外的包内文件，按扩展名设置 `Content-Type` |
| 错误 | 404：主题、修订或文件不存在 |
| 幂等与副作用 | 幂等。`Cache-Control: public, max-age=31536000, immutable`。同版本号覆盖导入后修订改变，`assets_base` 随之改变 |
| 任务来源 | H05 |
| 完成状态 | 未开始 |

### API07 健康检查

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/health` |
| 权限 | 游客 |
| 请求 | 无 |
| 响应 | `{"data":{"status":"ok"}}`，不含版本号与其他内部信息 |
| 错误 | 未就绪时连接失败或返回 503：数据库迁移完成、面板端口监听成功后才返回 200 |
| 幂等与副作用 | 幂等，无副作用 |
| 任务来源 | S04 |
| 完成状态 | 进行中 |

### API08 在线心跳

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/presence` |
| 权限 | 游客；带有效会话时记录用户 ID；不校验 CSRF |
| 请求 | `page_id` string（页面生成的 32 个十六进制字符）；`leave` bool 可选，页面关闭时为 `true`（用 `sendBeacon` 发送，`Content-Type: text/plain`，内容仍为 JSON） |
| 响应 | 204 |
| 错误 | 422：`page_id` 格式错误；429：单个来源 IP 同时超过 50 个页面 ID，或每分钟超过 300 次请求（含注销） |
| 幂等与副作用 | 同一 `page_id` 重复上报只更新最后上报时间。记录只存内存，注销或 90 秒未上报即删除；被拒绝的请求不写记录 |
| 任务来源 | D08 |
| 完成状态 | 未开始 |

## 3. 会话与账号

### API09 登录

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/session` |
| 权限 | 游客 |
| 请求 | `username` string；`password` string |
| 响应 | `user`（`id`、`username`、`role`）、`csrf_token`、`expires_at`；下发会话 Cookie |
| 错误 | `LOGIN_FAILED`（不区分管理员账号不存在、历史成员账号与密码错误；历史成员凭据不建立管理会话）；`BLOCKED` |
| 幂等与副作用 | 每次成功新建会话；记录最后登录时间；失败按 §1.8 计数 |
| 任务来源 | M04、M17、A01 |
| 完成状态 | 未开始 |

### API10 当前会话

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/session` |
| 权限 | 登录 |
| 请求 | 无 |
| 响应 | 同 API09 |
| 错误 | `UNAUTHENTICATED` |
| 幂等与副作用 | 幂等，不续期 |
| 任务来源 | M04 |
| 完成状态 | 未开始 |

### API11 会话续期

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/session/refresh` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | 无 |
| 响应 | `expires_at` |
| 错误 | `UNAUTHENTICATED`：已过期 |
| 幂等与副作用 | 到期时间延为当前时间起 1 小时 |
| 任务来源 | M04 |
| 完成状态 | 未开始 |

### API12 登出

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `DELETE /api/v1/session` |
| 权限 | 登录 |
| 请求 | 无 |
| 响应 | 204，清除 Cookie |
| 错误 | 无 |
| 幂等与副作用 | 删除当前会话 |
| 任务来源 | M04 |
| 完成状态 | 未开始 |

### API13 个人信息

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/profile` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | 无 |
| 响应 | `id`、`username`、`role`、`ip`（本次请求的来源地址）、`server_count`（全部节点数）、`reject_password`、`oauth_bindings`（提供方名数组） |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M04、A06 |
| 完成状态 | 未开始 |

### API14 修改个人资料

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PATCH /api/v1/profile` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | `old_password` string 必填；`username` string 可选（非空）；`new_password` string 可选（不少于 6 个字符）；`reject_password` bool 可选 |
| 响应 | 204 |
| 错误 | 422：原密码错误、新密码过短、用户名为空；409：用户名重复，或开启 `reject_password` 时没有任何第三方绑定 |
| 幂等与副作用 | 成功后撤销管理员全部会话，需重新登录 |
| 任务来源 | M04、A06 |
| 完成状态 | 未开始 |

### API15 第三方登录提供方

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/oauth2` |
| 权限 | 游客 |
| 请求 | 无 |
| 响应 | `providers` 名称数组；提供方只在主控配置文件中定义（配置键见 §12.3，响应仅返回名称） |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M20 |
| 完成状态 | 未开始 |

### API16 发起第三方认证

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/oauth2/<provider>?type=login\|bind` |
| 权限 | `login` 为游客；`bind` 需登录 |
| 请求 | `type` 默认 `login` |
| 响应 | 302 到提供方授权地址；写入 300 秒有效的一次性校验 Cookie（值为 state，HttpOnly、SameSite=Lax，HTTPS 时 Secure）。回调地址用系统设置的回调域名生成，留空时用请求 `Host`。若配置主机与发起主机不同，先302到回调主机上的同一发起路径，再设置host-only Cookie；bind须在回调主机已有管理员会话。Cookie主机比较保留末尾点差异，忽略大小写和端口 |
| 错误 | 404：提供方不存在；422：未知type（fields.type=invalid）；400：Host缺失、重复或非法 |
| 幂等与副作用 | 抵达回调主机后才生成一次性 `state`，保存提供方、类型、发起用户和回调地址；有效300秒，内存最多10000条，清除过期后超限淘汰最旧。不使用PKCE |
| 任务来源 | M20 |
| 完成状态 | 未开始 |

### API17 第三方认证回调

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/oauth2/callback` |
| 权限 | 游客，校验 `state` |
| 请求 | `code`、`state` |
| 响应 | 登录成功建立会话并302到 `/admin/servers`；绑定成功302到 `/admin/profile`；失败分别302到 `/login` 或 `/admin/profile` 并带错误代码 |
| 错误 | `state` 不匹配；该第三方账号未绑定管理员（不自动创建账号）；缺少授权码或换取失败不触发封禁。回调本身带跨站导航，绑定时的管理员身份取自发起时记录的 `state`，不依赖会话 Cookie 随回调发送 |
| 幂等与副作用 | Cookie 值、查询 state 与内存记录三者一致，state 一次有效；同一 OAuth 实例的全部提供方共享 8 个并发交换许可，覆盖 token 与 userinfo 两阶段，不排队。许可已满时消费本次 state、清除校验 Cookie 并按 exchange_failed 跳转，不触发封禁。交换完成、异常或请求取消均释放许可。管理员每提供方最多一个绑定，事务内校验，外部账号不可重复绑定。失败跳转的 oauth_error 为 invalid_state、not_bound、exchange_failed、already_bound |
| 任务来源 | M20 |
| 完成状态 | 未开始 |

### API18 解除第三方绑定

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/oauth2/<provider>/unbind` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | 无 |
| 响应 | 204 |
| 错误 | 404：未绑定；409：已禁用密码登录且这是最后一个绑定 |
| 幂等与副作用 | 删除绑定；提供方已从主控配置移除时仍可解除已有绑定 |
| 任务来源 | M20、A06 |
| 完成状态 | 未开始 |

## 4. 节点

### API19 认证实时快照

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/live` |
| 权限 | 管理员；API 令牌需 `pikalot:inventory:read` |
| 请求 | 无 |
| 响应 | 格式同 API01（套 `data`）。管理员可见全部节点，受限令牌按 server_ids 过滤。`meta` 为 API20 当前版本标识 |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | D02、D03、F03 |
| 完成状态 | 未开始 |

### API20 认证元数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/meta` |
| 权限 | 管理员；API 令牌需 `pikalot:inventory:read` |
| 请求 | 无 |
| 响应 | API02 结构加 `hash`、`panel_version`、`site.dashboard_custom_code`。节点范围同 API19，其中每个节点另含 `agent_version`、`platform_version`。管理员另得 `theme.load_error`。`hash` 按本次响应中除 `hash` 外的全部内容计算，任一字段变化（含 `agent_version`、`platform_version`）时随之变化 |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | F09、H03 |
| 完成状态 | 未开始 |

### API21 节点网络历史

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/nodes/<id>/net?range=1d\|7d\|30d` |
| 权限 | 已认证管理员可取三种范围；API 令牌需 `pikalot:server:read` |
| 请求 | `range` 默认 `1d` |
| 响应 | 结构同 API03，按所选范围降采样（[architecture.md](architecture.md) §5：`1d` 分段 30 秒、`7d` 30 分钟、`30d` 2 小时）；管理员结果含对游客隐藏的监测服务 |
| 错误 | 404：节点不存在；403：令牌缺少 `pikalot:server:read`；422：`range` 非法 |
| 幂等与副作用 | 幂等；按节点与时间走索引，同一键的并发请求合并生成 |
| 任务来源 | D04、F10 |
| 完成状态 | 进行中 |

### API22 节点资源历史

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/nodes/<id>/metrics?range=1d\|7d\|30d` |
| 权限 | 管理员；API 令牌需 `pikalot:server:read` |
| 请求 | `range` |
| 响应 | `series`：`cpu`、`mem_used`、`swap_used`、`disk_used`、`process_count`、`net_up_speed`、`net_down_speed`、`tcp_count`、`udp_count`，每项为 `{t: number[], d: (number|null)[]}`，t 为 UTC 毫秒、两数组等长，缺失指标保留 null，无记录的时间段不返回；按所选范围降采样（[architecture.md](architecture.md) §5） |
| 错误 | 404：节点不可见，或资源历史未启用（响应 `fields` 无，界面按 meta 判断禁用按钮） |
| 幂等与副作用 | 幂等；启用状态由 meta 的 `site.resource_history` 给出 |
| 任务来源 | M03、F09 |
| 完成状态 | 未开始 |

公开节点的实时资源曲线使用 `GET /data/v1/node/<id>/metrics-1d.json`，响应为同一 `data.series` 结构，固定返回最近 24 小时并按 5 分钟聚合，取值规则见 [architecture.md](architecture.md) §5。隐藏或不存在的节点返回 404，不允许游客查询更长范围；主控缓存成功结果 60 秒并合并同节点的并发请求，返回 `ETag` 并支持条件请求。成功响应的 `Cache-Control` 为 `public, max-age=0, s-maxage=300`，错误响应不缓存。

### API23 节点管理列表

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/servers` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | 数组，每项：`id`、`uuid`、`name`、`weight`、`owner`（`id`、`username`）、`online`、`ipv4`、`ipv6`、`connected_address`、`connected_tls`、`agent_version`、`protocol_state`（`current`、`update_pending`、`manual_update_required`）、`update_error`、`force_update_disabled`、`remote_uninstall_disabled`、`uninstall_pending`、`uninstall_error`、`supports_terminal`、`supports_large_packet`、`enable_ddns`、`ddns_profile_ids`、`ddns_domain_override`、`hidden_for_guest`、`private_note`、`public_note`、`region_manual`、`region_detected`、`region_ip`、`region_checked_at` |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M05、M22、M23、A02、M24、N17 |
| 完成状态 | 未开始 |

节点只能由节点端首次连接时登记，没有手动新增接口。

`public_note` 是一个字符串。原始文本模式原样保存；自定义字段模式保存为下列 JSON 的文本，缺省项省略。游客公开数据（API02）原样下发该字符串。界面只解析自定义字段：能解析出 `billingDataMod` 或 `planDataMod` 时显示计费与套餐；解析失败或两个顶层键都没有时不显示。原始文本不在首页卡片与节点详情展示。

| 键 | 字段 |
| --- | --- |
| `billingDataMod` | `startDate`、`endDate`（`YYYY-MM-DD`；`0000-00-00` 表示无到期；缺省或空见下）、`autoRenewal`（字符串，`"1"` 为开启，其他值为关闭）、`cycle`（周期文字，原样显示，取值见下）、`amount`（字符串；`"0"` 为免费，`"-1"` 为按量，其他非空值为金额，原样显示） |
| `planDataMod` | `bandwidth`、`trafficVol`（字符串，原样显示）、`trafficType`（`in`、`both`、`none`；卡片不显示）、`IPv4`、`IPv6`（字符串，`"1"` 为有，其他值为无）、`networkRoute`（字符串，逗号分隔）、`extra`（字符串，逗号分隔，每项一个标签） |

周期与续期月数 `k`：`月`、`month`、`m`、`mo`、`monthly` 为 1；`季`、`q`、`qr`、`quarterly` 为 3；`半年`、`h`、`half`、`semi-annually` 为 6；`年`、`year`、`y`、`yr`、`annual` 为 12；其他取值为 1（含 `日`、`周`，展示保持现网）。后台编辑器写入的周期存储值与上表中文取值一致：日 `日`、周 `周`、月 `月`、季 `季`、半年 `半年`、年 `年`。

计费区按本节计算，两步的时间基准分开：计算 N 时以 D（续期时为 D′）的 UTC 零点为基准；续期顺延时以访客浏览器本地时区的零点（“本地零点”）为基准比较。与流量区（[extensions.md](extensions.md) §2.3，北京日历日）口径不同，各按本节。

计费剩余天数 N 与进度比例 P（`now` 为浏览器当前时刻，`D` 为 `endDate`）：

- `endDate` 以 `0000-00-00` 开头：显示“永久”，不计算。
- `endDate` 缺省或空：N 为 0，P 为 0。
- `endDate` 非空且不是合法的 `YYYY-MM-DD` 日期（不存在的日期也算）为“到期日无效”：开启自动续费时界面显示“剩余天数: 计算错误”（[ui.md](ui.md) §3.3）；未开启时按“缺省或空”处理。
- `D` 晚于 `now`，或未开启自动续费：N = 四舍五入((D 的 UTC 零点 − now) ÷ 1 天)。未开启自动续费时 P = min(1, N ÷ D 与 `startDate` 相差的整天数)，`startDate` 缺省、无效或不早于 `endDate` 时 P 为 0；开启时 P = min(1, N ÷ (30 × k))。
- 已到期且开启自动续费：D′ 为 D 每次顺延 k 个月、取首个本地零点晚于 `now` 的日期（本地零点，即访客浏览器本地时区）；N = 向下取整((D′ 的 UTC 零点 − now) ÷ 1 天) + 1；P = min(1, N ÷ (30 × k))。
- N 小于 0 为已过期，显示 −N 天。

API23 另返回 `update_channel`、`auto_update_mode`（新节点均为 `default`）、`default_update_channel`、`default_auto_update`（系统默认），以及 `reported_update_channel`、`reported_auto_update`（节点当前连接实际回报的通道与自动更新开关，未上报或离线为 `null`）。列表显示后两项，编辑弹窗使用配置值。

`update_error`、`uninstall_error` 为 `null`，或 `{"code": "<§1.5 错误码>", "detail": "<节点回报的原文>"}`，`detail` 可省略；写入与清除规则见 [dev-master.md](dev-master.md) §8.2 与 §9.1。

### API24 修改节点

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PATCH /api/v1/servers/<id>` |
| 权限 | 管理员 |
| 请求 | 全部可选：`update_channel`（`default`、`stable`、`dev`）、`auto_update_mode`（`default`、`enabled`、`disabled`）、`name`（非空）、`weight`（整数）、`region_manual`（两位代码或 `null`）、`enable_ddns`、`ddns_profile_ids`（整数数组）、`ddns_domain_override`（`null`，或以 DDNS 配置 ID 字符串为键、域名字符串数组为值的对象）、`hidden_for_guest`、`private_note`、`public_note`（字符串） |
| 响应 | 修改后的节点对象，字段与 API23 的数组项相同 |
| 错误 | 422：地区代码不在地区数据中、引用了无权使用的 DDNS 配置、字段类型错误 |
| 幂等与副作用 | 幂等；地区与可见性变化在下一生成周期进入公开数据。更新策略保存后在线下发，离线节点在下次连接时下发 |
| 任务来源 | M05、N04、M14 |
| 完成状态 | 未开始 |

### API25 删除节点

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/batch-delete` |
| 权限 | 管理员；API 令牌需 `pikalot:inventory:delete`，`uninstall` 为 `true` 时另需 `pikalot:server:delete`（§7.1） |
| 请求 | `ids`；`uninstall`（布尔，默认 `false`）；`offline_action`（`wait` 或 `delete_now`，仅 `uninstall` 为 `true` 时有效） |
| 响应 | `uninstall` 为 `false` 时 204；为 `true` 时 200，返回 `results` 数组（见下） |
| 错误 | 404；403：`server_ids` 限定的 API 令牌所请求的 ID 中任一不在名单内；409 `CONFLICT`：`uninstall` 为 `false` 时任一节点卸载进行中；422 `VALIDATION_FAILED`：`offline_action` 取值非法 |
| 幂等与副作用 | 删除节点、地区查询结果、核心流量记录、网络监测记录与资源历史，发出删除事件供扩展模块清理；断开其连接；关闭该节点全部终端、文件与内网穿透会话及数据连接，引用该节点的内网穿透规则置为停用；清除该节点的待卸载状态。节点端仍持有有效密钥时，会按新节点重新登记 |
| 任务来源 | M05、M24、N17 |
| 完成状态 | 未开始 |

`uninstall` 为 `false` 时只删除节点数据，行为不变。任一节点卸载进行中时整批拒绝（409 `CONFLICT`，不执行）。

`uninstall` 为 `true` 时，先对全部 ID 校验权限、存在性与 API 令牌的节点限定，任一不通过整体拒绝；通过后逐节点独立处理，在线节点并发下发，整个请求等待不超过 10 秒。逐节点返回 `{"results": [{"id", "status", "code", "detail"}]}`，`status` 取 `deleted`、`pending_uninstall`、`failed`。`detail` 只放节点回报的错误原文（§1.4）。本接口不适用 §1.9 的判断顺序。

逐节点按下列顺序判断；同一节点的删除数据、置待卸载与下发 `Uninstall` 串行执行（[dev-master.md](dev-master.md) §9.1）：

- 卸载进行中：`failed`，`CONFLICT`，节点不变。不论 `offline_action` 取值。
- 禁用远程卸载：`failed`，`NODE_DISABLED`，节点保留，不下发。禁用状态以节点最近一次 `Hello` 与成功下发的配置（API28、API29）两者中较新者为准，离线节点同样判断。
- 离线且未给 `offline_action`：`failed`，`NODE_OFFLINE`，节点不变。
- 离线且 `offline_action` 为 `wait`：`pending_uninstall`，节点标记待卸载；节点上线后主控补发 `Uninstall`；`Hello` 报告已禁用远程卸载时不补发（见下文 `uninstall_error` 说明）。
- `offline_action` 为 `delete_now`：`deleted`，清除待卸载状态；本次请求中的节点一律不卸载、只删除数据，即使提交时已在线。
- 在线（未给 `offline_action`，或为 `wait`）：下发 `Uninstall`（携带 `request_id`），最多等 10 秒。`accepted` 为 `deleted`；`failed` 为 `failed`，`UPSTREAM_FAILED`；`disabled` 为 `failed`，`NODE_DISABLED`；10 秒无回应为 `failed`，`NODE_TIMEOUT`。结果的记录与迟到结果的处理见 §10.2。

`uninstall_error` 只在下列情况写入：实际发出 `Uninstall` 后超过 10 秒无回应（`NODE_TIMEOUT`）；节点回报 `failed`（`UPSTREAM_FAILED`）或 `disabled`（`NODE_DISABLED`）；待卸载节点重连且 `Hello` 报告已禁用远程卸载（`NODE_DISABLED`，不下发）。`NODE_OFFLINE`、`CONFLICT` 与其他下发前判定的错误不写入。发起新的实际下发或收到 `accepted` 时清除。在线节点卸载失败后不自动重试；待卸载节点在下次连接时再下发；其他情况由用户再次删除。`accepted` 丢失或主控在删除数据前重启时，节点保留在列表中（可能显示离线），主控不自动判断是否已卸载，由用户再次删除。

界面首次提交不带 `offline_action`：在线节点照常处理，离线节点返回 `NODE_OFFLINE`。用户在弹窗中选定后，只带这些离线节点的 ID 再次提交。

### API26 刷新 IP 数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/<id>/geo/refresh` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | `region_detected`、`region_ip`、`region_checked_at` |
| 错误 | 409：节点还没有上报公网地址；502 `UPSTREAM_FAILED`：查询失败或超过 15 秒，已保存结果不变 |
| 幂等与副作用 | 与其他地区查询串行执行；不改手动地区 |
| 任务来源 | N04、M05 |
| 完成状态 | 未开始 |

### API27 读取节点配置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/servers/<id>/config` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | `report_interval_secs`、`ip_report_period_secs`、`disk_allowlist`（挂载点字符串数组）、`nic_allowlist`（网卡名到布尔值的对象）、`disable_auto_update`、`disable_command_execute`、`disable_force_update`、`disable_nat`、`disable_probe`、`disable_remote_uninstall`、`temperature`、`skip_connection_count`、`skip_process_count`、`debug` |
| 错误 | §1.9；节点回报读取失败（`ConfigData.error_code` 为 `failed`）时 502 `UPSTREAM_FAILED`，`detail` 为 `ConfigData.error` |
| 幂等与副作用 | 实时向节点读取 |
| 任务来源 | N13、N17 |
| 完成状态 | 未开始 |

读取结果另外包含 `update_channel`（默认 `default`）和 `default_update_channel`（`stable` 或 `dev`），两者为主控持久化的更新设置。

### API28 修改节点配置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PUT /api/v1/servers/<id>/config` |
| 权限 | 管理员 |
| 请求 | API27 的节点本机可写字段及可选 `update_channel`（`default`、`stable`、`dev`）；`report_interval_secs` 整数 1–4；`ip_report_period_secs` 整数 ≥ 30 |
| 响应 | 204 |
| 错误 | 422：数值超范围或白名单类型错误；§1.9；502：节点保存失败 |
| 幂等与副作用 | 节点校验并写入本机配置后应用。节点本机禁用项开启后，被禁用的能力随即拒绝新请求。节点回报保存成功后，主控将 `force_update_disabled` 与 `remote_uninstall_disabled` 更新为本次下发配置中的值（[dev-master.md](dev-master.md) §9.1） |
| 任务来源 | N13 |
| 完成状态 | 未开始 |

`disable_command_execute` 开启的节点仍接受配置读取与下发。

### API29 批量修改节点配置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/batch-config` |
| 权限 | 管理员 |
| 请求 | `ids`；`config`：API28 字段的任意非空子集 |
| 响应 | 逐节点结果（§1.6） |
| 错误 | 422：`config` 为空或超范围 |
| 幂等与副作用 | 逐节点按“读取、合并给出的字段、下发”执行，互不影响；每个节点保存成功后按 API28 更新禁用状态 |
| 任务来源 | N13、A02 |
| 完成状态 | 未开始 |

### 更新通道与 GitHub 镜像

`GET /api/v1/settings/update` 返回主控更新状态，并含 `channel`、`default_agent_channel`、`default_agent_automatic`、`github_mirrors`。管理员 `PATCH /api/v1/settings/update/channels` 可独立保存这四个字段：两个通道为 `stable` 或 `dev`，节点默认自动更新为布尔值（出厂开启），镜像为按优先级排列的 HTTPS 域名或 URL 数组（规范化末尾斜线并去重）。节点连接时 `Welcome.update_policy` 携带 `channel`（生效通道）、`github_mirrors` 与 `automatic`（可选布尔值）；配置变化后同一结构经 `UpdatePolicy` 消息下发。节点应用后以 `UpdateState` 回报实际 `channel` 和 `automatic`。旧版本忽略未知字段与消息。节点缓存通道与镜像供本机管理脚本读取。

### API30 强制升级

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/force-update` |
| 权限 | 管理员 |
| 请求 | `ids` |
| 响应 | 逐节点结果；`ok` 表示指令已送达 |
| 错误 | 503 `NODE_RELEASE_UNAVAILABLE`：无法查询节点端发布信息；逐节点 `NODE_RELEASE_UNAVAILABLE`（无对应通道发布，`detail` 指明生效通道）、`NODE_OFFLINE`、`NODE_DISABLED`、`CONFLICT`（待卸载或卸载中） |
| 幂等与副作用 | 查询节点端发布列表，按节点生效的更新通道选择最新节点端版本，下发 `UpdateAgent`；执行结果经 `UpdateResult` 更新 `update_error` |
| 任务来源 | N14、M23 |
| 完成状态 | 未开始 |

### API31 节点安装命令

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/install-command?os=linux\|windows` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | `os` 必填 |
| 响应 | `command`：从 main 获取独立管理脚本，经环境变量 `PIKALOT_AGENT_SECRET` 传入连接密钥，带 `--server`、`--tls`（按系统设置）、`--non-interactive` 与渠道参数，不指定节点端版本；执行时选择该渠道最新版本 |
| 错误 | 422：`os` 非法 |
| 幂等与副作用 | 幂等；响应含密钥，不写日志 |
| 任务来源 | M05、A02、S02、S07 |
| 完成状态 | 未开始 |

唯一管理员的连接密钥为 32 个随机字符，初始化数据库时生成，只通过安装命令提供，没有单独的查看与更换接口。已有数据库中的历史账号、密钥与节点归属关联按 [dev-master.md](dev-master.md) §2 保留，不因此获得管理权限。

### 4.1 连接设置迁移

行为规则见 [dev-master.md](dev-master.md) §5。

### API32 保存连接设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PUT /api/v1/settings/connection` |
| 权限 | 管理员 |
| 请求 | `panel_port`（1–65535）；`agent_address`（`主机:端口`）；`agent_tls` bool；`old_port_mode`（仅端口变化时必填：`coexist`、`switch_now`、`close_after_dispatch`）；`keep_ports`（仅端口变化时：要继续保留的更早旧端口数组；未列出的在本次保存时关闭） |
| 响应 | API33 的结构 |
| 错误 | 422：地址缺少端口、端口超范围，或端口变化时缺少 `old_port_mode`、`keep_ports`，或 `keep_ports` 含不在保留旧端口列表中的端口；409：新端口监听失败（`detail` 为系统错误原文），原设置全部保持不变 |
| 幂等与副作用 | 新端口先监听成功再保存并下发；覆盖未完成的旧迁移 |
| 任务来源 | M22、A05 |
| 完成状态 | 未开始 |

### API33 迁移状态

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/settings/connection` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | `panel_port`、`agent_address`、`agent_tls`、`dispatch_timeout_secs`；`migration`（无未完成节点且无保留旧端口时为 `null`）：`seq`（整数）、`target`（对象：`panel_port`、`agent_address`、`agent_tls`）、`old_ports`（数组，每项 `port`、`node_count`）、`pending`（数组，每项 `node_id`、`name`、`reason`：`no_response` 或 `connect_failed`、`detail`：节点回报的原文，`no_response` 时为 `null`）。已下发、未超过超时时长且尚无结果的未完成节点不列入 `pending`，此时 `migration` 仍非 `null` |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M22 |
| 完成状态 | 未开始 |

### API34 重试下发

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/settings/connection/retry` |
| 权限 | 管理员 |
| 请求 | `node_ids` 可选，省略为全部未完成节点 |
| 响应 | 204 |
| 错误 | 409：没有进行中的迁移 |
| 幂等与副作用 | 向在线节点重新下发并重新计时；离线节点上线时补发 |
| 任务来源 | M22 |
| 完成状态 | 未开始 |

### API35 关闭旧端口

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/settings/connection/close-ports` |
| 权限 | 管理员 |
| 请求 | `ports` 非空数组 |
| 响应 | 204 |
| 错误 | 422：`ports` 为空；404：任一端口不在保留列表中（此时一个都不关闭） |
| 幂等与副作用 | 停止监听并断开其上全部连接；尚未返回结果的节点记为“下发无响应” |
| 任务来源 | M22 |
| 完成状态 | 未开始 |

## 5. 终端与文件

终端与文件管理仅管理员可用（[data-delivery.md](data-delivery.md) §2.1），受节点“禁用命令执行”控制。浏览器连接主控，节点按 `OpenStream` 反向建立数据连接，主控转发。

### API36 创建终端会话

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/<id>/terminal` |
| 权限 | 管理员 |
| 请求 | `cols`、`rows` 正整数 |
| 响应 | `session_id` |
| 错误 | §1.9；缺少伪终端接口返回 `NODE_UNSUPPORTED`。节点回 `StreamError`：`disabled` 返回 `NODE_DISABLED`，`unsupported` 返回 `NODE_UNSUPPORTED`，`failed` 返回 502 `UPSTREAM_FAILED`（`detail` 为 `StreamError.detail`） |
| 幂等与副作用 | 通知节点启动终端，节点数据连接建立后返回（超时按 §1.9）；返回后 30 秒内浏览器未连接则回收 |
| 任务来源 | N11、A13 |
| 完成状态 | 未开始 |

### API37 终端数据连接

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/terminal/<session_id>/ws`（WebSocket） |
| 权限 | 管理员，且为会话创建者 |
| 请求 | 二进制帧为终端输入；文本帧 `{"type":"resize","cols":N,"rows":N}` |
| 响应 | 二进制帧为终端输出 |
| 错误 | 握手 404：会话不存在或已被连接 |
| 幂等与副作用 | 会话只能连接一次；任一端断开即结束会话，节点回收进程。不设空闲超时。浏览器连接前的终端输出不丢弃 |
| 任务来源 | N11、A13 |
| 完成状态 | 未开始 |

### API38 创建文件会话

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/servers/<id>/files` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | `session_id` |
| 错误 | §1.9。节点回 `StreamError` 时同 API36 |
| 幂等与副作用 | 节点数据连接建立后返回（超时按 §1.9）；返回后 30 秒内浏览器未连接则回收 |
| 任务来源 | N12、A13 |
| 完成状态 | 未开始 |

### API39 文件数据连接

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/files/<session_id>/ws`（WebSocket） |
| 权限 | 管理员，且为会话创建者 |
| 请求 | 文本帧：`{"op":"list","path"}`、`{"op":"download","path"}`、`{"op":"upload","path","size"}`、`{"op":"delete","path"}`；上传内容用二进制帧，每帧不超过 1 MiB |
| 响应 | 文本帧以 `type` 字段区分：`list`（`path`、`entries`：`name`、`type`（`dir` 或 `file`））、`download_begin`（`size`）、`done`、`error`（`detail`）；下载内容用二进制帧，每帧不超过 1 MiB |
| 错误 | 单个操作失败返回 `error` 帧，会话保持 |
| 幂等与副作用 | 同一会话一次只执行一个操作。上传覆盖同名文件。不限制文件大小。delete 只删除单文件或空目录，不递归，成功回 done；仅 MCP 使用，网页不提供删除按钮，旧节点可回 error，协议 VERSION 不变 |
| 路径与时序 | `path` 为节点本机路径，目录分隔符用 `/`（Windows 节点也接受 `\`）；网页打开时列 `/`（Windows 上为节点端进程所在盘的根目录）；`list` 响应的 `path` 为请求值。下载：`download_begin` 后发二进制帧，发完回 `done`。上传：浏览器在 `upload` 帧后连续发二进制帧，节点收满 `size` 字节并写完后回 `done`（`size` 为 0 时直接回 `done`）。传输中途失败回 `error`；浏览器随即停止发送，节点丢弃下一个文本帧之前收到的二进制帧 |
| 任务来源 | N12、A13 |
| 完成状态 | 未开始 |

## 6. 监测、任务、通知与网络服务

本节各资源仅管理员可访问。列表返回对象数组；新增返回 201 与对象；修改以完整对象整体替换，返回对象；删除用 `batch-delete`（§1.6）返回 204。对象均含只读字段 `id`、`owner_id`、`created_at`、`updated_at`；`owner_id` 保留历史数据库关联，不作为权限边界。 API 令牌还须满足 §7.1 的 scope 与节点覆盖要求。

### 6.1 监测服务

分类字段：`operator`（`ct` 电信、`cu` 联通、`cm` 移动、`other` 其他，默认 `other`）；`ip_family`（`ipv4` 默认、`ipv6`）。用于卡片自动分组，旧服务迁移时采用默认值。

对象：`name`；`weight`（默认 0）；`type`（`http` 默认、`icmp`、`tcp`）；`target`（HTTP 网址、主机名、`主机:端口`）；`interval_secs`（独立间隔，整数 ≥ 1，默认 6）；`use_default_interval`（布尔，默认 true；true 时继承系统间隔；仅提交独立间隔而省略此字段时视为 false）；`probe_mode`（`default` 跟随系统默认、`large`、`small`，仅 `tcp`）；`packet_size`（40–1400 或 `null` 跟随默认）；`cover`（`exclude` 默认，覆盖管理员可操作节点中除所列以外的全部；`include` 仅覆盖所列）；`server_ids`；`hidden_for_guest`；`notification_group_id`；`notify_failure`；`max_latency_ms`、`min_latency_ms`（默认 0）；`notify_latency`；`enable_trigger_tasks`；`failure_task_ids`、`recover_task_ids`。只读字段：`effective_interval_secs`、`effective_packet_size`、`unsupported_server_ids`（覆盖范围内不支持大包的节点）、`certificate`（`not_after`、`issuer`、`sha256`，仅 HTTPS 且已探测到时）。

### API40 监测服务列表

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/services` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | §6.1 对象数组 |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M07、A04 |
| 完成状态 | 进行中 |

### API41 新增监测服务

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/services` |
| 权限 | 管理员 |
| 请求 | §6.1 可写字段；`name`、`target` 必填 |
| 响应 | 201，对象 |
| 错误 | 422：运营商或 IP 地址类型不合法、目标格式与类型不符、尺寸超范围、引用无权操作的节点、通知组或任务 |
| 幂等与副作用 | 更新监测调度。`probe_mode` 省略时新增 TCP 服务继承系统默认；编辑时保留原 TCP 探测方式；传 `default` 则持续跟随系统设置 |
| 任务来源 | M07、M11 |
| 完成状态 | 进行中 |

### API42 修改监测服务

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PUT /api/v1/services/<id>` |
| 权限 | 管理员 |
| 请求 | §6.1 全部可写字段 |
| 响应 | 对象 |
| 错误 | 同 API41；404 |
| 幂等与副作用 | 幂等；更新监测调度 |
| 任务来源 | M07、M11 |
| 完成状态 | 进行中 |

### API43 删除监测服务

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/services/batch-delete` |
| 权限 | 管理员 |
| 请求 | `ids` |
| 响应 | 204 |
| 错误 | 404 |
| 幂等与副作用 | 停止调度并删除其监测记录；扩展模块收到删除事件 |
| 任务来源 | M07 |
| 完成状态 | 进行中 |

### 6.2 计划任务

对象：`name`；`type`（`cron` 计划任务，默认；`trigger` 触发任务）；`schedule`（含秒的六段 Cron，仅 `cron`）；`command`；`cover`（`include` 仅所列节点，默认；`exclude` 管理员可操作节点中除所列以外；`alert_node` 由触发警报的节点执行，仅 `trigger`）；`server_ids`；`notification_group_id`；`notify_success`。只读：`last_run_at`、`last_success`。

读取对象始终包含 `schedule`：`cron` 为含秒的六段 Cron 字符串，`trigger` 为 `null`。写入 `cron` 时必须提供 `schedule`，写入 `trigger` 时可省略。

### API44 任务列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/tasks`；`POST /api/v1/tasks`；`PUT /api/v1/tasks/<id>`；`POST /api/v1/tasks/batch-delete` |
| 权限 | 管理员 |
| 请求 | §6.2 可写字段；`name`、`command` 必填 |
| 响应 | 按本节总则 |
| 错误 | 422：Cron 表达式非法、`cron` 类型用了 `alert_node`；409：删除仍被监测服务或警报规则引用的任务 |
| 幂等与副作用 | 更新调度 |
| 任务来源 | M12、A12 |
| 完成状态 | 未开始 |

### API45 手动执行任务

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/tasks/<id>/run` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | 202 |
| 错误 | 409：`cover` 为 `alert_node` |
| 幂等与副作用 | 向覆盖范围内在线节点下发；离线节点与禁用命令执行的节点记为失败。结果异步更新 `last_run_at`、`last_success`，节点回报的输出与 `TaskResult.error` 只进入通知，不入库 |
| 任务来源 | M12、N10 |
| 完成状态 | 未开始 |

### 6.3 通知与通知组

通知对象：`name`；`url`；`method`（`GET` 默认、`POST`、`PATCH`、`DELETE`、`PUT`）；`content_type`（`json` 默认、`form`）；`headers`（JSON 对象文本）；`body`（JSON 对象文本模板，`GET` 不发送请求体）；`verify_tls`；`format_units`。通知组对象：`name`；`notification_ids`。

网址、请求头与请求体中的变量：`#PIKALOT#`（消息正文）、`#DATETIME#`、`#SERVER.NAME#`、`#SERVER.ID#`、`#SERVER.IP#`、`#SERVER.IPV4#`、`#SERVER.IPV6#`、`#SERVER.CPUUSED#`、`#SERVER.MEMUSED#`、`#SERVER.SWAPUSED#`、`#SERVER.DISKUSED#`、`#SERVER.MEMTOTAL#`、`#SERVER.SWAPTOTAL#`、`#SERVER.DISKTOTAL#`、`#SERVER.NETINSPEED#`、`#SERVER.NETOUTSPEED#`、`#SERVER.NETINTRANSFER#`、`#SERVER.NETOUTTRANSFER#`、`#SERVER.LOAD1#`、`#SERVER.LOAD5#`、`#SERVER.LOAD15#`、`#SERVER.TCPCONNCOUNT#`、`#SERVER.UDPCONNCOUNT#`。写入网址时做网址编码，写入 JSON 时做 JSON 转义。`format_units` 开启时，CPU、内存、交换、磁盘输出两位小数百分比，速率与流量输出带单位的可读值（速率带 `/s`）；关闭时输出原始数值。

通知使用简体中文；时间用主控本机时区并包含时区偏移。测试消息没有节点上下文，节点变量替换为空串。单位按 1024 进位（B、KB、MB、GB、TB、PB），两位小数，速率加 /s。网址变量做 URL 编码，JSON 变量做 JSON 转义，Form 编码键值；GET 不发送请求体。模板展开及编码时检查 URL、请求头与请求体合计8MiB上限，超出不发送且不截断；保存测试失败返回502、不保存。SERVER.IP以单空格连接已有IPv4与IPv6，单地址族保持原值；IPV4/IPV6分别为原地址。format_units开启时CPUUSED为两位百分比，MEM/SWAP/DISK USED按当前总量换算百分比，TOTAL与TRANSFER使用字节单位；总量未知或为0时无法计算的百分比及缺失指标为空串。消息可用率保留两位小数。

| 事件 | zh-CN 正文 | en 正文 |
| --- | --- | --- |
| 测试 | [Pikalot] 测试消息 | [Pikalot] Test message |
| 警报触发 | [警报] 节点“{节点}”触发规则“{规则}” | [Alert] Node "{node}" triggered rule "{rule}" |
| 警报恢复 | [恢复] 节点“{节点}”已从规则“{规则}”恢复 | [Recovery] Node "{node}" recovered from rule "{rule}" |
| 监测状态 | [监测] 服务“{服务}”状态变为{状态}，可用率 {百分比}%（节点“{节点}”） | [Monitor] Service "{service}" is {state}, availability {percent}% (node "{node}") |
| 延迟 | [延迟] 服务“{服务}”在节点“{节点}”的延迟 {值} ms，{方向} {阈值} ms | [Latency] Service "{service}" on node "{node}": {value} ms, {direction} {threshold} ms |
| 证书到期 | [证书] 服务“{服务}”的证书将于 {时间} 到期（节点“{节点}”） | [Certificate] Service "{service}" expires at {time} (node "{node}") |
| 证书变化 | [证书] 服务“{服务}”的证书已变化（节点“{节点}”）：颁发者 {旧} → {新}，到期时间 {旧} → {新} | [Certificate] Service "{service}" changed (node "{node}"): issuer {old} → {new}, expiry {old} → {new} |
| 任务结果 | [任务] “{任务}”在节点“{节点}”执行{成功或失败} | [Task] "{task}" on node "{node}" {succeeded or failed} |
| IP 变更 | [IP] 节点“{节点}”的公网地址已变化：{旧} → {新} | [IP] Node "{node}" public address changed: {old} → {new} |

监测错误、任务输出与错误分别另起一行附原文。监测状态为“正常 / 可用率低 / 故障”（healthy / low availability / failed）；延迟方向为“高于最大值 / 低于最小值”（above maximum / below minimum）。IP 隐藏与首次上报规则见 [dev-master.md](dev-master.md) §13.5，节点 IP 模板变量始终使用原值。

### API46 通知列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/notifications`；`POST /api/v1/notifications`；`PUT /api/v1/notifications/<id>`；`POST /api/v1/notifications/batch-delete` |
| 权限 | 管理员 |
| 请求 | §6.3 通知字段；新增与修改另有 `skip_test` bool |
| 响应 | 按本节总则；列表另含 `group_ids` |
| 错误 | 422：网址、请求头或请求体格式错误；502 `UPSTREAM_FAILED`：测试消息发送失败（非 2xx、超过 10 秒），不保存，修改时保留原记录 |
| 幂等与副作用 | `skip_test` 为假时保存前发送一条测试消息；不重试 |
| 任务来源 | M09、A10 |
| 完成状态 | 未开始 |

### API47 通知组列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/notification-groups`；`POST /api/v1/notification-groups`；`PUT /api/v1/notification-groups/<id>`；`POST /api/v1/notification-groups/batch-delete` |
| 权限 | 管理员 |
| 请求 | `name`、`notification_ids` |
| 响应 | 按本节总则 |
| 错误 | 422：引用无权操作的通知；409：删除仍被引用的通知组 |
| 幂等与副作用 | 删除通知时从各通知组移除该项 |
| 任务来源 | M09、A10 |
| 完成状态 | 未开始 |

### 6.4 警报规则

对象：`name`；`rules`（数组）；`notification_group_id`；`trigger_mode`（`always` 默认、`once`）；`failure_task_ids`；`recover_task_ids`；`enabled`。

单条规则：`type` 取 `cpu`、`memory`、`swap`、`disk`、`net_in_speed`、`net_out_speed`、`net_all_speed`、`transfer_in`、`transfer_out`、`transfer_all`、`offline`、`transfer_in_cycle`、`transfer_out_cycle`、`transfer_all_cycle`、`load1`、`load5`、`load15`、`tcp_conn_count`、`udp_conn_count`、`process_count`、`temperature_max`（节点端不采集 GPU，不支持 `gpu_max`）；`duration`（参与判定的最近采样次数，每 3 秒采样一次）；`min`、`max`（0 表示不限；百分比类为 %，速率为字节/秒，流量为字节）；`cover`（`all` 覆盖全部、`ignore` 中标记的除外；`only` 仅 `servers` 中标记的节点）；`servers`、`ignore`（各为独立的节点 ID 到布尔值映射，缺省为空；only 只使用 servers，all 只使用 ignore；false 不选中）；周期类型另有 `cycle_start`（RFC 3339）、`cycle_interval`（正整数）、`cycle_unit`（`hour` 默认、`day`、`week`、`month`、`year`）。判定规则见 [dev-master.md](dev-master.md) §13.2。

### API48 警报规则列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/alert-rules`；`POST /api/v1/alert-rules`；`PUT /api/v1/alert-rules/<id>`；`POST /api/v1/alert-rules/batch-delete` |
| 权限 | 管理员 |
| 请求 | 本节对象；高级 JSON 提交的是同一个 `rules` 数组 |
| 响应 | 按本节总则 |
| 错误 | 422：`rules` 为空、类型或单位未知、周期类型缺少周期字段 |
| 幂等与副作用 | 修改后清空该规则的触发状态 |
| 任务来源 | M10、A11 |
| 完成状态 | 未开始 |

### 6.5 动态域名解析

对象：`name`；`provider`（`dummy` 默认、`webhook`、`cloudflare`、`tencentcloud`、`he`）；`domains`（数组）；`access_id`；`access_secret`；`max_retries`（总尝试次数，整数 ≥ 1，默认 3）；`enable_ipv4`；`enable_ipv6`；`webhook_url`、`webhook_method`、`webhook_content_type`、`webhook_headers`、`webhook_body`。凭据含义：`cloudflare` 只用 `access_secret`（API 令牌）；`tencentcloud` 为 SecretId 与 SecretKey；`he` 只用 `access_secret`。Webhook 变量：`#DOMAIN#`、`#IP#`、`#TYPE#`（`A` 或 `AAAA`）、`#ACCESS_ID#`、`#ACCESS_SECRET#`。

Cloudflare 的 TTL 设60秒；腾讯云先调用 DescribeDomainPurview，读取“记录TTL最低”后使用 max(60, 最小TTL)，该字段无有效值时报告上游错误；HE 更新接口不能设置 TTL，使用提供方动态记录的300秒。 Cloudflare、腾讯云记录存在时更新，不存在时创建；HE 必须预先创建 A/AAAA 并启用动态更新，access_secret 为该主机的动态密钥，接口不支持创建记录。无地址的族跳过；dummy 不发请求，Webhook 凭据仅用于变量替换。同节点更新串行且只保留最新待处理地址。DNS 服务器接受 IP 或 IP:端口（IPv6 端口形式为 [IP]:端口，默认53），空列表使用系统解析器。官方接口：[Cloudflare DNS](https://developers.cloudflare.com/api/resources/dns/subresources/records/)、[DNSPod](https://cloud.tencent.com/document/api/1427/56166)、[TC3](https://cloud.tencent.com/document/api/1427/56189)、[HE](https://dns.he.net/docs)。

DDNS 的 access_id 与所有 webhook_* 字段可为 null；选中提供商实际使用的字段须通过对应校验，access_secret 的省略保留规则不变。Webhook选中时url必填；method、content_type、headers、body为null时分别按GET、json、{}、{}执行，存储和读取仍保留null；显式值须有效。access_secret显式空串表示清空，清空后仍须满足所选提供商凭据要求。

单次节点更新按A、AAAA顺序执行，各阶段依次处理域名；全部A成功后才进入AAAA。失败重试从失败项继续，保留本次已确认成功项，总尝试次数为max_retries且不加延迟；游标不持久化，上游已执行但响应超时等未确认结果仍可能再次执行。

DDNS域名使用ASCII/Punycode主机名，小写并去末尾点，不接受IP字面量、URL或空标签。区域发现通过当前ddns_dns_servers沿父域查询SOA，DNS传输错误不切换公共解析器；每节点串行且只保留最新IP，跨节点最多8个更新工作。Cloudflare和DNSPod分页处理全部同名同类型记录，更新仅改变地址和TTL，保留其余属性；缺记录时分别创建DNS-only或默认线路记录。

### API49 DDNS 列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ddns`；`POST /api/v1/ddns`；`PUT /api/v1/ddns/<id>`；`POST /api/v1/ddns/batch-delete` |
| 权限 | 管理员 |
| 请求 | 本节对象 |
| 响应 | 按本节总则；`access_secret` 不回传，只返回 `has_access_secret`，修改时省略表示保留原值 |
| 错误 | 422：域名为空、提供商未知、所选提供商缺少凭据或 Webhook 请求构建失败；失败不保存，修改保留全部原值 |
| 幂等与副作用 | 删除时从节点的 DDNS 配置列表移除 |
| 任务来源 | M14、A14 |
| 完成状态 | 未开始 |

创建与修改在同一写事务内校验最终配置。Webhook 变量使用合并后的有效 access_secret：修改时省略保留旧值，显式空串按清空处理；请求无法构建时返回对应 webhook_* 字段错误。保存校验只构建请求，不调用 Webhook。

### 6.6 内网穿透

对象：`name`；`server_id`；`local_address`（`地址:端口`）；`domain`；`enabled`。domain 只接受无协议、端口、路径的主机名，拒绝 IP 字面量和 localhost。匹配忽略大小写、端口及末尾点。主控解析访客 IP 并校验封禁后，按当前设置优先保护保留 Host、节点对接地址主机、OAuth2 回调域名主机；其余命中启用规则的请求才经节点数据连接转发。

每 HTTP 请求一条 OpenStream，用 hyper HTTP/1.1 在隧道转发，保留方法、路径、查询与请求头（含 Host），不追加 X-Forwarded-*；请求体和响应体流式，不套用面板请求体限制、压缩或缓存头改写，101 后双向拷贝。节点离线、禁用、StreamError、本地连接失败返回 502；建立数据连接超时30秒返回504，错误不含内部细节。未命中或规则停用时进入面板路由。

### API50 内网穿透列表、新增、修改、删除

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/nat`；`POST /api/v1/nat`；`PUT /api/v1/nat/<id>`；`POST /api/v1/nat/batch-delete` |
| 权限 | 管理员 |
| 请求 | 本节对象 |
| 响应 | 按本节总则 |
| 错误 | 422：本地服务格式错误、节点无权操作；409：域名已被使用、属于系统设置“保留 Host”，或等于本次请求的 `Host`、节点对接地址或 OAuth2 回调域名的主机名 |
| 幂等与副作用 | 修改后立即生效；停用或删除时断开其现有连接 |
| 任务来源 | M15、N15、A14 |
| 完成状态 | 未开始 |

## 7. 安全记录与令牌

### API52 在线用户

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/online-users` |
| 权限 | 管理员 |
| 请求 | `limit`、`offset` |
| 响应 | `total`；`items`：`ip`、`user_id`（游客为 `null`）、`connected_at` |
| 错误 | 无 |
| 幂等与副作用 | 幂等；数据来自心跳内存记录，按连接时间从新到旧 |
| 任务来源 | A16、D08 |
| 完成状态 | 未开始 |

### API53 封禁来源地址

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/online-users/batch-block` |
| 权限 | 管理员 |
| 请求 | `ips` 非空数组 |
| 响应 | 204 |
| 错误 | 422：地址非法；409：包含当前请求的来源地址 |
| 幂等与副作用 | 写入手动封禁记录，删除该地址的心跳记录并断开其节点、终端与文件连接 |
| 任务来源 | M17、A16 |
| 完成状态 | 未开始 |

### API54 封禁记录

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/waf` |
| 权限 | 管理员 |
| 请求 | `limit`、`offset` |
| 响应 | `total`；`items`：`ip`、`kind`（`manual`、`login_cooldown`）、`reason`（`manual`、`login_failed`）、`blocked_at`、`expires_at`（手动封禁为 null） |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M17、A16 |
| 完成状态 | 未开始 |

### API55 解封

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/waf/batch-unblock` |
| 权限 | 管理员 |
| 请求 | `ips` 非空数组 |
| 响应 | 204 |
| 错误 | 422：地址非法 |
| 幂等与副作用 | 删除这些地址的全部记录；地址无记录时忽略 |
| 任务来源 | M17、A16 |
| 完成状态 | 未开始 |

### 7.1 API 令牌权限

权限标识格式为 `pikalot:<资源>:<动作>`，`pikalot:<资源>:*` 表示该资源全部动作。

| 标识 | 覆盖 |
| --- | --- |
| `pikalot:inventory:read`、`:delete` | 节点清单读取（API19–API20、API23）、删除节点（API25） |
| `pikalot:server:read` | 节点详情与历史（API21、API22、API27） |
| `pikalot:server:write` | API24、API26、API28–API30 |
| `pikalot:server:delete` | 文件删除类能力（MCP `fs.delete`）；API25 带 `uninstall` 为 `true` 时也需要 |
| `pikalot:server:exec` | API36、API37 与 MCP `server.exec`（均限管理员） |
| `pikalot:service:read\|write\|delete` | API40–API43 |
| `pikalot:cron:read\|write\|delete\|exec` | API44；`exec` 为 API45 |
| `pikalot:alertrule\|notification\|notification-group\|ddns\|nat:read\|write\|delete` | API46–API50 对应资源 |
| `pikalot:admin:*` | API32–API35、API52–API55、API61–API70（仅管理员可签发；扩展接口拒绝令牌） |
| `pikalot:*` | 全部权限（仅管理员可签发） |

全部 API 令牌由唯一管理员创建，以管理员身份调用接口；历史成员不能通过令牌获得权限。文件管理（API38、API39）同时需要 server:read、server:write 与 server:delete；API25 的 uninstall=true 还需 server:delete。未列出的认证接口默认拒绝令牌，API12–API14、API18、API56–API58 及 `/api/v1/ext/*` 均拒绝令牌。请求携带 Bearer 时优先按令牌认证，不回退 Cookie，也不检查 CSRF；无效或过期令牌返回 401，不触发封禁，成功更新 last_used_at。

`server_ids` 非空的令牌只见其节点子集。服务、任务、警报与穿透资源的创建、修改、删除、执行要求实际覆盖为显式列出的子集，全部覆盖、排除式覆盖与 alert_node 均返回403；列表只返回满足该条件的资源，单项范围外返回404。警报的每条条件均须 only，所有 true 节点均为子集。节点级写操作引用 DDNS 配置时按节点范围检查；通知、通知组、DDNS配置本身不受节点限制。引用节点须存在且满足令牌节点范围，通知组、任务、DDNS 等引用须存在；owner_id 保留历史关联，不新增成员权限。

### API56 令牌列表

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/api-tokens` |
| 权限 | 管理员；只返回管理员创建的令牌；拒绝 API 令牌 |
| 请求 | 无 |
| 响应 | `id`、`name`、`scopes`、`server_ids`、`expires_at`（`null` 为永不过期）、`last_used_at` |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | M18、A17 |
| 完成状态 | 未开始 |

### API57 创建令牌

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/api-tokens` |
| 权限 | 登录；拒绝 API 令牌 |
| 请求 | `name`（非空，最长 128 字节）；`scopes`（1–32 项）；`server_ids`（可选，最多 1000 个）；`expires_in_days`（0–3650，默认 90，0 永不过期） |
| 响应 | 201：`id`、`token`（明文只在这里返回一次） |
| 错误 | 422：字段或 scope 格式错误、节点不存在 |
| 幂等与副作用 | 只保存令牌的 SHA-256。`server_ids` 非空时只能访问列出的节点 |
| 任务来源 | M18、A17 |
| 完成状态 | 未开始 |

### API58 吊销令牌

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `DELETE /api/v1/api-tokens/<id>` |
| 权限 | 管理员可吊销任意令牌；拒绝 API 令牌 |
| 请求 | 无 |
| 响应 | 204 |
| 错误 | 404 |
| 幂等与副作用 | 立即失效 |
| 任务来源 | M18、A17 |
| 完成状态 | 未开始 |

### API59 MCP 端点

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /mcp`；`GET` 与 `DELETE` 返回 405 |
| 权限 | 只接受 API 令牌 |
| 请求 | 协议版本 2025-11-25 的无会话 Streamable HTTP JSON-RPC 请求（仅 POST 请求与响应，不用 SSE）；方法 `initialize`、`notifications/initialized`、`ping`、`tools/list`、`tools/call` |
| 响应 | JSON-RPC 响应；不发中途通知、不建立SSE或会话 |
| 错误 | 开关关闭返回JSON-RPC -32002；未知方法 -32601；每令牌超过10次/秒、120次/分钟，或全局128个在途MCP请求已满，返回HTTP429与JSON-RPC -32029（data.code=RATE_LIMITED） |
| 幂等与副作用 | 每次工具调用写审计记录：时间、用户 ID、令牌 ID、工具、节点 ID、参数 SHA-256、参数摘要（最长 512 字符，不含文件内容与凭据）、结果、错误码、错误信息（最长 512）、耗时、来源 IP；保留 90 天；写审计失败只记日志。审计记录没有查询界面与接口 |
| 任务来源 | M19 |
| 完成状态 | 未开始 |

| 工具 | 所需权限 |
| --- | --- |
| `meta.whoami` | 任意有效令牌 |
| `server.list` | `inventory:read` |
| `server.get` | `server:read` |
| `server.exec` | `server:exec`（超时与输出上限同 N10） |
| `fs.list`、`fs.read`、`fs.download_url` | `server:read` |
| `fs.write`、`fs.upload_url` | `server:write` |
| `fs.delete` | `server:delete` |

`fs.*` 与 `server.exec` 只接受管理员创建且具有所需 scope 的令牌，并受节点“禁用命令执行”控制。

MCP 动态入口校验：Host 必须是系统 reserved_hosts、agent_address、oauth2_callback_host 中的规范主机或回环主机。Origin 存在时，协议、主机和有效端口必须与本次有效请求同源；无 Origin 的原生客户端可凭令牌访问。额外面板入口通过已有 reserved_hosts 配置，不增加独立白名单设置。有效协议遵循 §1.2 的可信代理规则。


认证和 Host/Origin 校验通过后，先检查 MCP 开关并计入每令牌限流，再读取或解析请求体；畸形 JSON 同样计数。准入拒绝尚未解析请求 ID，JSON-RPC 错误的 id 为 null。

| 工具 | 参数 | 返回 |
| --- | --- | --- |
| meta.whoami | 无 | user_id、username、role、scopes、server_ids、expires_at |
| server.list | 无 | 范围内节点数组，每项 id、name、online |
| server.get | server_id | API23单节点对象：id、uuid、name、weight、owner、online、ipv4、ipv6、connected_address、connected_tls、agent_version、protocol_state、update_error、force_update_disabled、remote_uninstall_disabled、uninstall_pending、uninstall_error、supports_terminal、supports_large_packet、enable_ddns、ddns_profile_ids、ddns_domain_override、hidden_for_guest、private_note、public_note、region_manual、region_detected、region_ip、region_checked_at |
| server.exec | server_id、command | success、exit_code、output、truncated、duration_ms、error |
| fs.list | server_id、path | path、entries（name、type） |
| fs.read | server_id、path | content、encoding（utf8或base64）、truncated，最多1 MiB |
| fs.write | server_id、path、content、encoding（默认utf8） | size，受/mcp请求体8 MiB限制 |
| fs.delete | server_id、path | 空对象 |
| fs.download_url、fs.upload_url | server_id、path | url、expires_at |

工具失败返回 isError=true 的结果与简短原因；不记录命令输出、文件内容、密钥或令牌。审计摘要仅含工具、节点与安全的参数形状，不含命令或文件内容。

已接受的工具调用在请求断开、MCP关闭、令牌吊销或过期时取消等待，仍保存脱敏错误审计；关闭后重开不会恢复旧票据或旧调用。撤销广播丢项时重新检查绑定令牌的实际状态，不将其他令牌的广播积压视为当前令牌失效。
### API60 MCP 文件中转

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /mcp/download/<ticket>`；`POST /mcp/upload/<ticket>` |
| 权限 | 凭 `fs.download_url`、`fs.upload_url` 返回的一次性票据 |
| 请求 | 上传为文件原始字节，必须有 Content-Length；缺少时411，不限制文件大小，不受/mcp的8 MiB JSON上限影响 |
| 响应 | 下载为文件内容；上传为 204 |
| 错误 | 404：票据不存在、过期（5 分钟）、已使用、绑定令牌已吊销或过期、MCP已关闭 |
| 幂等与副作用 | 票据只存内存，一次有效并绑定令牌、节点、路径与方向；链接使用签发请求的有效协议和Host。经节点数据连接流式转发，不落盘；任一侧中断即回收另一侧 |
| 任务来源 | M19 |
| 完成状态 | 未开始 |


MCP文件资源上限：最多1024张未消费票据，路径及绑定令牌身份、scope、节点集合等变长数据合计按4MiB预算计费；签发前清理过期项，容量仍满时工具返回isError=true、RATE_LIMITED，不驱逐有效票据。全局最多32条在途MCP文件会话，超限时工具返回RATE_LIMITED、文件HTTP返回429。单会话入/出各最多缓存1帧，二进制帧最多1MiB，文件元数据与操作文本最多8MiB，超出以UPSTREAM_FAILED终止；文件总大小仍不限。票据HTTP沿用MCP的Host/Origin策略。上传缺少Content-Length返回411且保留未消费票据，非法长度返回400；只在有效请求开始时原子消费，方向不符返回404。

## 8. 系统设置与主题

### API61 读取系统设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/settings` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | `site_name`、`hide_footer`（布尔，默认 `false`）、`custom_code`、`dashboard_custom_code`、`oauth2_callback_host`、`reserved_hosts`、`default_packet_size`（出厂 1200）、`default_probe_mode`（出厂 `small`）、`default_probe_interval_secs`（正整数，出厂 6）、`dispatch_timeout_secs`（默认 60）、`ddns_dns_servers`、`web_real_ip_header`、`web_use_direct_ip`、`agent_real_ip_header`、`agent_use_direct_ip`、`ip_change_notify`（`enabled`、`cover`（`exclude` 默认、`include`）、`server_ids`、`notification_group_id`、`show_full_ip`）、`mcp_enabled`（默认 `false`）。两个“使用直连 IP”出厂为开启 |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | A05、M13、M22 |
| 完成状态 | 未开始 |

### API62 修改系统设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PATCH /api/v1/settings` |
| 权限 | 管理员 |
| 请求 | API61 任意字段子集。连接三项走 API32，主题走 API65 |
| 响应 | 修改后的设置 |
| 错误 | 422：`default_packet_size` 不在 40–1400、`dispatch_timeout_secs` 不在 10–3600、DNS 地址非法、请求头名非法，或下列P5字段非法 |
| 幂等与副作用 | 幂等。默认尺寸只影响跟随默认的监测点（重新下发后生效）；默认探测方式及间隔影响选择继承的监测点，显式配置不变；P5设置修改立即生效 |
| 任务来源 | A05、M07、N09 |
| 完成状态 | 进行中 |

P5设置校验：reserved_hosts 为ASCII DNS主机名数组（可用localhost），去末尾点并小写保存，不接受IP字面量；oauth2_callback_host 为空、同类主机名或主机:端口，端口1–65535；ddns_dns_servers 按 §6.5，端口非零；ip_change_notify 是包含API61所列全部字段的对象，cover 为 exclude/include，server_ids 与 notification_group_id 须存在，组可为null，启用而无组时不发送；mcp_enabled 为布尔。引用检查与写入同事务，任一字段失败整体回滚。错误按422的fields返回。令牌节点范围非空时，修改ip_change_notify还须在同一写事务校验旧值与新值：二者均为include且全部节点属于令牌子集，否则403并整体回滚；该要求同样适用于enabled=false的配置。

### API63 主题列表

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/themes` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | 每项：`id`、`name`、`version`、`author`、`sdk_version`、`requires`、`optional`、`settings_schema`、`assets_base`、`official`（本项目内置的主题为真，导入的为假；界面据此显示“官方”标记，见 [ui.md](ui.md) §4.3）、`builtin`、`active`、`missing_extensions`、`load_error`（主控能发现的错误：文件缺失或清单损坏） |
| 错误 | 无 |
| 幂等与副作用 | 幂等 |
| 任务来源 | A09、H04、H05 |
| 完成状态 | 未开始 |

### API64 主题回退开关

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PUT /api/v1/themes/fallback` |
| 权限 | 管理员 |
| 请求 | `enabled` bool（出厂 `false`） |
| 响应 | 204 |
| 错误 | 无 |
| 幂等与副作用 | 幂等；经 meta 的 `theme.fallback_enabled` 下发 |
| 任务来源 | A09、H05 |
| 完成状态 | 未开始 |

### API65 启用主题

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/themes/<id>/activate` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | 204 |
| 错误 | 404；409：`requires` 中的模块未启用、`sdk_version` 主版本不匹配 |
| 幂等与副作用 | 幂等；主题页“启用”调用本接口；系统设置页的主题下拉改选后只显示样例，点整页“确认”时才调用；扩展公开端点随主题声明开放或关闭 |
| 任务来源 | H05、A09 |
| 完成状态 | 未开始 |

### API66 读取与保存主题设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/themes/<id>/settings`；`PUT /api/v1/themes/<id>/settings` |
| 权限 | 管理员 |
| 请求 | `PUT`：`values` 对象，结构符合 `settings_schema` |
| 响应 | `values`（缺省项以默认值补齐） |
| 错误 | 422：按结构与网络颜色规则（[themes.md](themes.md) §1）逐项校验，`fields` 指出错误项 |
| 幂等与副作用 | 整体替换；启用中主题的设置经新 meta 下发 |
| 任务来源 | H04 |
| 完成状态 | 未开始 |

### API67 还原主题设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/themes/<id>/settings/reset` |
| 权限 | 管理员 |
| 请求 | 无 |
| 响应 | 默认 `values` |
| 错误 | 404 |
| 幂等与副作用 | 只影响该主题设置 |
| 任务来源 | H04 |
| 完成状态 | 未开始 |

### API68 上传主题包

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/themes/import` |
| 权限 | 管理员 |
| 请求 | `multipart/form-data`，字段 `package`（zip 或 tar.gz，≤ 20 MB） |
| 响应 | `import_id`、`id`、`name`、`new_version`、`installed_version`（未安装为 `null`）、`has_settings`、`builtin` |
| 错误 | 413；422：格式与扩展名不符、加密、解压后超过 50 MB、清单缺字段、`sdk_version` 缺失、路径穿越、非普通文件条目 |
| 幂等与副作用 | 解压到临时目录并校验，不改动已安装主题；10 分钟内未确认即清理 |
| 任务来源 | H05 |
| 完成状态 | 未开始 |

### API69 确认导入

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `POST /api/v1/themes/import/<import_id>/confirm` |
| 权限 | 管理员 |
| 请求 | `import_settings` bool |
| 响应 | `id`、`settings_imported`、`settings_error` |
| 错误 | 404：已过期；422：内置默认主题的包内没有设置 |
| 幂等与副作用 | 安装或替换主题；设置校验失败时主题照常安装、不导入设置并返回原因；内置默认主题只导入设置 |
| 任务来源 | H05 |
| 完成状态 | 未开始 |

### API70 导出与删除主题

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/themes/<id>/export?include_settings=true\|false`；`DELETE /api/v1/themes/<id>` |
| 权限 | 管理员 |
| 请求 | `include_settings` 默认 `false` |
| 响应 | 导出：zip 文件；删除：204 |
| 错误 | 409：删除内置主题或启用中的主题 |
| 幂等与副作用 | 导出的 `settings.json` 只含主题设置值；删除同时删除该主题设置 |
| 任务来源 | H05、A09 |
| 完成状态 | 未开始 |

## 9. 扩展模块

扩展接口路径前缀为 `/api/v1/ext/<模块>/`。公开数据见 API04、API05。模块停用时认证数据与公开数据返回 404，管理接口仍可读写配置。

### API71 模块开关

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ext/<module>/module`；`PUT /api/v1/ext/<module>/module`（`module` 为 `traffic` 或 `netcard`） |
| 权限 | 管理员 |
| 请求 | `PUT`：`enabled` bool |
| 响应 | `enabled`、`used_by_theme`（当前主题是否声明依赖） |
| 错误 | 409：停用启用中主题 `requires` 的模块 |
| 幂等与副作用 | 幂等；停用保留已有数据。两个模块出厂启用 |
| 任务来源 | T01、K01 |
| 完成状态 | 未开始 |

### API72 流量节点配置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ext/traffic/nodes`；`PUT /api/v1/ext/traffic/nodes/<id>`；`DELETE /api/v1/ext/traffic/nodes/<id>` |
| 权限 | 管理员 |
| 请求 | `PUT`：`quota_bytes`（正整数或 `null` 无限；界面按十进制单位换算）、`direction`（`in` 入站、`out` 出站、`both` 双向，与 [extensions.md](extensions.md) §2.1 及 `ext_traffic_config` 一致）、`reset_day`（1–31）、`expires_on`（可 `null`）、`count_from`（统计起始时间，UTC 毫秒整数，必填，见 [extensions.md](extensions.md) §2.1） |
| 响应 | 列表含全部节点：`id`、`name`、`config`（未配置为 `null`）、`used_bytes`、`period_start`、`calibration` |
| 错误 | 404；422 |
| 幂等与副作用 | 改重置日或计费方向后对当前周期重新求和；删除配置后卡片不再显示该区块，累计记录保留 |
| 任务来源 | T03、T06 |
| 完成状态 | 未开始 |

### API73 流量校准

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `PUT /api/v1/ext/traffic/nodes/<id>/calibration`；`DELETE` 同路径 |
| 权限 | 管理员 |
| 请求 | `used_bytes`（≥ 0，当前周期实际已用量） |
| 响应 | 204 |
| 错误 | 404：节点未配置 |
| 幂等与副作用 | 保存录入值、录入时测量值与周期起点；进入其他周期自动失效 |
| 任务来源 | T04 |
| 完成状态 | 未开始 |

### API74 流量认证数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ext/traffic/summary` |
| 权限 | 登录 |
| 请求 | 无 |
| 响应 | 结构同 API04；范围为游客可见节点加有权查看的节点，仅已配置的 |
| 错误 | 404：模块停用，或当前主题未声明依赖 |
| 幂等与副作用 | 幂等 |
| 任务来源 | T09 |
| 完成状态 | 未开始 |

### API75 卡片网络信息设置

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ext/netcard/settings`；`PUT` 同路径 |
| 权限 | 管理员 |
| 请求 | `auto_by_operator`（布尔，默认 true，按节点覆盖范围自动匹配 IPv4 运营商分类）；`groups`（每组 `key`、`name`、`service_ids`，分组与匹配规则见 [extensions.md](extensions.md) §3.1）；`window_start`（`HH:MM`，默认 `14:00`）；`window_hours`（整数 1–24，默认 12）；`reference_service_id`（可 `null`） |
| 响应 | 设置对象。组按 `ct`、`cu`、`cm` 顺序返回，名称固定为电信、联通、移动 |
| 错误 | 422：分组键重复或无法归属三网、引用不存在的监测服务、时间或时长非法 |
| 幂等与副作用 | 幂等；保存后立即重新计算一次 |
| 任务来源 | K03 |
| 完成状态 | 未开始 |

### API76 卡片网络认证数据

| 项目 | 内容 |
| --- | --- |
| 方法与路径 | `GET /api/v1/ext/netcard/summary` |
| 权限 | 登录 |
| 请求 | 无 |
| 响应 | 结构同 API05；范围同 API74 |
| 错误 | 404：模块停用，或当前主题未声明依赖 |
| 幂等与副作用 | 幂等；只读内存中的计算结果 |
| 任务来源 | K06 |
| 完成状态 | 未开始 |

## 10. 节点接入协议

协议定义位于 `agent/protocol/`，主控以路径依赖引用。基础通道与版本规则见 [architecture.md](architecture.md) §4.6。

### 10.1 连接

| 项目 | 规则 |
| --- | --- |
| 控制连接 | `GET /agent/v1/ws`（WebSocket，HTTP/1.1），节点按本机 TLS 设置使用 `wss` 或 `ws` |
| 帧 | 控制连接的每个二进制帧是一个 Protobuf `Envelope`，内含且只含一条消息；控制连接单帧上限 2 MiB（数据连接见 §10.4） |
| 字段编号 | `Envelope` 中 1–19 保留给基础通道：`Hello`=1、`Welcome`=2、`Reject`=3、`UpdateAgent`=4、`UpdateResult`=5、`Uninstall`=6、`UninstallResult`=7；业务消息从 20 起，编号见 §10.3。已发布的编号不改含义、不复用 |
| 握手 | 节点连接后 10 秒内发送 `Hello`；主控回 `Welcome` 或 `Reject` |
| 探测连接 | `Hello.probe` 为真，仅用于连接设置迁移前验证新地址与 TLS 设置（[dev-agent.md](dev-agent.md) §7）。主控按同样规则认证（含封禁），通过回 `Welcome`，否则回 `Reject`；它不算控制连接：不关闭该 UUID 现有的控制连接，不登记节点，不更新节点资料、最后活跃时间、在线状态与迁移状态，不下发任何指令。节点收到 `Welcome` 即关闭；主控在发出回复 10 秒后关闭仍未关闭的探测连接 |
| 保活 | 双方每 30 秒发 ping；90 秒内没有收到任何帧即断开 |
| 在线判定 | 主控收到节点任意帧即刷新最后活跃时间 |
| 重连 | 1 秒起逐次翻倍，最长 30 秒，握手成功后复位；发出 `accepted` 的节点端服务进程例外（[dev-agent.md](dev-agent.md) §9.4） |
| 断线期间 | 监测结果、任务结果与指标不缓存、不补发 |
| 时间 | 结果的时间取主控接收时间 |

`Reject` 原因：`auth_failed`（密钥无效）、`owner_mismatch`（UUID 关联到其他账号）。手动封禁期内的节点接入返回 HTTP 403，握手准入超限返回 HTTP 429（§1.8），均不发送 `Reject`。节点记录原因后按重连间隔继续尝试；`reason` 为未知取值时同样记录原值并继续尝试（§10.2）。

### 10.2 基础通道消息

Envelope 的 `payload` 为 oneof，每帧恰好设置一条消息，字段编号即下表的 Envelope 编号。字段约定与校验见 §10.5。

基础通道的枚举允许追加新编号。接收方遇到 0 或未列出的枚举取值时：`RejectReason` 记录原值，并按其他 `Reject` 处理（§10.1）；主控收到的 `UpdateStatus` 与 `UninstallStatus` 按失败处理，保留 `error` 原文，不丢弃该消息。业务消息的枚举规则见 §10.5。

| Envelope 编号 | 消息 | 方向 |
| --- | --- | --- |
| 1 | `Hello` | 节点 → 主控 |
| 2 | `Welcome` | 主控 → 节点 |
| 3 | `Reject` | 主控 → 节点 |
| 4 | `UpdateAgent` | 主控 → 节点 |
| 5 | `UpdateResult` | 节点 → 主控 |
| 6 | `Uninstall` | 主控 → 节点 |
| 7 | `UninstallResult` | 节点 → 主控 |

#### Hello（编号 1，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `protocol_version` | uint32 | 否 | — | 节点端协议版本，从 1 起，与 `agent/protocol/VERSION` 一致 |
| 2 | `agent_version` | string | 否 | — | 节点端版本号，即 `agent-v` 标签去掉前缀后的值，可含 `+` |
| 3 | `os` | string | 否 | — | `linux` 或 `windows` |
| 4 | `arch` | string | 否 | — | `x86_64` 或 `aarch64`；Windows 节点为 `x86_64` |
| 5 | `secret` | string | 否 | — | 连接密钥，非空，不写日志 |
| 6 | `uuid` | string | 否 | — | 节点 UUID，非空，格式见 §10.5 |
| 7 | `server_address` | string | 否 | — | 实际使用的对接地址，`主机:端口`，节点配置的原样字符串，不解析域名，非空，格式见 §10.5 |
| 8 | `tls` | bool | 否 | — | 实际使用的 TLS 设置，真为 WSS，假为 WS |
| 9 | `force_update_disabled` | bool | 否 | — | 是否开启“禁用强制更新” |
| 10 | `remote_uninstall_disabled` | bool | 否 | — | 是否开启“禁用远程卸载” |
| 11 | `probe` | bool | 否 | — | 是否为探测连接（§10.1）；正式控制连接为假 |

#### Welcome（编号 2，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `protocol_version` | uint32 | 否 | — | 主控协议版本，从 1 起 |

#### Reject（编号 3，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `reason` | `RejectReason` | 否 | — | 拒绝原因，取值见下 |
| 2 | `detail` | string | 否 | — | 说明，可为空 |

`RejectReason`（编号 0 为 `REJECT_REASON_UNSPECIFIED`，见 §10.5）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `REJECT_REASON_AUTH_FAILED` | `auth_failed` | 连接密钥无效 |
| 2 | `REJECT_REASON_OWNER_MISMATCH` | `owner_mismatch` | UUID 关联到其他账号 |

#### UpdateAgent（编号 4，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `version` | string | 否 | — | 目标节点端版本号，非空 |

#### UpdateResult（编号 5，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `version` | string | 否 | — | 目标版本号，与 `UpdateAgent.version` 相同 |
| 2 | `status` | `UpdateStatus` | 否 | — | 结果，取值见下 |
| 3 | `error` | string | 否 | — | 错误原文，无则为空 |

`UpdateStatus`（编号 0 为 `UPDATE_STATUS_UNSPECIFIED`）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `UPDATE_STATUS_SUCCEEDED` | `succeeded` | 更新成功；目标版本与当前版本相同时也为此值 |
| 2 | `UPDATE_STATUS_DOWNLOAD_FAILED` | `download_failed` | 下载失败 |
| 3 | `UPDATE_STATUS_VERIFY_FAILED` | `verify_failed` | SHA-256 校验不一致 |
| 4 | `UPDATE_STATUS_ROLLED_BACK` | `rolled_back` | 新版本启动失败，已回滚旧版本 |
| 5 | `UPDATE_STATUS_DISABLED` | `disabled` | 节点开启“禁用强制更新”，拒绝 `UpdateAgent` |

#### Uninstall（编号 6，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 卸载请求标识，生成规则见 §10.5 |

#### UninstallResult（编号 7，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 原样回带 `Uninstall.request_id` |
| 2 | `status` | `UninstallStatus` | 否 | — | 结果，取值见下 |
| 3 | `error` | string | 否 | — | 错误原文，无则为空 |

`UninstallStatus`（编号 0 为 `UNINSTALL_STATUS_UNSPECIFIED`）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `UNINSTALL_STATUS_ACCEPTED` | `accepted` | 卸载进程已启动，或卸载已在进行中 |
| 2 | `UNINSTALL_STATUS_DISABLED` | `disabled` | 节点开启“禁用远程卸载”，节点端继续运行 |
| 3 | `UNINSTALL_STATUS_FAILED` | `failed` | 卸载进程启动失败，或正在更新 |

`request_id` 由主控生成，节点在 `UninstallResult` 中原样回带。主控为每个节点保存最近一次卸载请求的 `request_id`（`nodes.uninstall_request_id`，[dev-master.md](dev-master.md) §8.2）。`UninstallResult` 的 `request_id` 与之相等时，无论是否超过 10 秒，按同一规则处理：`accepted` 删除节点数据；`disabled` 将 `remote_uninstall_disabled` 置为开启并记录原因；`failed` 记录原因。`status` 为未知取值时按 `failed` 处理。不相等的结果忽略。

成功结果在新版本连上主控后发送。首个协议版本为 1。

### 10.3 业务消息

双方收发各自支持的消息，不以协议版本是否相同限制业务通信。未知消息、未知字段忽略，已知字段按既定语义处理（[architecture.md](architecture.md) §4.6）。Envelope 编号与方向如下，字段约定见 §10.5。

| Envelope 编号 | 消息 | 方向 |
| --- | --- | --- |
| 20 | `HostInfo` | 节点 → 主控 |
| 21 | `Metrics` | 节点 → 主控 |
| 22 | `PublicIp` | 节点 → 主控 |
| 23 | `ProbeResult` | 节点 → 主控 |
| 24 | `TaskResult` | 节点 → 主控 |
| 25 | `EndpointResult` | 节点 → 主控 |
| 26 | `ConfigData` | 节点 → 主控 |
| 27 | `ConfigSetResult` | 节点 → 主控 |
| 28 | `StreamError` | 节点 → 主控 |
| 29 | `ProbeTask` | 主控 → 节点 |
| 30 | `SwitchEndpoint` | 主控 → 节点 |
| 31 | `RunTask` | 主控 → 节点 |
| 32 | `ConfigGet` | 主控 → 节点 |
| 33 | `ConfigSet` | 主控 → 节点 |
| 34 | `OpenStream` | 主控 → 节点 |
| 35 | `UpdatePolicy` | 主控 → 节点 |
| 36 | `UpdateState` | 节点 → 主控 |

#### HostInfo（编号 20，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `platform` | string | 否 | — | 发行版名称，不含版本号 |
| 2 | `platform_version` | string | 否 | — | 系统版本号 |
| 3 | `cpu_model` | string | 否 | — | CPU 型号 |
| 4 | `cpu_cores` | uint32 | 否 | 个 | CPU 逻辑核数 |
| 5 | `mem_total` | uint64 | 否 | 字节 | 内存总量 |
| 6 | `swap_total` | uint64 | 否 | 字节 | 交换总量 |
| 7 | `disk_total` | uint64 | 否 | 字节 | 磁盘总量，为计入分区的总量之和（[dev-agent.md](dev-agent.md) §4.1） |
| 8 | `virtualization` | string | 是 | — | 存在条件：取到虚拟化信息。运行在虚拟机内时为虚拟化系统名称，物理机为空字符串；取不到时省略 |
| 9 | `boot_time` | uint64 | 否 | UTC 毫秒 | 系统启动时间 |
| 10 | `supports_terminal` | bool | 否 | — | 远程终端是否可用；Windows 没有伪终端接口（ConPTY）时为假 |
| 11 | `supports_large_packet` | bool | 否 | — | 是否支持大包探测；Linux 节点为真（缺少 `CAP_NET_RAW` 时仍为真，探测失败由 `ProbeResult.error` 报告），Windows 节点为假（[dev-agent.md](dev-agent.md) §5） |

#### Metrics（编号 21，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `cpu` | double | 否 | % | 整机 CPU 占用，0–100，不分核 |
| 2 | `mem_used` | uint64 | 否 | 字节 | 已用内存 |
| 3 | `swap_used` | uint64 | 否 | 字节 | 已用交换 |
| 4 | `disk_used` | uint64 | 否 | 字节 | 已用磁盘，为计入分区的已用量之和 |
| 5 | `net_up_speed` | double | 否 | 字节/秒 | 上行速率，两次采样的字节差除以间隔秒数 |
| 6 | `net_down_speed` | double | 否 | 字节/秒 | 下行速率 |
| 7 | `net_up_total` | uint64 | 否 | 字节 | 累计上行，所选网卡系统计数器之和 |
| 8 | `net_down_total` | uint64 | 否 | 字节 | 累计下行 |
| 9 | `uptime` | uint64 | 否 | 秒 | 运行时间，当前时间减启动时间，向下取整到秒 |
| 10 | `boot_time` | uint64 | 否 | UTC 毫秒 | 启动时间，同一次开机内保持同一个值 |
| 11 | `load1` | double | 是 | — | 1 分钟平均负载；存在条件：非 Windows 节点，取不到时省略 |
| 12 | `load5` | double | 是 | — | 5 分钟平均负载；存在条件：非 Windows 节点，取不到时省略 |
| 13 | `load15` | double | 是 | — | 15 分钟平均负载；存在条件：非 Windows 节点，取不到时省略 |
| 14 | `tcp_count` | uint64 | 是 | 个 | TCP 套接字数，IPv4 与 IPv6 之和；存在条件：`NodeConfig.skip_connection_count` 为假 |
| 15 | `udp_count` | uint64 | 是 | 个 | UDP 套接字数，IPv4 与 IPv6 之和；存在条件：`NodeConfig.skip_connection_count` 为假 |
| 16 | `process_count` | uint64 | 是 | 个 | 系统进程总数；存在条件：`NodeConfig.skip_process_count` 为假 |
| 17 | `temperature` | double | 是 | ℃ | 温度，大于 0 的传感器读数中的最大值；存在条件：`NodeConfig.temperature` 为真 |

取不到的值一律省略，不以 0 代替（[dev-agent.md](dev-agent.md) §4.1）。第 11–17 项的存在条件中，节点本机配置（`NodeConfig`，可经 `config agent` 修改）与取值结果由节点端决定，主控无法据此判定，缺失一律合法，见 §10.5。

#### PublicIp（编号 22，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `ipv4` | string | 是 | — | 公网 IPv4 地址文本；存在条件：取到 IPv4 地址，否则省略（取不到时缺失合法，§10.5） |
| 2 | `ipv6` | string | 是 | — | 公网 IPv6 地址文本；存在条件：取到 IPv6 地址，否则省略（取不到时缺失合法，§10.5） |
| 3 | `use_ipv6_for_region` | bool | 否 | — | “IPv6 地区码”配置项的值；为真时主控以公网 IPv6 查询地区（[architecture.md](architecture.md) §4.5） |

#### ProbeResult（编号 23，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `task_id` | uint64 | 否 | — | 原样回带 `ProbeTask.task_id` |
| 2 | `service_id` | uint64 | 否 | — | 原样回带 `ProbeTask.service_id` |
| 3 | `success` | bool | 否 | — | 是否成功 |
| 4 | `latency_ms` | double | 是 | 毫秒 | 延迟；存在条件：`success` 为真，失败时省略（主控不计入延迟平均，单独记录失败，[dev-master.md](dev-master.md) §6） |
| 5 | `error` | string | 否 | — | 失败原因原文；成功时为空 |
| 6 | `large_packet_used` | bool | 否 | — | 实际是否以大包执行；Windows 节点收到大包任务时为假 |
| 7 | `certificate` | `Certificate` | 是 | — | HTTPS 目标取得服务器证书时存在，证书校验失败时同样存在（证书变化通知只在校验通过的探测间比较，见 [dev-agent.md](dev-agent.md) §8）；取不到时缺失合法（§10.5） |

`ProbeResult.Certificate`：

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `not_after` | uint64 | 否 | UTC 毫秒 | 证书到期时间 |
| 2 | `issuer` | string | 否 | — | 颁发者名称 |
| 3 | `sha256` | string | 否 | — | 证书 DER 的 SHA-256，64 位小写十六进制 |
| 4 | `verified` | bool | 是 | — | 系统校验器是否验证通过；缺省为未校验，与HTTP状态码是否成功无关；追加字段不改变VERSION |

#### TaskResult（编号 24，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `run_id` | uint64 | 否 | — | 原样回带 `RunTask.run_id` |
| 2 | `success` | bool | 否 | — | 进程正常结束且退出码为 0 时为真 |
| 3 | `exit_code` | int32 | 是 | — | 进程退出码；存在条件：命令正常结束（即 `error_code` 不存在）（Windows 的 32 位无符号退出码按补码保存） |
| 4 | `output` | bytes | 否 | — | 原始字节；标准输出，失败时其后追加标准错误；合计不超过 1 MiB |
| 5 | `truncated` | bool | 否 | — | 输出超过 1 MiB 而丢弃部分时为真 |
| 6 | `duration_ms` | uint64 | 否 | 毫秒 | 执行耗时 |
| 7 | `error_code` | `TaskErrorCode` | 是 | — | 存在条件：节点端错误（`disabled`、`timeout`、`failed`）时存在；命令正常结束（退出码非 0 也算正常结束）时省略 |
| 8 | `error` | string | 是 | — | 节点端错误原文；存在条件：`error_code` 存在，与之同时出现，命令正常结束时省略。主控按 API45 只进入通知，不入库 |

`TaskErrorCode`（编号 0 为 `TASK_ERROR_UNSPECIFIED`，未设置时省略）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `TASK_ERROR_DISABLED` | `disabled` | 节点开启“禁用命令执行”，命令未执行 |
| 2 | `TASK_ERROR_TIMEOUT` | `timeout` | 命令超过 2 小时，进程组已结束 |
| 3 | `TASK_ERROR_FAILED` | `failed` | 命令未能完成且不属于前两类的错误，如无法启动 |

#### EndpointResult（编号 25，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `seq` | uint64 | 否 | — | 原样回带 `SwitchEndpoint.seq` |
| 2 | `success` | bool | 否 | — | 新设置检测是否通过 |
| 3 | `error` | string | 否 | — | 失败时为节点回报的错误原文；成功时为空 |

#### ConfigData（编号 26，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 原样回带 `ConfigGet.request_id` |
| 2 | `config` | `NodeConfig` | 是 | — | 当前配置；存在条件：读取成功（即 `error_code` 不存在），读取失败时省略 |
| 3 | `error_code` | `ConfigErrorCode` | 是 | — | 读取失败时存在；成功时省略 |
| 4 | `error` | string | 是 | — | 读取失败时的节点端错误原文；成功时省略。主控经 API27 的 `detail` 返回 |

`ConfigErrorCode`（编号 0 为 `CONFIG_ERROR_UNSPECIFIED`，未设置时省略）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `CONFIG_ERROR_FAILED` | `failed` | 读取节点配置失败 |

`NodeConfig`（`ConfigData.config` 与 `ConfigSet.config` 共用，字段为 API27 的节点本机配置，不含主控持久化的更新通道字段）：

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `report_interval_secs` | uint32 | 否 | 秒 | 上报间隔，整数，1–4 |
| 2 | `ip_report_period_secs` | uint32 | 否 | 秒 | IP 上报周期，整数，不小于 30 |
| 3 | `disk_allowlist` | `repeated string` | 否 | — | 磁盘分区挂载点白名单；空表示不设白名单 |
| 4 | `nic_allowlist` | `map<string, bool>` | 否 | — | 网卡白名单，网卡名到是否选中；空表示不设白名单 |
| 5 | `disable_auto_update` | bool | 否 | — | 禁用自动更新 |
| 6 | `disable_command_execute` | bool | 否 | — | 禁用命令执行（计划任务命令、终端、文件管理） |
| 7 | `disable_force_update` | bool | 否 | — | 禁用强制更新 |
| 8 | `disable_nat` | bool | 否 | — | 禁用内网穿透 |
| 9 | `disable_probe` | bool | 否 | — | 禁用主动监测请求 |
| 10 | `disable_remote_uninstall` | bool | 否 | — | 禁用远程卸载 |
| 11 | `temperature` | bool | 否 | — | 采集温度 |
| 12 | `skip_connection_count` | bool | 否 | — | 跳过连接数统计 |
| 13 | `skip_process_count` | bool | 否 | — | 跳过进程数统计 |
| 14 | `debug` | bool | 否 | — | 调试 |

#### ConfigSetResult（编号 27，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 原样回带 `ConfigSet.request_id` |
| 2 | `success` | bool | 否 | — | 校验通过、写入并应用为真 |
| 3 | `error` | string | 否 | — | 失败原因原文；成功时为空 |

#### StreamError（编号 28，节点 → 主控）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `token` | string | 否 | — | 原样回带 `OpenStream.token` |
| 2 | `code` | `StreamErrorCode` | 否 | — | 错误类别，取值见下 |
| 3 | `detail` | string | 否 | — | 错误原文，可为空 |

`StreamErrorCode`（编号 0 为 `STREAM_ERROR_UNSPECIFIED`）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `STREAM_ERROR_DISABLED` | `disabled` | 节点开启“禁用命令执行”（终端、文件）或“禁用内网穿透”（内网穿透） |
| 2 | `STREAM_ERROR_UNSUPPORTED` | `unsupported` | 节点不具备该能力（终端时 `supports_terminal` 为假） |
| 3 | `STREAM_ERROR_FAILED` | `failed` | 其他错误，包括 `OpenStream` 参数非法（§10.5） |

#### ProbeTask（编号 29，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `task_id` | uint64 | 否 | — | 主控为本次下发生成的标识，节点原样回带到 `ProbeResult` |
| 2 | `service_id` | uint64 | 否 | — | 监测服务 ID |
| 3 | `type` | `ProbeType` | 否 | — | 监测类型，取值见下 |
| 4 | `target` | string | 否 | — | HTTP 为网址；ICMP 为主机名；TCP 为 `主机:端口`；非空 |
| 5 | `large_packet` | bool | 否 | — | TCPing 的生效探测方式为大包时为真；其他类型为假 |
| 6 | `packet_size` | uint32 | 是 | 字节 | 生效尺寸，IP 包总长，取值 40–1400；`large_packet` 为真时存在，由主控解析系统默认值后下发 |

`ProbeType`（编号 0 为 `PROBE_TYPE_UNSPECIFIED`）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `PROBE_TYPE_HTTP` | `http` | HTTP 监测 |
| 2 | `PROBE_TYPE_ICMP` | `icmp` | ICMP 监测 |
| 3 | `PROBE_TYPE_TCP` | `tcp` | TCPing |

#### SwitchEndpoint（编号 30，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `seq` | uint64 | 否 | — | 迁移序号；小于节点已处理序号的指令忽略（[dev-agent.md](dev-agent.md) §7） |
| 2 | `address` | string | 否 | — | 新的对接地址，`主机:端口`，非空，格式见 §10.5 |
| 3 | `tls` | bool | 否 | — | 新的 TLS 设置，真为 WSS，假为 WS |

#### RunTask（编号 31，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `run_id` | uint64 | 否 | — | 主控生成的运行标识，节点原样回带到 `TaskResult` |
| 2 | `command` | string | 否 | — | 命令文本，非空；Linux 经 `sh -c` 执行，Windows 经 `cmd /c` 执行 |

#### ConfigGet（编号 32，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 节点原样回带到 `ConfigData` |

#### ConfigSet（编号 33，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `request_id` | uint64 | 否 | — | 节点原样回带到 `ConfigSetResult` |
| 2 | `config` | `NodeConfig` | 否 | — | 完整配置，主控合并后的全部字段都发送（[api.md](api.md) API29） |

#### OpenStream（编号 34，主控 → 节点）

| 字段编号 | 字段 | 类型 | 可选 | 单位 | 含义 |
| --- | --- | --- | --- | --- | --- |
| 1 | `token` | string | 否 | — | 数据连接令牌，非空，见 §10.4 |
| 2 | `kind` | `StreamKind` | 否 | — | 数据连接类型，取值见下 |
| 3 | `cols` | uint32 | 是 | 字符 | 终端列数，正整数；`kind` 为终端时存在 |
| 4 | `rows` | uint32 | 是 | 字符 | 终端行数，正整数；`kind` 为终端时存在 |
| 5 | `local_address` | string | 是 | — | 内网穿透的本地服务地址，`地址:端口`；`kind` 为内网穿透时存在 |

`StreamKind`（编号 0 为 `STREAM_KIND_UNSPECIFIED`）：

| 编号 | 标识符 | 文档取值 | 含义 |
| --- | --- | --- | --- |
| 1 | `STREAM_KIND_TERMINAL` | `terminal` | 终端 |
| 2 | `STREAM_KIND_FILE` | `file` | 文件管理 |
| 3 | `STREAM_KIND_NAT` | `nat` | 内网穿透 |

### 10.4 数据连接

节点收到 `OpenStream` 后，向同一对接地址发起 `GET /agent/v1/stream/<token>`（WebSocket）。`token` 一次有效，30 秒过期。终端与文件连接的帧格式同 API37、API39；内网穿透为原始字节二进制帧。无法建立时节点经控制连接回 `StreamError`。节点先完成本机检查（禁用项、能力、参数；终端同时启动伪终端）再建立数据连接，任一步失败即回 `StreamError`。

- 数据连接与控制连接使用相同的 TLS 设置（WSS 或 WS）；“跳过证书校验”同样作用于数据连接（[dev-agent.md](dev-agent.md) §7）。
- `token` 为主控生成的不可预测字符串，非空，只含 URL 路径安全字符（`A`–`Z`、`a`–`z`、`0`–`9`、`-`、`_`）。
- 每个数据连接是一条独立的 WebSocket，不复用控制连接，数据连接上不传输 `Envelope`。
- §10.1 的 2 MiB 单帧上限只针对控制连接。数据连接的帧为 API37、API39 的终端与文件帧（文件分块不超过 1 MiB），或内网穿透的原始字节。主控对节点数据连接限制单条消息大小：终端连接 1 MiB；文件连接二进制消息 1 MiB、文本消息 64 MiB（`list` 响应），超出即结束会话。
- 内网穿透：节点连接 `local_address` 的 TCP 服务，超时 10 秒，在数据连接与本地连接之间双向转发原始字节，任一端关闭即关闭另一端（[dev-agent.md](dev-agent.md) §10.4）。

### 10.5 字段约定与校验

NAT 数据连接按原始字节双向转发，WebSocket 单帧及单消息不超过 1 MiB，TCP 读取块不超过 64 KiB；先建立本地 TCP（10 秒期限）再建立数据连接，失败回 `StreamError`。两个方向独立处理，任一方向关闭时结束整条通道；本限制不改变终端与文件数据连接的既定规则。

- 协议为 proto3。字段编号在各消息内从 1 起，编号与含义一经发布不改、不复用。新增字段只能追加，且须为接收方可忽略的字段（[architecture.md](architecture.md) §4.6）。
- “可选”为“是”的字段使用 proto3 `optional`，未设置即省略，接收方不以默认值代替。字段含义中写明存在条件的，条件成立时必须存在，缺失即非法；条件不成立时省略。下列字段的存在条件依赖节点本机配置或节点端取值结果，主控无法据此判定，缺失一律合法，视为未采集，不以默认值补齐：`HostInfo.virtualization`、`PublicIp.ipv4`、`PublicIp.ipv6`、`ProbeResult.certificate`、`Metrics.load1`、`Metrics.load5`、`Metrics.load15`、`Metrics.tcp_count`、`Metrics.udp_count`、`Metrics.process_count`、`Metrics.temperature`。其余条件字段的条件由同一消息内的字段或 `Hello.os` 决定，主控据此判定。“可选”为“否”的字段总有值：布尔 `false`、数值 `0`、空字符串是有效值，除非字段说明另有约束。
- 枚举的 0 值为 `*_UNSPECIFIED`，表示未设置，发送方不发送。接收方在业务消息的枚举字段上收到 0 或未知编号，按非法值处理；基础通道枚举按 §10.2 处理。
- 时间为 UTC 毫秒，ID 为正整数（§1.6）。单位见各字段。
- 节点 UUID 为标准 UUID 字符串（8-4-4-4-12 位十六进制），主控存储与比较时统一为小写。对接地址（`主机:端口`，用于 `Hello.server_address`、`SwitchEndpoint.address` 与 §12.3 的节点对接地址）：主机为域名、IPv4 地址或带方括号的 IPv6 字面量，端口为 1–65535 的十进制整数；端口取最后一个冒号之后的部分，方括号内的冒号不参与解析；未加方括号的 IPv6 字面量非法。主控不解析域名。
- `request_id`、`run_id`、`task_id` 由主控生成，节点只原样回带、不解释。取值为非零整数，不超过 2^63−1（以便存入 SQLite `INTEGER` 列），同一节点内每次下发互不相同，主控重启后仍不重复（可用 UTC 毫秒时间戳，同一毫秒内递增）。
- 接收方忽略未知字段编号。Envelope 的 `payload` 为未知编号或未设置时，忽略该帧。
- 无法解码的帧：接收方断开控制连接，按 §10.1 的重连规则重连。
- 节点收到无法解码或非法的 `Welcome`、`Reject` 时断开连接，按 §10.1 的重连规则继续尝试；`Reject` 的未知原因不属非法（§10.2）。
- 主控下发的指令含非法值时（枚举非法、超出范围、应存在的条件字段缺失，如 `large_packet` 为真时缺少 `packet_size` 或其不在 40–1400、`kind` 为终端时缺少 `cols` 或 `rows`、`ConfigSet` 中的数值超范围）：节点不执行，回报下表中的结果并标记失败，原因写入结果的错误字段。

| 指令 | 失败回报 |
| --- | --- |
| `ProbeTask` | `ProbeResult`：`success` 为假，`error` 附原因 |
| `SwitchEndpoint` | `EndpointResult`：`success` 为假，`error` 附原因 |
| `RunTask` | `TaskResult`：`success` 为假，`error_code` 为 `failed`，`error` 附原因 |
| `ConfigGet` | `ConfigData`：`error_code` 为 `failed`，`error` 附原因，不含 `config` |
| `ConfigSet` | `ConfigSetResult`：`success` 为假，`error` 附原因，整体不写入 |
| `UpdateAgent` | `UpdateResult`：`status` 为 `download_failed`，`error` 附原因（版本号为空） |
| `Uninstall` | `UninstallResult`：`status` 为 `failed`，`error` 附原因 |
| `OpenStream` | `StreamError`：`code` 为 `failed`，`detail` 附原因 |

- 节点上报的业务消息含非法值时，主控丢弃该消息，不入库，不以默认值补齐，并记录日志，连接保持；基础通道的未知 `status` 按 §10.2 处理，不丢弃。`Hello` 字段非法（认证失败按 §10.1 回复 `Reject`）时，主控断开连接，不回复 `Welcome`。
- 禁用项与能力缺失的回报按 [dev-agent.md](dev-agent.md) §6 与 §1.9 执行。

## 11. 版本与发版

### 11.1 版本

| 组件 | 版本来源 | 标签 | 发布资产 |
| --- | --- | --- | --- |
| 主控 | `master/Cargo.toml` | `master-v<版本>` | `pikalot-master-linux-amd64.tar.gz`、`pikalot-master-linux-arm64.tar.gz`、`SHA256SUMS` |
| 节点端 | `agent/Cargo.toml` | `agent-v<版本>` | `pikalot-agent-linux-amd64.tar.gz`、`pikalot-agent-linux-arm64.tar.gz`、`pikalot-agent-windows-amd64.zip`、`agent-manifest.json`、`SHA256SUMS` |
| 网页 | `web/package.json` | 无 | 无独立资产，构建后嵌入主控 |

- 三个版本号各自递增，格式 `X.Y.Z`。
- 协议版本的唯一来源为 `agent/protocol/VERSION`：只含一个正整数的单行文件。主控与节点端构建共用，流水线从它读取。
- 组件文件齐备：主控的专属文件为 `master/Cargo.toml`、`web/package.json`，节点端的专属文件为 `agent/Cargo.toml`。每个组件的所需文件为其专属文件加 `agent/protocol/VERSION`。组件有任一专属文件但所需文件不全时流水线失败并列出缺失项；专属文件一个都没有时只提示并跳过。正式版选中的组件不齐备时在创建草稿前失败。管理脚本独立保存在 `script/`，不属于二进制发布资产。
- `agent-manifest.json` 内容为 `{"version": "<节点端版本>", "protocol_version": <整数>}`；开发版的 `version` 与标签去掉 `agent-v` 前缀后一致。
- 网页发版即发一版主控：正式版中 `web/package.json` 版本变化时，`master/Cargo.toml` 版本必须同时变化。
- 主控与节点端构建时，流水线经环境变量 `RELEASE_VERSION` 传入该组件的发布版本号（标签去掉前缀后的值）；未传入时程序版本取对应 `Cargo.toml` 的版本。主控的 `--version` 与 API20 的 `panel_version`、节点端 `Hello.agent_version` 都用这个值。
- `pikalot-master --version` 输出主控版本、内嵌网页版本与协议版本；`pikalot.sh status master` 显示这些值。
- 主控与节点端独立发布，不在主控内置节点端版本号；安装、更新时按节点端发布渠道查询版本。
- 协议版本用于标识协议演进，不作为更新或业务通信的前置条件。

### 11.2 渠道与触发

| 渠道 | 标签 | 属性 |
| --- | --- | --- |
| 开发版 `dev` | `<组件>-v<基准号>+<提交前 8 位>` | 预发布 |
| 正式版 `stable` | `<组件>-v<版本>` | 正式发布；仓库级“最新发布”只标给主控正式版 |

- 开发版基准号是下一个未发布的正式版本号：该组件尚无正式版时取 `Cargo.toml` 版本补丁号加一；已有正式版时取 `Cargo.toml` 版本与“最高正式版补丁号加一”中较大者。
- 版本顺序：先比基准号（版本号去掉 `+` 及之后部分）；基准号相同时正式版新于开发版。
- 按渠道取更新目标（未指定版本号的脚本升级与节点端自动更新，只在目标新于当前版本时更新）：
  - `stable`：取版本最高的正式版。当前为开发版时，正式版基准号不低于当前基准号即可更新；当前为正式版时须高于当前版本。
  - `dev`：取基准号最高的预发布，同一基准号取最近发布的一个。当前为正式版时基准号须高于当前版本；当前为开发版时基准号须不低于当前基准号且版本号不同。
  - 没有满足条件的版本时不更新；脚本切换渠道时仍记录所选渠道。
- 指定版本号（脚本 `--version`）与主控下发的 `UpdateAgent` 按给定版本执行，不受版本顺序限制。
- 解析既有标签与版本号时不限定提交号位数。

- Pull Request：按改动范围选择组件，仅检查与构建受影响的组件，不创建发布。CI 工作流及其辅助脚本发生改动时验证两端，不因 CI 改动本身发布二进制。
- 推送 `main`：为有改动的组件发开发版。`agent/` 改动发节点端；`master/` 或 `web/` 改动发主控；`agent/protocol/`、`script/manager.rs`、`script/online.sh` 改动两者都发；`script/online.ps1` 改动只发节点端。其余仅 `script/` 的改动不触发二进制发版，管理操作现场从 Raw 获取脚本。
- 改动基线：各组件取该组件最近一次发布（开发版或正式版，不含草稿）的标签所指提交，与当前提交比较；从未发布过的组件视为有改动。当前提交是基线的祖先时（较旧的运行晚执行）跳过该组件；两者互不为祖先时按历史被改写失败。改动判定忽略 `docs/` 与 `*.md`；重命名按删除加新增计算。
- 并发：同一 PR 的新运行取消旧运行。推送与正式版使用不同的并发组，二者都不取消进行中的运行；排队中被替换的推送由下一次运行按基线补发。同一组件的公开发布与清理共享独立并发组且不取消进行中的运行；主控与节点端互不阻塞。
- 正式版：从 `main` 手动触发并选择组件。只在用户要求时发版。
- 目标标签已存在时失败，不向已有发布追加文件。

### 11.3 流水线

1. 检查：共享改动检测后，主控、节点端分别校验自身版本并独立进入检查分支。主控分支包含网页类型检查、lint、测试及主控 Rust 格式、clippy、测试和 crate 依赖方向检查；主控检查任务独立构建网页（包括默认主题），不通过 Actions 构建产物传输网页。节点端分支包含 Linux 和 Windows Rust 检查。两端的版本与检查结果不互相阻塞。Shell、PowerShell 管理脚本检查独立执行，不要求另一端检查或构建。
2. 每个组件只在自身所需检查通过后创建草稿，另一组件的检查结果不影响其发布。仅验证的运行不创建草稿。
3. 各平台分别使用独立 Job 和 Runner 并行构建，不使用 matrix：主控 Linux amd64、Linux arm64；节点端 Linux amd64、Linux arm64、Windows amd64。发布时直接上传到该组件的草稿，不使用 Actions 构建产物。各主控任务先构建网页再交叉编译并嵌入。Linux 使用 cargo-zigbuild 生成 musl 静态链接产物，缓存 Zig 与 cargo-zigbuild 工具；Windows 节点端用 MSVC，静态链接 C 运行时，`AWS_LC_SYS_PREBUILT_NASM=1`。节点端 Linux amd64 任务另上传节点端清单，各架构只上传自己的二进制包。
4. 校验草稿资产的名称集合、上传状态、大小与 SHA-256，生成并上传 `SHA256SUMS` 后复核。
5. 公开发布。主控与节点端各自校验、独立公开，不互相等待。说明包含组件、渠道与流水线运行链接。
6. 清理：各组件发布成功后独立执行；失败或仅验证的运行不清理。每个组件最多保留 5 个预发布。尚无正式版时保留最近发布的 5 个；存在正式版时，以最新正式版标签所指提交为边界，从严格祖先中选择距离正式版最近且组件构建输入有改动的预发布作为回退版本，同一提交或组件构建输入相同的预发布不作为回退版本。回退标签（没有合适版本时记为 `none`）记录在正式版说明的 `pikalot-rollback` 隐藏标记中，直到下一正式版成功发布才重新选择。其余已被正式版取代的预发布连同标签删除；较正式版更新且组件构建输入有改动的预发布保留最近发布的版本，包含回退版本在内总数不超过 5 个。重跑清理不更换已记录的回退版本；正式版、草稿及其他组件的发布不删除。
7. 某组件发布失败时，仅删除该组件本次草稿，不影响另一组件。

### 11.4 流水线任务

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| C05 | 检查流水线 | §11.3 第 1 步与 PR 构建验证；§11.1 组件齐备与 `agent/protocol/VERSION`，§11.2 改动基线。验收：`agent/protocol/VERSION` 不是单行正整数时失败；组件部分齐备时失败并列出缺失项，全部缺失时只提示跳过；正式版选中的组件不齐备时在创建草稿前失败；从未发布的组件视为有改动；当前提交是基线祖先时跳过该组件，两者互不为祖先时失败；只改动 `docs/` 或 `*.md` 时不发版；移出组件目录的重命名按删除加新增计入 | P1 | 进行中 |
| C06 | 分组件发版 | §11.1–§11.3；两个组件独立发布；网页版本变化而主控版本未变时正式版失败；同一 PR 的新运行取消旧运行，推送与正式版并发组互不取消，排队中被替换的推送由下一次运行按基线补发 | P1 | 进行中 |
| C07 | 发布校验与清理 | §11.3 第 4–7 步；模拟构建失败后无残留草稿；主控与节点端预发布各最多 5 个；正式版发布后保留实际提交之前的最近一个有差异的回退版本，之后至多保留 4 个新开发版（无回退版本时至多 5 个）；清理可重跑且不影响另一端、正式版和草稿；同一组件公开发布与清理共享并发组且不取消进行中的运行 | P1 | 进行中 |
| C08 | 正式版检查 | 草稿创建前检查版本格式、组件文件及重复发布；不要求另一个组件的发布版本 | P3 | 进行中 |

## 12. 部署与上线

本节不绑定具体主机，示例域名与路径均为占位。对任何服务器的变更按仓库规则先给方案、经用户确认后执行。

### 12.1 部署形态

| 部署单元 | 内容 | 安装与卸载 |
| --- | --- | --- |
| 主控（含网页） | 一个程序加 nexttrace，数据存 SQLite，无外部服务 | `pikalot.sh <命令> master`，网页随主控 |
| 节点端 | 单个程序 | `pikalot.sh <命令> agent` 或 `pikalot.ps1 <命令> agent` |

两个部署单元相互独立，可在不同主机，也可装在同一台。安装路径、服务名与运行用户见 [scripts.md](scripts.md) §4.2。

### 12.2 服务器要求

| 项目 | 主控 | 节点端 |
| --- | --- | --- |
| 系统与架构 | Linux（systemd），`x86_64`、`aarch64` | Linux 同左；Windows 10、Windows Server 2016 起，`x86_64` |
| 依赖 | Bash 4 及以上、`curl`、`tar`、`sha256sum` | Linux 同左，启用 TLS 时需系统证书库；Windows PowerShell 5.1 |
| 权限 | root 安装；`init`、`migrate`、`serve` 均以 `pikalot` 用户执行（[scripts.md](scripts.md) §4.2） | 管理员或 root |
| 磁盘 | 数据库大小随节点与监测目标数量增长；带迁移的升级另需不小于数据库文件总大小的空闲空间 | — |
| 网络 | 节点能连到节点对接地址；主控能访问 NextTrace 与 GitHub Release | 能访问主控与 GitHub Release |

### 12.3 主控配置文件

`/etc/pikalot/master.toml`，权限 `0600`，属主 `pikalot`。修改后重启生效。数据目录中的 `pikalot.db` 及其 `-wal`、`-shm` 文件同为 `0600`、属主 `pikalot`；升级备份中的副本同样（[scripts.md](scripts.md) §4.1）。数据目录与备份目录属主 `pikalot`、权限 `0700`（[scripts.md](scripts.md) §3）。数据库中的节点连接密钥（`agent_secret`）与 DDNS 访问密钥（`access_secret`）明文存储，由上述权限保护（[dev-master.md](dev-master.md) §8.2）。

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `data_dir` | `/var/lib/pikalot/master` | 数据目录，主库为 `pikalot.db` |
| `channel` | `stable` | 安装渠道 |
| `live_interval_secs` | `3` | 快照生成与轮询周期 |
| `avg_ping_count` | `2` | 监测结果平均条数 |
| `trusted_proxies` | `["127.0.0.0/8", "::1/128"]` | 可信代理网段（§1.8） |
| `history_db_path` | 空 | 资源历史库路径，空时使用数据目录中的 `history.db` |
| `log_level` | `info` | 日志级别 |
| `[oauth2.<名称>]` | 无 | 第三方登录提供方（API15） |

`[oauth2.<名称>]` 的键为 client_id、client_secret、auth_url、token_url、scopes（字符串数组）、user_info_url、user_id_path（点号路径）。提供方名称不允许为空白、`callback`、精确的 `.` 或 `..`，也不能包含 `/` 或 `\`；普通含点名称有效。不使用 PKCE；提供方密钥只在配置中读取，不通过API回传、不写日志。

面板端口、节点对接地址与 TLS 不在配置文件中：安装时写入数据库设置，之后在后台修改（§4.1 连接设置迁移）。`pikalot.sh config master` 在主控本机修改它们时直接写入设置并重启服务，用于新端口无法访问时恢复。

### 12.4 安装

```bash
./pikalot.sh install master --port 8008 --agent-address monitor.example.com:8008 \
  --no-agent-tls --site-name "My Monitor" --non-interactive
```

安装顺序、目录与文件的属主和权限见 [scripts.md](scripts.md) §3。未提供管理员密码时，安装结束打印一次随机密码。节点端在后台“服务器”页复制安装命令后在节点上执行。参数见 [scripts.md](scripts.md) §3。

### 12.5 反向代理与 CDN

反向代理与 CDN 可选。脚本不修改它们。主控提供全部路径，代理把整个站点转发给主控即可。nginx 示例：

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }

server {
    listen 443 ssl;
    server_name monitor.example.com;
    ssl_certificate     /etc/nginx/ssl/fullchain.pem;
    ssl_certificate_key /etc/nginx/ssl/privkey.pem;
    client_max_body_size 25m;

    location / {
        proxy_pass http://127.0.0.1:8008;
        proxy_http_version 1.1;
        proxy_set_header Host              $host;
        proxy_set_header Upgrade           $http_upgrade;
        proxy_set_header Connection        $connection_upgrade;
        proxy_set_header X-Real-IP         $remote_addr;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 3600s;
    }
}
```

| 场景 | 后台设置 |
| --- | --- |
| 浏览器直连主控 | 勾选“使用直连 IP” |
| 经本机反向代理 | 取消勾选，前端真实 IP 请求头填 `X-Real-IP` |
| 经 CDN（EdgeOne） | 取消勾选，请求头填 `EO-Connecting-IP`；中间有反向代理时，代理必须只接受来自 CDN 回源地址的该请求头（否则删除访客自带的同名头）；CDN 直接回源时把回源网段加入 `trusted_proxies` |

节点经代理接入时按同样方式设置节点真实 IP 请求头。内网穿透的绑定域名也要转发到主控并保留原 `Host`；该域名的所有路径均进入穿透（包括 /api/* 与 /agent/*），但当前保留 Host、节点对接地址与回调主机始终进入面板。转发行为见 §6.6。

CDN 规则按 [data-delivery.md](data-delivery.md) §3：`/data/` 遵循源站缓存头、缓存键忽略查询串；`/api/`、`/agent/`、`/mcp` 不缓存并支持 WebSocket；`/data/` 与 `/api/` 关闭离线缓存。修改面板端口后同步修改代理或 CDN 的回源端口。

### 12.6 服务管理

| 操作 | 命令 |
| --- | --- |
| 状态 | `./pikalot.sh status master` |
| 启停 | `./pikalot.sh start\|stop\|restart master` |
| 日志 | `./pikalot.sh logs master --lines 100 --follow` |
| 配置 | `./pikalot.sh config master` |

节点端把 `master` 换成 `agent`。

### 12.7 升级与回滚

```bash
./pikalot.sh upgrade master
./pikalot.sh upgrade agent
```

步骤、备份与自动回滚见 [scripts.md](scripts.md) §4.1。要点：

- 主控升级带数据库迁移时先备份，启动失败时程序与数据库一起恢复。
- 升级成功后需要回到旧版本时按 [scripts.md](scripts.md) §4.1“升级成功后回退”手动处理；执行前按服务器变更规则给出方案并确认。
- 网页随主控升级与回滚。
- 含协议版本变化的主控升级后，主控启动满 60 秒开始通知节点升级。升级后检查服务器列表中的“待升级”“需手动升级”与失败原因。

### 12.8 卸载

`./pikalot.sh uninstall master --yes` 默认保留配置与数据；加 `--purge` 删除。网页随主控卸载。卸载一个组件不影响同机的另一个。后台删除节点时可远程卸载节点端（API25），范围同 `uninstall agent --purge`，见 [scripts.md](scripts.md) §4.2。

### 12.9 首次上线检查清单

按顺序执行，`<端口>` 为面板端口。

| 检查项 | 命令或操作 | 期望 |
| --- | --- | --- |
| 主控服务 | `./pikalot.sh status master` | 运行中，版本与目标一致 |
| 健康检查 | `curl -fsS http://127.0.0.1:<端口>/api/v1/health` | `{"data":{"status":"ok"}}` |
| 公开快照 | `curl -sI http://127.0.0.1:<端口>/data/v1/live.json` | 200；`Cache-Control: public, max-age=0, s-maxage=3`；无 `Set-Cookie` |
| 认证边界 | `curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:<端口>/api/v1/profile` | `401` |
| 地区查询程序 | `sudo -u pikalot /opt/pikalot/master/nexttrace -C --nali -g cn <一个公网 IP>` | 输出带方括号地理标注 |
| 管理员登录 | 浏览器登录后台，修改安装时的密码 | 成功，旧会话失效 |
| 节点接入 | 用后台安装命令装一个节点 | 30 秒内前台显示在线，版本为所选节点端渠道的最新版本 |
| 页面与静态资源 | 浏览器打开首页与节点详情，刷新详情页 | 正常显示，刷新不报 404 |
| 反向代理 | 经公网域名访问并打开浏览器开发者工具 | `/api/` 响应为 `private, no-store`；会话 Cookie 带 `Secure` |
| 真实来源 IP | 打开“在线用户”页 | 显示访客公网 IP，不是代理或 CDN 节点地址 |
| 伪造请求头 | 请求时自带真实 IP 请求头 | 记录的地址不变 |
| 缓存与离线缓存 | 按 [data-delivery.md](data-delivery.md) D07 | 全部通过 |
| WebSocket | 经公网链路连接节点、打开终端与文件管理 | 能建立；记录空闲断开时间 |
| 防火墙 | 从节点主机连接节点对接地址 | 可连接；不需要开放的端口保持关闭 |

### 12.10 从现网切换

1. 在新主机或同机的其他端口安装主控，不修改现网面板。
2. 节点用安装脚本接入新主控；新节点端与现网节点端并行运行以便对照。节点本机禁用项按现网节点的配置设置。
3. 在后台重建监测目标与节点的“对游客隐藏”。现网 IPv4 TCPing 大包尺寸为 1200 字节，与出厂默认一致；大包或小包按新增监测点的默认选项选择。
4. 在卡片网络信息中选择运营商分组与对照目标。
5. 在流量与到期中录入配额、计费方向、重置日、到期日期与统计起始时间，用校准对齐当期已用量。
6. 不导入历史监测数据。P3 验收通过后由用户决定是否把访问域名切到新主控。
7. 回退：把访问域名切回现网面板。现网面板与现网节点端在切换确认前保持运行。

## 13. 功能状态

开发状态取值：未开发 / 开发中 / 已开发。上线状态取值：未上线 / 已上线。“—”表示该部分不参与。网页随主控上线，不单列上线状态。

| 功能 | 任务编号 | 接口编号 | 网页开发 | 主控开发 | 节点端开发 | 主控上线 | 节点端上线 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 节点接入与登记 | N05、M01 | §10 | — | 未开发 | 未开发 | 未上线 | 未上线 |
| 基础通道与协议升级 | N16、N17、M23、M24、A02 | §10.2 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 主机信息与实时指标 | N01–N03、M02 | §10.3 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 公开数据分发 | D01–D04、F02、F03 | API01–API03、API19、API20 | 未开发 | 未开发 | — | 未上线 | — |
| 前端轮询 | D05 | API01、API19 | 未开发 | — | — | 未上线 | — |
| 分发压测 | D06 | API01、API08 | — | 未开发 | — | 未上线 | — |
| CDN 实测与调整 | D07 | §12.5 | — | 未开发 | — | 未上线 | — |
| 地区识别 | N04、M05 | API26 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 登录与账号 | M04、A01、A06 | API09–API14 | 未开发 | 未开发 | — | 未上线 | — |
| 限速与封禁 | M17、A16 | API53–API55 | 未开发 | 未开发 | — | 未上线 | — |
| 节点管理 | M05、A02 | API23–API25、API31 | 未开发 | 未开发 | — | 未上线 | — |
| 节点删除与远程卸载 | N17、M24、A02 | API25、§10.2 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 端口与连接地址迁移 | M22、N05 | API32–API35 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 系统设置 | A05 | API61、API62 | 未开发 | 未开发 | — | 未上线 | — |
| 前台首页与详情 | F01、F02、F03、F09 | API01、API02、API20 | 未开发 | — | — | 未上线 | — |
| 偏好 | F12 | — | 开发中 | — | — | 未上线 | — |
| HTTP、ICMP、TCPing 监测 | N06–N09、M07、A04 | API40–API43 | 开发中 | 开发中 | 开发中 | 未上线 | 未上线 |
| 网络历史与网络页 | M03、F10 | API03、API21 | 开发中 | 开发中 | — | 未上线 | — |
| 地区标签与节点搜索 | F07、F08 | — | 开发中 | — | — | 未上线 | — |
| 默认主题与基础主题 | H01–H03、U01–U04 | API01–API06、API19–API21 | 未开发 | 未开发 | — | 未上线 | — |
| 主题设置与主题包 | H04、H05、A09 | API63–API70 | 未开发 | 未开发 | — | 未上线 | — |
| 流量与到期 | T01–T07、T09、A07 | API04、API71–API74 | 未开发 | 未开发 | — | 未上线 | — |
| 卡片网络信息 | K01–K06、A08 | API05、API71、API75、API76 | 未开发 | 未开发 | — | 未上线 | — |
| 在线人数与在线用户 | D08、A16 | API08、API52 | 未开发 | 未开发 | — | 未上线 | — |
| 后台外壳与设置页 | U05、U06 | — | 未开发 | — | — | 未上线 | — |
| 终端 | N11、A13 | API36、API37 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 文件管理 | N12、A13 | API38、API39 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 节点配置 | N13 | API27–API29 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 手动与自动更新 | N14 | API30 | 未开发 | 未开发 | 未开发 | 未上线 | 未上线 |
| 通知与通知组 | M09、A10 | API46、API47 | 已开发 | 已开发 | — | 未上线 | — |
| 警报规则 | M10、A11 | API48 | 已开发 | 已开发 | — | 未上线 | — |
| 监测通知与证书通知 | M11 | API41、API42 | 已开发 | 已开发 | 已开发 | 未上线 | 未上线 |
| 计划任务与命令执行 | M12、N10、A12 | API44、API45 | 已开发 | 已开发 | 已开发 | 未上线 | 未上线 |
| IP 变更通知 | M13 | API61、API62 | 已开发 | 已开发 | — | 未上线 | — |
| 动态域名 | M14、A14 | API49 | 已开发 | 已开发 | — | 未上线 | — |
| 内网穿透 | M15、N15、A14 | API50 | 已开发 | 已开发 | 已开发 | 未上线 | 未上线 |
| API 令牌 | M18、A17 | API56–API58 | 已开发 | 已开发 | — | 未上线 | — |
| MCP 接入 | M19 | API59、API60 | 已开发 | 已开发 | 开发中 | 未上线 | 未上线 |
| 第三方登录 | M20、A06 | API15–API18 | 已开发 | 已开发 | — | 未上线 | — |
| 资源历史 | M03、F09 | API22 | 已开发 | 已开发 | — | 未上线 | — |
| 健康检查与升级回滚 | S04 | API07 | — | 开发中 | 开发中 | 未上线 | 未上线 |
| 安装与管理脚本 | S01–S03、S06、S07 | API31 | — | 未开发 | 未开发 | 未上线 | 未上线 |

P5 的开发状态依据本地定向测试、独立审查、构建和联调更新。MCP 主控与设置界面已完成；节点端列保留“开发中”，仅因 T19 的 Windows 文件、目录和悬空符号链接删除用例无法取得创建权限（1314），尚未完成该验证，不能由普通文件或 Junction 结果替代。Linux 与其他平台未验证。

跨批的系统设置、前台详情、监测、后台外壳和文件管理行保留原总体状态；其 P5 增量按各开发文档的验收说明记录。全部上线列及 D07 状态保持原值。
