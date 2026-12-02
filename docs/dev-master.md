# 主控开发文档

本文件是项目总体范围（目标、角色、与现网的差异）以及主控（`master/`）功能范围、实现规则、验收标准与任务状态的依据。接口契约、发版与上线见 [api.md](api.md)；节点端见 [dev-agent.md](dev-agent.md)，网页见 [dev-web.md](dev-web.md)。

任务状态为“未开始”“进行中”“✔ 完成”，完成对应验收后才能标记完成。任务编号唯一且不复用。

## 1. 目标

自托管的服务器监控面板。目标是用独立实现**完整复刻现网面板的前台、后台界面与功能**。现网面板是基于 Nezha 2.2.3 的自定义版本。技术栈重新制定（[architecture.md](architecture.md)），代码原创，不照搬。

复刻口径：数据的获取、统计与展示以原版哪吒与现网魔改为准，具体规则写在各开发文档与设计文档中。唯一的架构改动是主控汇总后到浏览器的分发方式：由 WebSocket 推送改为可缓存的文本内容，由浏览器轮询读取；为保留在线人数，配套在线心跳（[data-delivery.md](data-delivery.md)）。

同时完成：

1. 流量统计与到期时间成为后台中的独立功能块，不再借用告警规则。
2. 卡片网络信息成为独立功能块。
3. 主题模块：可自定义卡片样式与功能；现网样式与功能作为默认主题。
4. 以上功能块与主题模块和面板核心解耦。
5. 重做监控数据分发，解决现网带宽占满问题。
6. 管理脚本可安装主控与节点端，支持无头参数（[scripts.md](scripts.md)）。
7. 去掉原品牌与全部插画，保留在线人数。
8. 修复现网已知缺陷（§18）。
9. 节点地区向 NextTrace 查询，后台可手动指定地区与刷新 IP 数据（M05、N04）。
10. 连接设置修改与节点迁移（M22、§5）。
11. 主题设置可导入导出（zip、tar.gz 导入，zip 导出）；默认主题提供网络数据颜色与阈值设置（themes.md §1–§2）。

界面语言为简体中文与英文。

### 1.1 任务分布

| 内容 | 文档 | 任务前缀 |
| --- | --- | --- |
| 节点端功能 | [dev-agent.md](dev-agent.md) | N |
| 主控功能 | 本文档 | M |
| 前台与后台功能 | [dev-web.md](dev-web.md) | F、A |
| 数据分发 | [data-delivery.md](data-delivery.md) | D |
| 流量与到期、卡片网络信息 | [extensions.md](extensions.md) | T、K |
| 主题模块 | [themes.md](themes.md) | H |
| 界面与交互 | [ui.md](ui.md) | U |
| 管理脚本 | [scripts.md](scripts.md) | S |
| 发版流水线 | [api.md](api.md) §11 | C |

## 2. 角色与权限

| 角色 | 权限 |
| --- | --- |
| 游客 | 公开节点的列表与实时指标、在线人数、1 天网络历史、公开的扩展数据（含流量与到期） |
| 管理员 | 管理全部资源、系统设置、在线会话与安全记录、主题与扩展。可使用远程终端和文件管理，查看 1 天、7 天和 30 天网络历史 |

- `init` 创建唯一管理员。系统没有成员登录、创建其他账号或转移节点归属的功能。
- 对游客隐藏的节点和监测服务由管理员查看。
- 节点端版本、系统版本号、面板版本只在登录后显示，不进入公开数据。
- 已有数据库的账号与 `role` 字段、资源 `owner_id` 关联及迁移记录保留，历史迁移文件不改写。历史成员凭据及会话不授予管理员权限；资源归属关联不限制唯一管理员的管理范围。
- 主控地址、端口及 TLS 的连接设置迁移按 §5 执行。

## 3. 里程碑

开发分 P1–P5 五批。各批内容、完成标志与任务清单见 [milestones.md](milestones.md)；下节为 P1 的开工顺序与依赖。

### 3.1 骨架、第一批与依赖

开工分三步，同一步内互不依赖的任务可并行，每轮不超过 6 个且不改同一文件（[workflow.md](workflow.md) 第 2、3 步）。

1. **骨架**：M25（主控）、F13（网页）、S08（管理脚本），以及 N18 的 `agent/protocol/VERSION` 与协议 crate 骨架；N19（节点端）排在 N18 骨架之后，依赖协议包。五组文件须在同一次提交中加入。`.github/workflows/ci.yml` 的齐备判定如下：
   - 主控齐备：`master/Cargo.toml`、`web/package.json`、`script/pikalot.sh`、`agent/protocol/VERSION` 全部存在；专属文件为前两者。
   - 节点端齐备：`agent/Cargo.toml`、`script/pikalot.ps1`、`script/pikalot.sh`、`agent/protocol/VERSION` 全部存在；专属文件为前两者。
   - `script/pikalot.sh` 与 `agent/protocol/VERSION` 为共享文件，不计入“已开始”。已有专属文件而缺少齐备文件的组件判为“部分齐备”，流水线失败。
   - 网页属于主控组件：`web/package.json` 是主控的专属文件，网页骨架（F13）随主控齐备判定一并生效。
   - 版本固定文件归属：`rust-toolchain.toml`（根目录，`1.100.1`）随 N18 加入；`master/Cargo.lock` 随 M25、`agent/Cargo.lock` 随 N19 加入，检查与构建均使用 `--locked`；`web/pnpm-lock.yaml` 随 F13 加入，Node `24.22.3` 与 pnpm `12.24.0` 写在 `web/package.json` 的 `engines` 与 `packageManager` 中。
2. **共享层**（骨架合入后）：M03 的 P1 部分（依赖 M25）、N20 的协议消息定义（[api.md](api.md) §10 全量，依赖 N18 骨架）、H01 的条目 1–5（依赖 F13）、U01（设计变量与基础组件，依赖 F13）。F11（多语言）无前置，与上述并行；H01 中 `useLocale` 相关条目依赖 F11。
3. **其余 P1**：在第 2 步的 H01 条目 1–5 与 M03 的 P1 部分通过后派发 H02、H03（P1 子集）与依赖 SDK 的任务（[themes.md](themes.md) §5）。F02 与 H03 同在 `web/src/themes/default/`，在 H03 之后派发；F03、F09 依赖 H01 与 H03；F09 的 `DetailExtra` 渲染验收在 H03 之后执行。其余里程碑为 P1 的 M、N、F、A、D 行，以各文档表为准。

## 4. 任务

任务内引用的“§5”“§6”指本文件章节，大包 TCPing 规则指 [dev-agent.md](dev-agent.md) §5。

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| M01 | 节点接入 | 新库只创建唯一管理员及其连接密钥；校验密钥后按节点 UUID 识别节点，未登记的 UUID 自动登记到唯一管理员。升级已有数据库时保留历史账号角色、连接密钥与节点 `owner_id` 关联，既有节点仍按关联账号密钥接入，但这些历史成员凭据不授予管理后台权限；在线状态判定：最后活跃时间距当前不超过 30 秒；离线节点保留最后一次上报的动态值 | P1 | ✔ 完成 |
| M02 | 实时状态 | 内存保存最新的全部动态指标，供快照生成。节点 `Metrics` 同时按 §12 换算核心流量增量并写入记录与基线；启用资源历史（P5）时每 30 秒写入 `node_metrics`（§8.2）。验收：（a）流量：首次只记基线；节点 `boot_time` 变化或累计回退时以本次累计值为增量；主控重启后从 `transfer_baselines` 继续；记录与基线同一事务。（b）资源历史（P5）：`history_db_path` 为空时 API22 返回 404，meta 的 `resource_history` 为假；启用后每 30 秒一条，查询按 [architecture.md](architecture.md) §5 降采样；API22 查询经 `node_metrics` 主键，`EXPLAIN QUERY PLAN` 不出现 `SCAN` | P1（资源历史 P5） | 进行中 |
| M03 | 指标与历史存储 | §6、§8 与 [architecture.md](architecture.md) §5：记录的表结构、索引、清理与迁移；`init`、`migrate`、`migrate --check` 的实现（§7.1、§8.1，`init` 含首个管理员）；`serve` 启动时执行待执行迁移，迁移失败则启动失败（§8.1，入口见 M25，监听见 M22）。依赖 M25（骨架）。验收分两批。第一批只依赖 M25（配置加载与 CLI 解析），在 M25 完成后执行，只包括（1）（2）（3）（7）（8）中的 P1 内容。（1）以 `init --config <文件> --port <端口> --agent-address <主机:端口> --admin-password-file <文件>` 初始化空库：先执行 `V0001__p1_core.sql`，再写入出厂设置、连接设置与首个管理员；`--agent-address` 不符合 api.md §10.5 的对接地址格式时 `init` 失败；已有管理员时再次执行 `init` 失败。`init` 完成后 `migrate --check --config <文件>` 无输出。改动已应用的迁移文件后 `migrate --config <文件>` 以非 0 退出。在存在待执行迁移的主库上，`migrate --check --config <文件>` 逐行输出主库路径；执行 `migrate --config <文件>` 后再次检查无输出，`schema_migrations_core` 记录的版本与 §8.1 文件一致。（2）第一批应存在的表为 `V0001__p1_core.sql` 的 11 张表：`users`、`sessions`、`nodes`、`node_geo`、`settings`、`endpoint_migration`、`endpoint_migration_nodes`、`endpoint_old_ports`、`transfer_records`、`transfer_baselines`、`waf_records`。逐表比对 `PRAGMA table_info`、`foreign_key_list`、`index_list` 与 §8.2：列名、类型、可空、默认值、外键删除行为与索引一致；库中不存在其他业务表。（3）对下列 SQL 做 `EXPLAIN QUERY PLAN`，计划均为 `SEARCH` 且不出现 `SCAN`：`SELECT id FROM nodes WHERE owner_id = ?`；`SELECT node_id, ts FROM transfer_records WHERE node_id = ? AND ts >= ? AND ts < ?`；`SELECT token_hash FROM sessions WHERE user_id = ?`。（7）03:30 清理的 P1 部分（清理函数以注入的时钟运行）：`waf_records` 删除 `last_blocked_at` 超过 90 天的行，`sessions` 删除过期行，`transfer_records` 删除超过 30 天的行（周期流量规则部分随 P5 补验）；每批不超过 5000 行、每批一个事务。（8）直接删除 `nodes` 行后，同一事务内 `node_geo`、`transfer_baselines`、`transfer_records`、`endpoint_migration_nodes` 无该节点行（外键级联）。第二批随所属里程碑补验：（4）合成参考规模（25 节点 × 20 目标 × 30 天，约 2160 万行）写入并清理后，记录主库文件（含索引，`-wal` 合并后）的大小，大小不设上限（P2，依赖 `probe_records`）；（7）与（8）中 P2、P5 表的部分（`probe_records`、`node_metrics`、`alert_state`，以及监测服务删除后 `probe_records` 由后台清空、请求内只使用 `idx_probe_service`）；（9）资源历史库（P5）：启用后按 §8.1 执行 `node_metrics` 迁移，表结构与 §8.2 一致；（10）`serve` 迁移失败则启动失败（§8.1），迁移成功后才开始监听（监听随 M22）。（5）见 M07，（6）见 M02；API03、API21、API22、API54、令牌认证与会话认证的查询检查见 M07、M02、M17、M18、M04。其余条目随所属里程碑任务完成后补验。 | P1–P2（资源历史 P5） | 进行中 |
| M04 | 管理员账号与会话 | 唯一管理员登录、退出、改名改密、禁用密码登录（首次安装的管理员由 `init` 创建，见 M03）。验收：历史成员凭据或会话不能建立管理员权限；会话认证按 `sessions` 主键查询，`EXPLAIN QUERY PLAN` 不出现 `SCAN` | P1 | ✔ 完成 |
| M05 | 节点管理接口 | 增删改、排序权重、对游客隐藏、公开与私有备注、批量删除；手动指定地区（可空，留空按 IP 判定，规则见 N04）；刷新节点的 IP 数据（[architecture.md](architecture.md) §4.5）。验收：指定后国旗、国家/地区标签、详情页地区与卡片网络延迟颜色档位同步变化；清空后恢复按 IP 判定；节点端上报与 IP 变化不覆盖手动值 | P1 | 进行中 |
| M07 | 监测调度 | 名称、权重、目标、类型、间隔、TCPing 的大包或小包选择与单点大包尺寸（[dev-agent.md](dev-agent.md) §5）、覆盖范围（排除特定节点 / 仅特定节点）、对游客隐藏；主控按监测间隔为覆盖范围内的节点逐次下发单次任务（节点不自行定时），配置变化后更新调度。验收：修改系统默认大包尺寸后，跟随默认值的监测点在重新下发后生效，已单独填写尺寸的监测点不变；修改新增默认选项后，已有监测点不变；单点尺寸留空即跟随默认值，清空单点尺寸即恢复跟随；尺寸超出 40–1400 整数范围时拒绝保存；选择大包时“大包”右侧括号显示该点生效尺寸，新增与编辑弹窗一致；IPv6 与其他监测类型不受影响；覆盖范围内含不支持大包的节点时，选择大包的监测设置显示标注“该节点不支持大包，实际使用小包”；结果写入：每节点每服务每 N 次结果（N = `avg_ping_count`，默认 2）写一行，时间取最后一条的接收时间（§11）。验收：两次成功按均值；一次成功 d 与一次失败写 d/2；两次失败写 0。网络历史查询 API03、API21（1d/7d/30d）经 `probe_records` 主键，`EXPLAIN QUERY PLAN` 不出现 `SCAN`。降采样按 [architecture.md](architecture.md) §5 验收：同一服务同一段内的多条记录取均值，时间戳为段起点，无记录的段不返回，三种范围各用其分段时长，查询前后库内记录不变 | P2 | 进行中 |
| M09 | 通知方式与通知组 | Webhook：地址、GET/POST/PATCH/DELETE/PUT、JSON/Form、请求头、请求体、TLS 校验、单位格式化；保存时发送测试消息，可选不发送；通知组增删改 | P5 | ✔ 完成 |
| M10 | 告警规则 | 指标阈值（CPU、内存、交换、磁盘、网速、负载、连接数、进程数、温度）、离线、总流量与周期流量；覆盖范围；通知组；仅一次或总是；告警与恢复时触发任务；启用开关 | P5 | ✔ 完成 |
| M11 | 监测通知 | 通知组、失败通知、最大与最小延迟通知、状态变化触发告警任务与恢复任务、证书到期与变化通知（变化只在校验通过的探测之间比较，见 [dev-agent.md](dev-agent.md) §8） | P5 | ✔ 完成 |
| M12 | 计划任务 | Cron 与触发两种；覆盖范围含“告警节点”；通知组与成功通知；记录最后执行与结果；手动执行 | P5 | ✔ 完成 |
| M13 | IP 变更通知 | 启用开关、覆盖范围、特定节点、通知组、通知中是否显示完整 IP | P5 | ✔ 完成 |
| M14 | 动态域名 | 提供商 dummy、webhook、cloudflare、tencentcloud、he；域名、两项凭据、最大尝试次数（含首次）、Webhook 地址与请求参数、IPv4/IPv6 开关；自定义公共 DNS；节点级开关及其附加配置（启用后显示两项：DDNS 配置，英文逗号分隔的配置 ID 列表；覆盖 DDNS 域名，JSON 文本） | P5 | ✔ 完成 |
| M15 | 内网穿透 | 名称、节点、本地服务、绑定域名、启用；保留 Host 名单（面板全部公网入口域名，名单内的域名不能绑定为内网穿透域名） | P5 | ✔ 完成 |
| M17 | 访问防护 | 登录、节点认证、令牌失败计数与限速、封禁，手动解封与封禁。验收：封禁列表与判定（API54）按 `waf_records` 主键与 `last_blocked_at` 索引查询，`EXPLAIN QUERY PLAN` 不出现 `SCAN`（封禁与解封随 P3 补验） | P1（限速）；P3（封禁与解封） | 进行中 |
| M18 | API 令牌 | 唯一管理员创建令牌，设置名称、权限范围、限定节点和有效天数；令牌以管理员身份调用接口，并受所选权限范围、节点限制与资源覆盖限制；明文只显示一次；可吊销。验收：令牌认证按 `api_tokens.token_hash` 索引查询，`EXPLAIN QUERY PLAN` 不出现 `SCAN` | P5 | ✔ 完成 |
| M19 | MCP 接入 | 默认关闭；按令牌权限开放工具；审计日志 | P5 | ✔ 完成 |
| M20 | OAuth2 | 第三方账号绑定与登录；回调域名设置（用于生成回调地址的面板对外域名，面板访问域名与节点对接地址不同时填写；留空则按请求 Host） | P5 | ✔ 完成 |
| M22 | 端口与连接地址 | §5：安装值写入设置，后台修改面板服务端口、节点对接地址、节点是否使用 TLS；修改经节点检测后生效，流程见 §5，迁移状态持久化。`serve` 的监听（面板端口与仍在监听的旧端口，§5）由本任务实现；`set-connection --config <文件> …` 在本机直接修改面板端口、节点对接地址与 TLS（不经节点检测），供 `config master` 调用（S01）。验收：`set-connection` 修改后直接生效，不经节点检测；`serve` 启动后监听面板端口与全部仍在监听的旧端口；保存端口变更时按 §5 询问并存或切换，并列出其余仍在监听的旧端口供勾选；并存时新旧端口同时可连，全部节点完成后旧端口自动关闭，或点击按钮立即关闭，关闭后旧端口不可连接；零节点时并存立即完成；节点检测失败时保持原配置，并在后台区块列出原因；下发后超时（系统设置，默认 60 秒，可设 10–3600）仍无结果记为下发无响应，超时后到达的结果照常更新；迁移未完成时再次修改以新设置覆盖；节点重新上线后自动补发；后台列表显示节点当前对接地址与端口；主控重启后迁移状态保持 | P1 | 进行中 |
| M23 | 协议版本与节点升级 | 主控内记录自身协议版本与配套节点端版本。节点协议版本与主控不一致（更低或更高）时，主控下发更新到配套版本的指令：在线节点立即下发，离线节点在上线时下发，每次连接下发一次，直到版本一致。主控启动满 60 秒后才开始下发。版本一致前节点记为“待升级”，主控只处理基础通道消息（[architecture.md](architecture.md) §4.6），前台按离线显示。待卸载节点不下发 `UpdateAgent`（§9.1）。开启“禁用强制更新”的节点不下发指令，记为“需手动升级”。更新失败时后台显示节点回报的错误原文。验收：旧协议节点能连上新主控并完成更新；离线节点上线后收到指令；开启禁用项的节点版本不变且后台标记“需手动升级”；主控启动 60 秒内不下发指令；API30 对待卸载或卸载进行中的节点返回 `CONFLICT` 且不下发 `UpdateAgent` | P1 | 进行中 |
| M24 | 节点删除与远程卸载 | 实现见 §9.1，接口见 [api.md](api.md) API25。验收：不勾选卸载时只删除节点数据；在线节点回报 `accepted` 后才删除，超时或失败时保留节点并给出原因；离线节点按所选方式处理；待卸载节点上线后收到 `Uninstall` 且不重新登记；禁用远程卸载的节点不下发指令、保留节点，版本与数据不变；请求标识相符的迟到结果按同一规则处理；卸载进行中的节点对任何删除返回 `CONFLICT`；待卸载下发在删除互斥的串行段内确认节点仍为待卸载；待卸载节点按禁用状态与所属用户密钥处理；主控重启后待卸载状态保持；删除节点数据时同一事务内引用该节点的内网穿透规则置为停用（`nat_rules.enabled = 0`，M15 完成后补验）；API30 对待卸载或卸载进行中的节点返回 `CONFLICT`（判定见 M23） | P1 | 进行中 |
| M25 | 主控骨架 | `master/Cargo.toml`（工作区，二进制包版本 `0.1.0`；二进制包为 `server` crate，`[[bin]] name = "pikalot-master"`，与 ci.yml 的产物名一致）、`master/Cargo.lock`（`--locked` 必需）、`master/crates/{core,ext-api,ext-traffic,ext-netcard,server}/` 各含 `Cargo.toml` 与最小源码，依赖关系按 §7（`core` 不依赖任何 `ext-*`，`ext-*` 只依赖 `ext-api`）；配置文件加载（§12.3 的键，解析与校验）与 §7.1 全部子命令的参数解析骨架；`serve --config <文件>` 的入口与配置加载在本任务，启动时迁移见 M03，监听见 M22；`init`、`migrate`、`migrate --check` 的动作见 M03；`set-connection` 的动作见 M22；`--version` 在本任务实现，四行输出的取值来源为：主控版本取 `server` 包版本（`master/Cargo.toml` 工作区）、内嵌网页版本取 `web/package.json` 的 `version`、协议版本取 `agent/protocol/VERSION`、配套节点端版本取 `master/agent-release`（发版流水线写入，本地构建无该文件时该行输出 `-`，[api.md](api.md) §11.1），均在构建时读取；不含业务功能。与 N18、N19、F13、S08 同批提交（§3.1）。验收：在 `master/` 下运行 ci.yml 的 `check` 作业中的 fmt、clippy、test（`--locked`）通过；`cargo metadata` 中二进制包版本为 `X.Y.Z`，二进制目标名为 `pikalot-master`；ci.yml 的依赖图检查通过；`pikalot-master --version` 输出四行，取值与上述来源一致（协议版本依赖 N18 骨架，同批提交）；`pikalot-master serve --config <无效文件>` 以非 0 退出 | P1 | 进行中 |

P5 本地验收记录见 [P5 审查总表](review/p5-summary.md)。跨批任务的原总体状态保留，本批部分按下表记录。

| 范围 | P5 验收结果 |
| --- | --- |
| M02 的资源历史部分 | 已完成：启用后每 30 秒记录，关闭后 API22 返回 404、meta 为 false；节点与时间范围查询走主键，EXPLAIN 无 SCAN |
| M03 的 P5 存储部分 | 已完成：主库 V4、独立历史库迁移及真实 CLI 检查，P5 外键与分批清理、周期流量保留均有定向验证 |
| M24 的穿透联动部分 | 已完成：删除节点在同一事务停用引用的 NAT 规则，提交后回收相关转发，回滚不误回收 |

同时由主控实现、任务与状态记在各自文档中的任务：D01–D04、D06–D08（[data-delivery.md](data-delivery.md) §6）；T01–T05、T09、K01–K04、K06（[extensions.md](extensions.md)）；H04、H05 的服务端部分（[themes.md](themes.md) §5）。

## 5. 端口与连接地址

| 项目 | 安装时交互询问 | 无头参数 | 后台修改后的效果 |
| --- | --- | --- | --- |
| 面板服务端口 | 默认 `8008` | `--port`，缺省用默认值 | 按下方修改流程处理；新端口监听失败时保留原端口并报错。界面提示需同步反向代理与 CDN 回源 |
| 节点对接地址（域名或 IP:端口） | 是 | `--agent-address`，缺少时报错退出 | 经下方修改流程下发，节点检测通过后生效 |
| 节点是否使用 TLS | 是（默认否，直接回车即不使用 TLS） | `--agent-tls` / `--no-agent-tls` | 经下方修改流程下发，节点检测通过后生效 |

- 三项都在后台系统设置中修改。节点对接地址与 TLS 的修改下发给节点，节点检测通过后生效，失败时保持原配置。节点对接地址须带端口（“域名或 IP:端口”），不带端口拒绝保存。
- 主控默认监听所有地址，节点可直连面板端口；反向代理可选。现网节点直连面板端口，不经反向代理。
- 节点链路是否使用 TLS 随上述设置。现网节点对接未勾选 TLS（明文）。
- 脚本侧参数与默认值见 [scripts.md](scripts.md) §3。

修改流程（M22）：

- 修改面板端口并保存时，弹窗对本次被替换的当前端口（保存前设置中的面板端口）询问是否暂时并存新旧两个端口。并存：该端口与新端口同时监听，全部节点（含离线节点）完成最新设置后自动关闭。不并存：再选择“立即切换”（只监听新端口，直连节点会掉线，需到节点机器上手动修改）或“下发后立即关闭旧端口”（下发发出后关闭该端口，不等待节点结果）。该选择只作用于被替换的当前端口。
- 同一保存流程列出其余仍在监听的旧端口（不含新端口），每个端口显示在用节点数，默认全部勾选保留；取消勾选即立即关闭该端口（停止监听并断开其上全部连接）。列表只列更早遗留的端口，被替换的当前端口只由上一条的并存选择处理，不出现在列表中。保留的端口在全部节点完成最新设置后自动关闭；区块中可手动关闭单个或全部旧端口。
- 保存弹窗第一步同时展示将下发的对接地址与 TLS 设置供确认：对接地址可修改，预填规则为原对接地址的端口等于旧面板端口时替换为新端口，否则保持原值；TLS 沿用表单所填值。
- 只修改节点对接地址或 TLS 时不询问并存，直接下发。
- 下发内容为新的对接地址与 TLS 设置。节点先建立独立的探测连接并通过认证，成功才写入本机配置并切换，失败保持原配置并回报原因。节点检测需要新端口可连接，因此新端口先开始监听再下发。
- 关闭旧端口即停止监听并断开其上全部连接；尚未返回结果的节点记为“下发无响应”。关闭后节点能否恢复，取决于其能否连上新地址。“下发后立即关闭旧端口”模式下，无法经新地址连上的节点收不到回报，记为“下发无响应”。
- 未完成节点在后台单独列出，区分“下发无响应”（含离线）与“节点无法连接新的域名/端口”（附节点回报的错误原文）。下发后超过超时时长（系统设置，默认 60 秒，允许 10–3600 秒的整数，超范围拒绝保存）仍无结果的节点记为“下发无响应”；超时后到达的结果仍更新该节点状态。超时只影响原因显示，不触发关闭端口。节点重新上线时自动补发，并可单个或全部重试。
- 迁移状态（目标设置、各节点结果、旧端口是否开启）持久化，主控重启后保持，保留到下一次连接设置修改时覆盖。
- 迁移未完成时再次修改端口、对接地址或 TLS：新设置直接覆盖旧迁移，未完成和已完成的节点一律以最新设置为目标；已与最新设置一致的节点视为完成。
- 节点列表为空时，并存模式立即视为完成并关闭旧端口。离线节点长期不上线时，旧端口一直保留，直到全部完成或管理员手动关闭，不设自动超时关闭。
- 完成判定：节点经新设置连上主控后，上报的对接设置与目标一致即判定完成。比较规则：主机名不区分大小写，端口按数值比较，不做 DNS 解析。
- 之后生成的安装命令使用最新设置。
- 后台保存或关闭端口的操作关闭了浏览器当前访问的端口（页面地址的端口）时，该操作按成功处理：页面停止轮询与刷新请求，提示该端口已关闭并给出经新面板端口访问的地址，不自动跳转。
- `set-connection`（§7.1）同时结束进行中的迁移：清除全部节点迁移记录与保留旧端口列表；已有迁移记录时序号加 1、目标改为新设置。主控重启后只监听新的面板端口，不向节点下发。

## 6. 监测数据口径

- 节点逐次回报监测结果；主控对同一节点同一目标每 N 次结果取平均后存一条；N 为配置项 `avg_ping_count`。监测间隔 30 秒（现网），N 默认 2，每目标约每分钟一条。成功零毫秒样本、失败样本及查询降采样的处理见 [architecture.md](architecture.md) §5。
- 网络历史保留 30 天，超期自动删除；库内记录不改写，降采样只在查询时进行。
- 网络历史只提供延迟，没有丢包字段。界面上的丢包百分比是由延迟序列推算的值，延迟是测量值；算法见 [extensions.md](extensions.md)。
- 参考规模 25 节点 × 20 目标，30 天约 2160 万行（M03 验收时测量并记录数据库大小）；数据库大小不设上限。按节点与时间建索引，过期数据定期删除并回收空间。
- 流量持久化：由节点上报的网卡累计计数器换算增量，按 §12 的周期写入记录；节点或主控重启、计数回退时结果须正确。
- 资源历史是可选能力（配置项 `history_db_path`），现网未启用。未启用时资源图的 1 天、7 天、30 天按钮禁用（含登录后）；网络页的 7 天与 30 天只受登录限制；实时图由浏览器从打开页面起累积。

## 7. 技术栈与代码布局

| 层 | 选型 |
| --- | --- |
| 语言与运行时 | Rust；Tokio |
| HTTP | Axum + tower-http |
| 节点链路 | tokio-tungstenite；Protobuf（prost，protox 编译），协议定义引用 `agent/protocol/` |
| 存储 | SQLite（WAL），rusqlite 0.41.x，内置编译 SQLite |
| 迁移 | refinery 0.10.x |
| 压缩与网页资源 | brotli、flate2；rust-embed 内嵌 `web/dist` 的预压缩资源 |
| 出站请求 | reqwest；hickory-resolver |
| 地区查询 | 官方 nexttrace 完整版（独立程序） |
| 口令 | argon2（Argon2id） |
| 计划任务 | croner（六段 Cron） |
| MCP、OAuth2 | rmcp、oauth2 |
| 主题包解压 | zip、tar、flate2 |
| TLS | rustls + aws-lc-rs，系统证书库；入站 TLS 由反向代理或 CDN 终止 |

| crate | 内容 |
| --- | --- |
| `master/crates/core/` | 节点、指标、监测、告警、任务、账号、会话、限速、通知、DDNS、地区查询、存储与核心迁移 |
| `master/crates/ext-api/` | 扩展模块接口（只含 trait 与数据类型） |
| `master/crates/ext-traffic/` | 流量与到期及其迁移 |
| `master/crates/ext-netcard/` | 卡片网络信息及其迁移 |
| `master/crates/server/` | HTTP 与 WebSocket、节点接入、公开数据分发、主题包、内嵌网页、命令行与装配 |

`core` 不依赖任何 `ext-*`；`ext-*` 只依赖 `ext-api`；只有 `server` 同时认识两者；流水线检查该依赖图。

工具链版本与流水线一致，由 `rust-toolchain.toml` 与 `Cargo.lock` 固定：Rust 1.100.1、zig 0.15.2、cargo-zigbuild 0.24.1。构建顺序为先构建网页（[dev-web.md](dev-web.md) §8），再构建主控。版本号取 `master/Cargo.toml`。

### 7.1 命令行

| 子命令 | 行为 |
| --- | --- |
| `serve --config <文件>` | 执行待执行迁移后启动服务 |
| `init --config <文件> [--port …] --agent-address … [--agent-tls] [--site-name …] [--admin-user …] [--admin-password-file …]` | 首次安装：建库、写入连接设置、创建首个管理员。未提供密码时随机生成并打印一次；已初始化时失败 |
| `migrate --config <文件>` | 执行全部待执行迁移后退出，不启动服务；成功退出 0 |
| `migrate --check --config <文件>` | 只读检查。把有待执行迁移的数据库文件路径逐行输出，没有则无输出；成功退出 0 |
| `set-connection --config <文件> [--port …] [--agent-address …] [--agent-tls \| --no-agent-tls]` | 供 `config master` 在本机直接修改面板端口、节点对接地址与 TLS，不经节点检测。选项含义与 `init` 相同，至少给出一项，未给出的项保持不变 |
| `--version` | 输出主控版本、内嵌网页版本、协议版本、配套节点端版本 |

首个管理员的默认用户名为 `admin`。配置文件键见 [api.md](api.md) §12.3。

## 8. 存储

### 8.1 访问方式与迁移

- 主控是唯一写入者：一个专用写线程批量提交事务；查询用独立只读连接，在阻塞线程池执行。每个连接启用 `PRAGMA foreign_keys = ON`。
- 资源历史库与主库必须是不同文件。既有路径按操作系统文件身份检查，硬链接或符号链接别名不能绕过；未创建路径解析到最近存在的祖先后规范比较，Windows 对尚未创建路径的 ASCII 大小写别名也拒绝。`init`、`migrate` 在主库迁移后、历史迁移前再次检查；`migrate --check` 只读校验，不创建文件。
- 迁移文件：主库在 `master/crates/core/migrations/`；每个扩展模块在自己的 crate 下 `migrations/` 目录（`master/crates/ext-traffic/migrations/`、`master/crates/ext-netcard/migrations/`），其表仍在主库中；资源历史库在 `master/crates/core/history-migrations/`。
- 文件名为 `V<四位序号>__<描述>.sql`，描述只用小写字母、数字与下划线。同一迁移组内序号从 `0001` 起连续递增，不跳号、不复用。
- 迁移记录表每组一张，由迁移框架 refinery 0.10.x（§7）维护，记录版本、名称、执行时间与校验和：`schema_migrations_core`（主库核心）、`schema_migrations_traffic`、`schema_migrations_netcard`（主库中的扩展模块）、`schema_migrations_history`（资源历史库内）。
- 执行顺序为核心、扩展模块、资源历史库，每组内按序号执行尚未记录的迁移，每条迁移在各自事务中提交。`serve` 启动时迁移失败则启动失败；`migrate` 失败则以非 0 退出。`init` 先执行全部迁移，再写入设置出厂值、连接设置与首个管理员。
- 版本规则：已随正式版发布的迁移文件不得修改或删除，变更只能新增序号更大的文件；已记录迁移的校验和与文件不一致时启动失败。没有降级迁移，回退依靠升级前备份（[scripts.md](scripts.md) §4.1）。
- 表的归属：一张表在其首次出现的里程碑迁移中整表创建，包含 [api.md](api.md) 中该表对象的全部列（列的功能可在后续里程碑启用）。迁移文件之间的外键只指向先行文件中的表；指向后续里程碑表的引用不建 SQL 外键，按 §8.2 约定由应用层处理。
- 迁移与里程碑对应如下；`transfer_*` 由 P1 的指标入库写入（§12），P5 警报读取：

| 迁移组 | 文件 | 里程碑 | 表 |
| --- | --- | --- | --- |
| 核心（主库） | `V0001__p1_core.sql` | P1 | `users`、`sessions`、`nodes`、`node_geo`、`settings`、`endpoint_migration`、`endpoint_migration_nodes`、`endpoint_old_ports`、`transfer_records`、`transfer_baselines`、`waf_records` |
| 核心（主库） | `V0002__p2_monitor.sql` | P2 | `services`、`service_certificates`、`probe_records` |
| 核心（主库） | `V0003__p3_theme.sql` | P3 | `themes` |
| 核心（主库） | `V0004__p5_features.sql` | P5 | `tasks`、`notifications`、`notification_groups`、`notification_group_members`、`alert_rules`、`alert_state`、`ddns_profiles`、`nat_rules`、`api_tokens`、`oauth_bindings`、`mcp_audit` |
| 流量与到期 | `V0001__traffic.sql` | P3 | `ext_traffic_module`、`ext_traffic_config`、`ext_traffic_records`、`ext_traffic_baselines`、`ext_traffic_calibrations` |
| 卡片网络信息 | `V0001__netcard.sql` | P3 | `ext_netcard_module`、`ext_netcard_settings` |
| 资源历史库 | `core/history-migrations/V0001__node_metrics.sql`（独立迁移目录） | P5 | `node_metrics` |

- 收到 SIGTERM 时停止接收请求与节点连接，写完写队列、补写流量记录后退出，最长 10 秒。

### 8.2 数据表

主库 `pikalot.db` 含 33 张业务表，资源历史库含 1 张（`node_metrics`）。下文每表列出列、键与索引、外键；JSON 列注明结构依据。

- 类型：整数 ID 为 `INTEGER` 主键；有子记录或被引用的表 ID 加 `AUTOINCREMENT`，保证删除后 ID 不复用（节点重新登记得到新 ID）。时间为 `INTEGER` UTC 毫秒；纯日期为 `TEXT`（`YYYY-MM-DD`，北京日期）；布尔为 `INTEGER` 0/1；枚举为 `TEXT` 加 `CHECK ... IN (...)`；哈希为小写十六进制 `TEXT`。
- JSON 列为 `TEXT` 并加 `CHECK (json_valid(列))`，可空列为 `IS NULL OR json_valid(列)`。
- 索引：主键与唯一约束自动建立；所有 `owner_id`、外键列与下文注明的查询列建索引。行数少的配置表只列上述索引。
- `created_at`、`updated_at`：[api.md](api.md) §6 的对象（`services`、`notifications`、`notification_groups`、`alert_rules`、`tasks`、`ddns_profiles`、`nat_rules`）都有。
- 外键：`owner_id` → `users(id)` `ON DELETE RESTRICT`，保留历史资源归属关联；会话、令牌、第三方绑定 → `users` `ON DELETE CASCADE`。节点与监测服务的子表（`node_geo`、`transfer_baselines`、`transfer_records`、`endpoint_migration_nodes`、`alert_state`、`service_certificates`）与 `notification_group_members` 随父行 `ON DELETE CASCADE`。
- 不设 SQL 外键的引用：引用节点、服务、通知组、任务、DDNS 配置的 ID 列（JSON 或普通整数列），以及 `probe_records`、`node_metrics`（行数大）。应用层规则：写入时每个 ID 须存在且管理员有权操作（否则 422）；网页只提交仍存在的 ID；删除被引用对象时检查引用，仍被引用则 409 `CONFLICT`。
- 删除节点（API25、§9.1）：同一事务内删除 `nodes` 行（子表级联），并把 `nat_rules` 中 `server_id` 为该节点的规则置为 `enabled = 0`。JSON 列中的旧节点 ID 不改写：ID 不复用，读取时不匹配任何节点。随后后台分批删除 `probe_records` 与资源历史库中该节点的行（§8.3）；扩展表由删除事件清理（[extensions.md](extensions.md) §1）。
- 删除其他对象：监测服务删除时 `probe_records` 后台分批删除，`ext_netcard_settings` 经事件移除引用；通知删除时其在 `notification_group_members` 中的行级联删除（API47）；DDNS 配置删除时，同一事务内从 `nodes.ddns_profile_ids` 移除该 ID，并删除 `nodes.ddns_domain_override` 中对应的键（API49）；数据库直接删除用户记录时，会话、令牌、第三方绑定按外键级联删除。
- 错误记录（`nodes.update_error`、`nodes.uninstall_error`）：NULL，或 JSON `{"code": "<错误码，取 api.md §1.5>", "detail": "<原文>"}`，`detail` 可省略。节点回报失败时：更新的 `download_failed`、`verify_failed`、`rolled_back` 与卸载的 `failed` 记 `UPSTREAM_FAILED`；`disabled` 记 `NODE_DISABLED`；未知 `status` 按失败记 `UPSTREAM_FAILED`；`detail` 为节点回报的错误原文，为空则省略。主控自行判定只记 `code`：`Uninstall` 实际下发后 10 秒无回应记 `NODE_TIMEOUT`；待卸载节点重连且 `Hello` 报告禁用记 `NODE_DISABLED`。发起新的实际下发时清空；收到成功结果（`succeeded`、`accepted`）时清空。网页显示规则见 [ui.md](ui.md) §4.2。

#### `users`（P1）

`id` 主键；`username` TEXT NOT NULL，唯一；`password_hash` TEXT NOT NULL（Argon2id 编码串）；`role` TEXT NOT NULL，取值 `admin`、`member`；`reject_password` INTEGER NOT NULL DEFAULT 0；`agent_secret` TEXT NOT NULL，唯一，为连接密钥（32 个随机字符，明文保存，接口不回传，API31）；`last_login_at` INTEGER NULL。

#### `sessions`（P1）

`token_hash` TEXT 主键（会话令牌的 SHA-256）；`user_id` INTEGER NOT NULL，外键 CASCADE；`csrf_token` TEXT NOT NULL；`ip` TEXT NOT NULL（登录时的来源地址，[api.md](api.md) §1.2）；`expires_at` INTEGER NOT NULL。索引：`user_id`（撤销全部会话）、`expires_at`（每日清理过期会话）。

#### `nodes`（P1）

`id` 主键；`uuid` TEXT NOT NULL，唯一，小写；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`weight` INTEGER NOT NULL DEFAULT 0；`hidden_for_guest` INTEGER NOT NULL DEFAULT 0；`private_note`、`public_note` TEXT NOT NULL DEFAULT ''（`public_note` 为原始文本，或 API23 的 `billingDataMod`、`planDataMod` JSON 文本）；`region_manual` TEXT NULL（两位地区代码）；`enable_ddns` INTEGER NOT NULL DEFAULT 0；`ddns_profile_ids` TEXT NOT NULL DEFAULT '[]'；`ddns_domain_override` TEXT NULL；`host_info` TEXT NULL；`supports_terminal`、`supports_large_packet` INTEGER NOT NULL DEFAULT 0；`ipv4`、`ipv6` TEXT NULL（最近上报的公网地址）；`use_ipv6_for_region` INTEGER NOT NULL DEFAULT 0；`agent_version` TEXT NULL；`protocol_version` INTEGER NULL（以上两项取自 `Hello`，未连接过为 NULL）；`connected_address` TEXT NULL（`Hello` 的 `server_address` 原值，域名不解析）；`connected_tls` INTEGER NULL；`force_update_disabled`、`remote_uninstall_disabled` INTEGER NOT NULL DEFAULT 0；`update_error` TEXT NULL（错误记录，见 §8.2 约定）；`uninstall_pending` INTEGER NOT NULL DEFAULT 0；`uninstall_error` TEXT NULL（错误记录）；`uninstall_request_id` INTEGER NULL（最近一次 `Uninstall` 的 `request_id`，uint64，生成规则见 [api.md](api.md) §10.5）；`last_seen_at` INTEGER NULL（最后活跃时间，§9）；`last_metrics` TEXT NULL（最后一次动态值，每分钟与停机时写入，§9）。

- 索引：`owner_id`。
- `host_info` 结构依据 [api.md](api.md) §10.3 的 HostInfo 加 `Hello` 的 `arch`：`platform`、`platform_version`、`arch`、`cpu_model`、`cpu_cores`、`mem_total`、`swap_total`、`disk_total`、`virtualization`、`boot_time`（API02、API20 字段），未提供的为 null。
- `last_metrics` 结构依据 [api.md](api.md) §10.3 的 Metrics 字段（API01 列），可选字段缺省为 null。
- `ddns_profile_ids` 为整数数组，`ddns_domain_override` 为 API24 结构。
- API27、API28 的节点本机配置（除 `force_update_disabled`、`remote_uninstall_disabled` 外）不落库，由 API27 实时读取。

#### `node_geo`（P1）

`node_id` INTEGER 主键，外键 CASCADE；`region` TEXT NULL（IP 判定的两位代码，NULL 为地区未知）；`ip` TEXT NOT NULL（查询所用 IP，[architecture.md](architecture.md) §4.5）；`checked_at` INTEGER NOT NULL。API23 的 `region_detected`、`region_ip`、`region_checked_at` 即这三列；生效地区为 `nodes.region_manual` 非空时的值，否则为 `region`。

#### `transfer_baselines`（P1）

`node_id` INTEGER 主键，外键 CASCADE；`boot_time` INTEGER NOT NULL；`rx_total`、`tx_total` INTEGER NOT NULL（上次的累计计数器，§12）。

#### `transfer_records`（P1）

主键 (`node_id`, `ts`)，`WITHOUT ROWID`；`node_id` 外键 CASCADE；`ts` INTEGER NOT NULL（整点，UTC 毫秒）；`rx_bytes`（入站）、`tx_bytes`（出站）INTEGER NOT NULL DEFAULT 0。保留规则见 §8.3。

#### `settings`（P1）

`key` TEXT 主键；`value` TEXT NOT NULL，JSON。键名与值结构依据 API61（键名即字段名，值为对应 JSON 类型，如 `reserved_hosts` 为字符串数组、`ip_change_notify` 为对象），另含 API32 的 `panel_port`（整数）、`agent_address`（字符串）、`agent_tls`（布尔），API64 的 `theme_fallback_enabled`（布尔），API65 的 `active_theme_id`（字符串）。`init` 写入全部键。

出厂值：`site_name` 为 `Pikalot Monitor`（`--site-name` 指定时取该值）；`language` 为 `zh-CN`；`custom_code`、`dashboard_custom_code`、`oauth2_callback_host`、`web_real_ip_header`、`agent_real_ip_header` 为空字符串；`reserved_hosts`、`ddns_dns_servers` 为空数组；`ip_change_notify` 为 `{"enabled": false, "cover": "exclude", "server_ids": [], "notification_group_id": null, "show_full_ip": false}`；`theme_fallback_enabled` 为 `false`；`active_theme_id` 为 `default`（内置默认主题的 ID）；`panel_port`、`agent_address`、`agent_tls` 取 `init` 参数；API61 中标注出厂值或默认值的字段取标注值。

#### `endpoint_migration`（P1）

单行：`id` INTEGER 主键，`CHECK (id = 1)`；`seq` INTEGER NOT NULL（迁移序号，每次保存连接设置加 1，与 `SwitchEndpoint`、`EndpointResult` 的 `seq` 对应，§5）；`panel_port` INTEGER NOT NULL、`agent_address` TEXT NOT NULL、`agent_tls` INTEGER NOT NULL（目标设置）；`started_at` INTEGER NOT NULL。行不删除；无未完成节点且无保留旧端口时，API33 的 `migration` 为 null。

#### `endpoint_migration_nodes`（P1）

`node_id` INTEGER 主键，外键 CASCADE；`seq` INTEGER NOT NULL（所属迁移序号，结果的 `seq` 不符时忽略）；`done` INTEGER NOT NULL DEFAULT 0（1 为已与目标一致，§5）；`dispatched_at` INTEGER NULL（最近一次实际下发的时刻，NULL 为未下发，含离线）；`detail` TEXT NULL（节点回报的连接失败原文，节点回报的原文为空时存空字符串）。未完成时：`detail` 非 NULL 为 `connect_failed`，否则为 `no_response`（含超时与离线；超时由 `dispatched_at` 与系统设置的超时时长判定）。迁移开始时为全部节点建行，迁移期间新登记的节点在首次 `Hello` 时补建行。

#### `endpoint_old_ports`（P1）

`port` INTEGER 主键（1–65535）；`opened_at` INTEGER NOT NULL。表中端口与面板端口一同在主控启动时监听（§5）。在用节点数按 `nodes.connected_address` 的端口推算（API33）。

#### `waf_records`（P1）

主键 (`ip`, `block_identifier`)，均为 TEXT。`block_identifier` 取值 `user:<用户 ID>`、`unknown_user`、`token`、`agent`、`manual`；`count` INTEGER NOT NULL DEFAULT 0（累计，不衰减，[api.md](api.md) §1.8）；`last_reason` TEXT NOT NULL，取值 `login_failed`、`token_invalid`、`agent_auth_failed`、`manual`、`oauth2_failed`（API54）；`last_blocked_at` INTEGER NOT NULL。索引：`last_blocked_at`（列表倒序分页与 90 天清理）。

#### `services`（P2）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`weight` INTEGER NOT NULL DEFAULT 0；`type` TEXT NOT NULL DEFAULT 'http'，取值 `http`、`icmp`、`tcp`；`target` TEXT NOT NULL；`interval_secs` INTEGER NOT NULL DEFAULT 30，≥ 1；`probe_mode` TEXT NULL，取值 `large`、`small`，仅 `tcp` 有值（新增时省略则取系统默认探测方式并存为具体值，API41）；`packet_size` INTEGER NULL，40–1400，NULL 跟随系统默认大包尺寸；`cover` TEXT NOT NULL DEFAULT 'exclude'，取值 `exclude`、`include`；`server_ids` TEXT NOT NULL DEFAULT '[]'（JSON 整数数组，覆盖范围的节点 ID）；`hidden_for_guest` INTEGER NOT NULL DEFAULT 0；`notification_group_id` INTEGER NULL（不设外键）；`notify_failure`、`notify_latency`、`enable_trigger_tasks` INTEGER NOT NULL DEFAULT 0；`max_latency_ms`、`min_latency_ms` INTEGER NOT NULL DEFAULT 0，≥ 0；`failure_task_ids`、`recover_task_ids` TEXT NOT NULL DEFAULT '[]'（JSON 整数数组，任务 ID）；`created_at`、`updated_at` INTEGER NOT NULL。

- 约束：`probe_mode` 非空当且仅当 `type` 为 `tcp`。索引：`owner_id`。
- 派生值不存储：`effective_packet_size`（`packet_size`，为空时取系统默认大包尺寸）与 `unsupported_server_ids`（实际覆盖范围内 `nodes.supports_large_packet` 为假的节点，见 api.md §6.1）。

#### `service_certificates`（P2）

`service_id` INTEGER 主键，外键 CASCADE；`not_after` INTEGER NOT NULL（UTC 毫秒）；`issuer` TEXT NOT NULL；`sha256` TEXT NOT NULL（叶证书指纹）；`updated_at` INTEGER NOT NULL。只保存最近一次探测到的证书（API40、§13.3）。

#### `probe_records`（P2）

主键 (`node_id`, `ts`, `service_id`)，`WITHOUT ROWID`，三列均为 INTEGER NOT NULL；`latency_ms` REAL NOT NULL（平均延迟，毫秒）。`ts` 为该组最后一条结果的接收时间（§11）。不存成败与丢包（§6）。不设外键；索引 `idx_probe_service`（`service_id`，删除监测服务时分批删除）。

#### `themes`（P3）

`id` TEXT 主键（主题 ID）；`version` TEXT NOT NULL；`revision` TEXT NOT NULL（“版本号-内容哈希前 8 位”，API06 路径，导入覆盖后改变）；`manifest` TEXT NOT NULL，JSON（`theme.json` 的全部字段，结构依据 [themes.md](themes.md) §2）；`settings` TEXT NULL，JSON 对象（主题设置值，结构依据清单的 `settingsSchema`，见 [themes.md](themes.md) §1；NULL 表示全部取默认值）；`builtin` INTEGER NOT NULL DEFAULT 0。主题包文件存于 `<data_dir>/themes/<id>/<revision>/`，导入的临时包不入库（API68）；启用中的主题由 `settings.active_theme_id` 决定。

#### `notification_groups`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`created_at`、`updated_at` INTEGER NOT NULL。索引：`owner_id`。

#### `notifications`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`url` TEXT NOT NULL；`method` TEXT NOT NULL DEFAULT 'GET'，取值 `GET`、`POST`、`PATCH`、`DELETE`、`PUT`；`content_type` TEXT NOT NULL DEFAULT 'json'，取值 `json`、`form`；`headers` TEXT NOT NULL DEFAULT '{}'（JSON 对象，[api.md](api.md) §6.3）；`body` TEXT NOT NULL DEFAULT '{}'（JSON 对象文本模板，[api.md](api.md) §6.3）；`verify_tls` INTEGER NOT NULL DEFAULT 1；`format_units` INTEGER NOT NULL DEFAULT 0；`created_at`、`updated_at` INTEGER NOT NULL。索引：`owner_id`。

#### `notification_group_members`（P5）

主键 (`group_id`, `notification_id`)，两列均为外键 CASCADE（分别指向 `notification_groups` 与 `notifications`）。索引：`notification_id`。

#### `tasks`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`type` TEXT NOT NULL DEFAULT 'cron'，取值 `cron`、`trigger`；`schedule` TEXT NULL（六段 Cron，仅 `cron`）；`command` TEXT NOT NULL；`cover` TEXT NOT NULL DEFAULT 'include'，取值 `include`、`exclude`、`alert_node`（`alert_node` 仅 `trigger`）；`server_ids` TEXT NOT NULL DEFAULT '[]'（JSON 整数数组）；`notification_group_id` INTEGER NULL（不设外键）；`notify_success` INTEGER NOT NULL DEFAULT 0；`last_run_at` INTEGER NULL；`last_success` INTEGER NULL（NULL 为从未执行，§13.4）；`created_at`、`updated_at` INTEGER NOT NULL。

- 约束：`type` 为 `cron` 时 `schedule` 非空，为 `trigger` 时 `schedule` 为空。索引：`owner_id`。执行输出不入库。

#### `alert_rules`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`rules` TEXT NOT NULL，JSON 数组，每条结构依据 [api.md](api.md) §6.4（周期类型含 `cycle_start`、`cycle_interval`、`cycle_unit`）；`notification_group_id` INTEGER NULL（不设外键）；`trigger_mode` TEXT NOT NULL DEFAULT 'always'，取值 `always`、`once`；`failure_task_ids`、`recover_task_ids` TEXT NOT NULL DEFAULT '[]'（JSON 整数数组）；`enabled` INTEGER NOT NULL DEFAULT 1；`created_at`、`updated_at` INTEGER NOT NULL。索引：`owner_id`。

#### `alert_state`（P5）

主键 (`rule_id`, `node_id`)，两列均为外键 CASCADE。`abnormal` INTEGER NOT NULL DEFAULT 0（1 为异常状态）；`last_notified_at` INTEGER NULL（当前状态下最近一次通知的时刻）；`silence_secs` INTEGER NOT NULL DEFAULT 0（当前静默期长度：首次通知后为 900，之后每次翻倍，上限 86400；0 为未通知过）。状态切换（进入或离开异常）时两列清零，使异常通知与恢复通知各自的静默在对方状态下解除（§13.2）。索引：`node_id`。修改规则时删除该规则的全部行（API48）。

#### `ddns_profiles`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`provider` TEXT NOT NULL DEFAULT 'dummy'，取值 `dummy`、`webhook`、`cloudflare`、`tencentcloud`、`he`；`domains` TEXT NOT NULL DEFAULT '[]'（JSON 字符串数组，[api.md](api.md) §6.5）；`access_id`、`access_secret` TEXT NULL（明文保存，接口只回传 `has_access_secret`，API49）；`max_retries` INTEGER NOT NULL DEFAULT 3，≥ 1；`enable_ipv4` INTEGER NOT NULL DEFAULT 1；`enable_ipv6` INTEGER NOT NULL DEFAULT 0；`webhook_url` TEXT NULL；`webhook_method` TEXT NULL，取值同 `notifications.method`；`webhook_content_type` TEXT NULL，取值 `json`、`form`；`webhook_headers`、`webhook_body` TEXT NULL（JSON 对象文本）；`created_at`、`updated_at` INTEGER NOT NULL。索引：`owner_id`。

#### `nat_rules`（P5）

`id` 主键；`owner_id` INTEGER NOT NULL，外键 RESTRICT；`name` TEXT NOT NULL；`server_id` INTEGER NOT NULL（节点 ID，不设外键；节点删除时 `enabled` 置 0，§9.1）；`local_address` TEXT NOT NULL（`地址:端口`）；`domain` TEXT NOT NULL，唯一，比较不区分大小写（`COLLATE NOCASE`）；`enabled` INTEGER NOT NULL DEFAULT 1；`created_at`、`updated_at` INTEGER NOT NULL。索引：`owner_id`、`server_id`。

#### `oauth_bindings`（P5）

主键 (`provider`, `external_id`)，均为 TEXT；`user_id` INTEGER NOT NULL，外键 CASCADE。索引：`user_id`。OAuth2 的 `state` 与发起人 ID 不入库，只存内存，300 秒内有效且一次有效（API16、API17）；主控重启后未完成的认证失效。

#### `api_tokens`（P5）

`id` 主键；`user_id` INTEGER NOT NULL，外键 CASCADE；`name` TEXT NOT NULL（不超过 128 字节，API57）；`token_hash` TEXT NOT NULL，唯一（令牌的 SHA-256）；`scopes` TEXT NOT NULL，JSON 字符串数组（权限标识，API57，[api.md](api.md) §7.1，1–32 项）；`server_ids` TEXT NOT NULL DEFAULT '[]'，JSON 整数数组（API57，空数组表示不限节点）；`expires_at` INTEGER NULL（NULL 为永不过期）；`last_used_at` INTEGER NULL。索引：`user_id`。

#### `mcp_audit`（P5）

`id` 主键；`created_at` INTEGER NOT NULL；`user_id`、`token_id` INTEGER NOT NULL（不设外键，用户或令牌删除后记录保留）；`tool` TEXT NOT NULL（API59 工具名）；`node_id` INTEGER NULL；`args_sha256` TEXT NOT NULL；`args_summary` TEXT NULL（不超过 512 字符，不含文件内容与凭据）；`result` TEXT NOT NULL，取值 `ok`、`error`；`error_code` TEXT NULL（[api.md](api.md) §1.5）；`error_message` TEXT NULL（不超过 512 字符）；`duration_ms` INTEGER NOT NULL；`ip` TEXT NOT NULL。索引：`created_at`（90 天清理）。无查询界面与接口。

#### `ext_traffic_module`（P3）

`id` INTEGER 主键，`CHECK (id = 1)`；`enabled` INTEGER NOT NULL DEFAULT 1（API71）。迁移插入一行。

#### `ext_traffic_config`（P3）

`node_id` INTEGER 主键（不设外键，节点删除时由事件清理）；`quota_bytes` INTEGER NULL（正整数，NULL 为无限）；`direction` TEXT NOT NULL，取值 `in`、`out`、`both`；`reset_day` INTEGER NOT NULL，1–31；`expires_on` TEXT NULL（`YYYY-MM-DD`，北京日期）；`count_from` INTEGER NOT NULL（统计起始时间，UTC 毫秒）。删除配置时同时删除该节点的校准（API73 的“节点未配置”）。

#### `ext_traffic_records`（P3）

主键 (`node_id`, `ts`)，`WITHOUT ROWID`；`ts` 为分钟整点（UTC 毫秒）；`in_bytes`、`out_bytes` INTEGER NOT NULL DEFAULT 0（分钟增量，[extensions.md](extensions.md) §2.2）。每天 03:30 删除早于该节点上一周期起点的记录；节点无配置时保留（API72 保留累计记录）。

#### `ext_traffic_baselines`（P3）

`node_id` INTEGER 主键；`boot_time` INTEGER NOT NULL；`rx_total`、`tx_total` INTEGER NOT NULL（上次的累计计数器，[extensions.md](extensions.md) §2.2）。与核心的 `transfer_baselines` 相互独立。

#### `ext_traffic_calibrations`（P3）

`node_id` INTEGER 主键；`entered_used_bytes` INTEGER NOT NULL，≥ 0（录入的当期已用量 A）；`measured_bytes` INTEGER NOT NULL（录入时的测量值 M）；`period_start` TEXT NOT NULL（所属周期起始日，`YYYY-MM-DD`，北京日期）。进入其他周期时自动失效（[extensions.md](extensions.md) §2.4）。

#### `ext_netcard_module`（P3）

`id` INTEGER 主键，`CHECK (id = 1)`；`enabled` INTEGER NOT NULL DEFAULT 1（API71）。迁移插入一行。

#### `ext_netcard_settings`（P3）

`id` INTEGER 主键，`CHECK (id = 1)`；`groups` TEXT NOT NULL，JSON 数组，按顺序排列，每项含 `key`、`name`、`service_ids`（整数数组）（API75）；`window_start` TEXT NOT NULL DEFAULT '14:00'（`HH:MM`，北京时间）；`window_hours` INTEGER NOT NULL DEFAULT 12，1–24；`reference_service_id` INTEGER NULL（不设外键）。迁移插入出厂行：分组 `ct`、`cu`、`cm`（名称电信、联通、移动，目标为空）。监测服务删除时，由删除事件从 `groups` 与 `reference_service_id` 中移除该服务。

#### `node_metrics`（资源历史库，P5）

主键 (`node_id`, `ts`)，`WITHOUT ROWID`；`ts` UTC 毫秒，每 30 秒一条；`cpu` REAL NULL；`mem_used`、`swap_used`、`disk_used`、`process_count`、`tcp_count`、`udp_count` INTEGER NULL（字段依据 API22；节点未提供或被跳过时为 NULL）；`net_up_speed`、`net_down_speed` REAL NULL（与 Metrics 的 double 一致）。不设外键；节点删除时由后台分批删除（§8.3）。未设置 `history_db_path` 时不创建该库。API22仅查询这九种瞬时指标，聚合段内取均值；不含累计流量与运行时间列。

### 8.3 查询与清理上界

- 网络历史按主键的 (`node_id`, `ts` 范围) 读取。参考规模（25 节点 × 20 目标 × 30 天）约 2160 万行（M03 验收时测量并记录含索引的数据库大小；大小不设上限）。
- 请求路径的查询及所用索引：资源历史（API22）→ `node_metrics` 主键；网络历史（API03、API21）→ `probe_records` 主键；周期流量求和 → `transfer_records` 与 `ext_traffic_records` 主键 (`node_id`, `ts`)；令牌认证 → `api_tokens.token_hash`；会话 → `sessions` 主键；封禁列表与判定（API54、[api.md](api.md) §1.8）→ `waf_records` 主键（按 `ip` 前缀）与 `last_blocked_at`；节点列表 → `nodes.owner_id`。
- 每天 03:30（主控本机时间）与启动时清理：网络监测记录与资源历史超过 30 天；审计记录（`mcp_audit`）与封禁记录（`waf_records`，按 `last_blocked_at`）超过 90 天；过期会话；核心流量记录只保留最近 30 天与各启用中周期流量规则当前周期内的记录（两者取更早的起点），更早的删除；扩展流量记录按 [extensions.md](extensions.md) §2.2 删除。
- 删除按节点或服务分批进行，每批不超过 5000 行、一个事务。包括：监测记录、资源历史与核心流量记录的清理；删除节点后 `probe_records`、`node_metrics` 中该节点的行；删除监测服务后其 `probe_records` 行。这些删除在后台进行，不在请求内扫描。
- 每周日 04:00 回收空间（`VACUUM`）。

## 9. 节点接入与状态

- 路径与帧见 [api.md](api.md) §10；认证失败与封禁按 [api.md](api.md) §1.8。
- 新库只创建唯一管理员连接密钥，未登记 UUID 自动登记到唯一管理员；已有库保留角色字段、连接密钥与 `owner_id` 关联，已登记 UUID 仍按关联账号密钥校验。历史成员凭据只维持既有节点接入，不授予管理后台权限。节点名称为随机生成的两个英文单词（连字符连接）。
- 同一 UUID 建立新控制连接时关闭旧连接。探测连接不算控制连接，按 [api.md](api.md) §10.1 只做认证。
- 节点的新增就是首次连接登记。删除节点后其资料与历史无法恢复；节点端仍在运行时会以新节点（新 ID、新名称）重新登记。
- 在线判定：最后活跃时间距当前不超过 30 秒，由主控写入快照。
- 内存保存每个节点最新的动态值；离线节点保留最后一次的值，随停机与每分钟写入 `nodes`。
- 协议版本处理见 M23 与 [architecture.md](architecture.md) §4.6。

### 9.1 节点删除与远程卸载

删除节点时可勾选“同时卸载节点端 Agent”，默认不勾选。接口见 [api.md](api.md) API25。

- 不勾选：只删除节点数据（范围同 API25）。节点端仍在运行时会作为新节点重新登记。
- 进行中标记只在内存：发送 `Uninstall` 时对该节点原子地检查并置位；收到 `request_id` 相符的结果、发出后满 10 秒、或该节点控制连接断开时释放；主控重启后不存在。卸载进行中的节点，任何针对它的删除请求（不勾选、`delete_now`、`wait`、在线卸载）都返回 `CONFLICT` 且节点不变；`uninstall` 为 `false` 的批量为整体事务，任一节点进行中则整批 409 `CONFLICT`。
- 同一节点的删除数据、置待卸载、下发 `Uninstall` 串行执行。删除数据时在同一步清除待卸载状态并关闭该节点连接。
- 勾选提交后，在线节点并发下发 `Uninstall`（携带 `request_id`），最多等 10 秒 `UninstallResult`。`accepted` 后删除节点数据；`failed` 时保留节点并返回错误原文；`disabled` 时保留节点（`NODE_DISABLED`），将 `remote_uninstall_disabled` 置为开启并记录原因；10 秒无回应时保留节点（`NODE_TIMEOUT`）。超时后到达的结果同样按 [api.md](api.md) §10.2 处理：`request_id` 与该节点最近一次请求相符则处理（`accepted` 仍删除节点数据），不相符则忽略。
- 禁用判断：主控记录的禁用状态以节点最近一次 `Hello` 上报与主控成功下发的配置（API28、API29，节点回报保存成功后）两者中较新者为准；下发成功即更新 `remote_uninstall_disabled` 与 `force_update_disabled`。禁用远程卸载的节点不下发，保留节点（`NODE_DISABLED`）。离线期间的本机改动在下次 `Hello` 后生效。
- 离线节点返回 `NODE_OFFLINE`。界面弹窗列出离线节点名，用户二选一“上线后卸载”（`wait`）或“立即删除节点数据”（`delete_now`），另有“取消”；选择后只带这些节点的 ID 再次提交。`wait`：节点保留在列表中并标记“待卸载”，该状态持久化，主控重启后保持；节点若已在线则立即按在线流程卸载。`delete_now`：立即删除节点数据，不卸载，即使节点已在线；节点端以后上线会作为新节点重新登记。
- 待卸载节点再次连上（UUID 匹配且使用其 `owner_id` 关联账号的节点连接密钥）：主控在 `Welcome` 之后，在删除互斥的串行段内确认节点仍存在且仍为待卸载，再下发 `Uninstall`，最多等 10 秒。不受协议升级“启动满 60 秒”的限制，不向其下发业务消息与 `UpdateAgent`。`Hello` 报告已禁用远程卸载时不下发，清除待卸载状态，在 `uninstall_error` 中记录 `NODE_DISABLED`，节点恢复正常。`accepted` 删除节点数据；`disabled` 清除待卸载状态并记录原因，节点恢复正常；`failed` 与超时保持待卸载并记录原因，下次连接再下发。与 `owner_id` 不匹配的账号密钥按 `owner_mismatch` 拒绝，待卸载保持。节点接入处于封禁期时，待卸载保持到可以连接。想放弃等待时，对该节点再次删除：不勾选卸载，或选“立即删除节点数据”；若正在下发，则返回 `CONFLICT`。
- `accepted` 之后卸载进程若失败，节点端服务按正常状态连接；主控已删除数据时作为新节点登记。
- `accepted` 丢失，或主控在删除数据前重启：节点保留在列表中（可能显示离线），主控不自动判断是否已卸载，由用户再次删除。
- `uninstall_error` 只在下列情况写入（格式见 §8.2 错误记录）：实际发出 `Uninstall` 后超过 10 秒无回应（`NODE_TIMEOUT`）；节点回报 `failed`（`UPSTREAM_FAILED`）或 `disabled`（`NODE_DISABLED`），节点原文作 `detail`；待卸载节点重连且 `Hello` 报告已禁用远程卸载（`NODE_DISABLED`，不下发）。`NODE_OFFLINE`、`CONFLICT` 与其他下发前判定的错误不写入。发起新的实际下发或收到 `accepted` 时清除。卸载失败的在线节点不自动重试；待卸载节点在下次连接时再下发；其他情况由用户再次删除。
- 删除节点数据时（不论是否卸载），关闭该节点的终端、文件与内网穿透会话及数据连接，引用该节点的内网穿透规则置为停用（§14）。
- 节点已禁用远程卸载的：批次结果中列出该节点名并提示“此节点已禁用远程卸载”，只能取消勾选后删除数据，或上机手动卸载；与在线、离线无关。批量删除时其他节点照常处理。

## 10. 公开数据分发与会话

- 快照生成、缓存、压缩、公开与私有隔离、心跳按 [data-delivery.md](data-delivery.md) §2。公开快照用独立数据类型构造。
- meta 内容变化时生成新版本，保留最近 5 版。
- 会话、CSRF、令牌、错误格式、限速与封禁按 [api.md](api.md) §1。
- 内嵌网页：带哈希文件返回 `immutable`，`index.html` 返回 `no-cache`；页面路径回落到 `index.html`。

## 11. 监测调度与地区

- 主控按每个监测服务的间隔向覆盖范围内的在线节点下发 `ProbeTask`；同一服务的下发在间隔内均匀错开。离线节点与版本不一致的节点不下发。发送队列暂满时，同一个待发任务延后 1 秒重试，期间不生成监测结果；成功下发后按正常间隔安排下一次任务。
- TCPing 的生效尺寸在下发时解析（[architecture.md](architecture.md) §4）。
- 节点每回一条结果计入该节点该服务的缓冲，满 `avg_ping_count` 条写一条记录，时间取最后一条的接收时间。缓冲只在内存。
- 地区查询按 [architecture.md](architecture.md) §4.5。地区名称与代码数据取自 `cldr-localenames-full`，构建时打入主控。

## 12. 流量记录

核心流量记录供总流量与周期流量警报使用：按节点上报的累计计数器换算增量（节点重启或计数回退时以本次累计值为增量，首次出现只记基线），在内存累加，每小时整点与正常停机时写入，记录与基线同一事务；两次写入之间库中的基线不更新。启动时间未变而只有一个方向回退时，只有该方向取本次累计值。记录的 `ts` 为增量所属小时的起点（按主控接收时间）；整点后的首次刷盘写出内存中的全部增量，同一节点同一小时的记录累加。某节点某小时任一方向的合计超过 INTEGER 上限只可能来自异常上报：使合计超限的增量两个方向都不计入并记错误日志（含节点 ID），基线照常前进；与库中已有记录相加超限时保留原记录、丢弃本次增量并记错误日志。单个节点的数据不得使整批刷盘失败。流量与到期模块独立维护自己的记录（[extensions.md](extensions.md) §2.2）。

## 13. 通知、警报与任务

### 13.1 通知发送

出站请求超时 10 秒，响应最多读取 1 MiB，不跟随重定向，非 2xx 视为失败，不重试。错误只包含状态码或错误类别，不回显响应正文、请求头或凭据。变量、正文与语言见 [api.md](api.md) §6.3。

通知发送与上行处理、警报采样解耦：内存队列容量 256，同时发送最多 8 条，保存前的测试消息与队列投递共用该上限，均响应停机取消。变量展开及编码后的 URL、请求头与请求体合计最多 8MiB，构建过程中检查预算，超出不发送且不截断；保存测试失败仍返回502并保留原记录。队列满时丢弃并记 WARN，不阻塞调用方；空通知组不发送。发送时校验通知组及组内通知仍存在。

### 13.2 警报判定

采样与判定：

- 主控启动 10 秒后开始，每 3 秒对启用中的每条规则按覆盖范围内的节点采样一次。`duration` 是参与判定的最近采样次数（1 次约 3 秒）。每个节点保留的采样数为该警报各条件中最大的 `duration`。
- `min`、`max` 为 0 表示不限；超过 `max` 或低于 `min`（严格比较）记该次采样不通过。
- 普通指标：最近 `duration` 次采样中不通过的占比超过 70% 时，该条件不通过。采样数不足 `duration` 时视为通过。
- 重启暖机期间，已持久化为异常的规则在非周期条件采样数不足时保留原异常与静默状态，满窗后再判定；新规则仍按正常处理。编辑、禁用或修改覆盖范围继续清除原状态。
- `offline`：以 M01 的在线判定逐次采样，最近 `duration` 次全部离线时该条件不通过。
- 周期流量类型：只看最新一次采样。用量 = `cycle_start`、`cycle_interval`、`cycle_unit` 划分的当前周期内，核心流量记录之和加尚未写入的增量。
- 周期按 cycle_start 的 RFC3339 固定偏移和原始锚点计算；hour/day/week 是固定时长，month/year 取目标日历日期，超出月末时夹至月末，后续周期仍从原锚点计算；起点之前按通过处理。用量按既有小时桶 ts 落在当前周期区间汇总，不估算桶内比例；库中记录与未写增量在同一写队列的串行时点取数，避免刷盘重计。
- 一条警报内的**全部条件都不通过**才进入异常状态；任一条件通过即为正常。
- 当前离线节点的非 `offline` 条件在最终判定中直接通过，优先于重启暖机时的异常状态保留；本次仍记通过样本。`offline` 条件继续按连续离线采样数判断。未上报的可选指标该次采样按通过处理。规则在每次判定时与管理员当前可操作节点取交集。

状态变化与通知：

- 进入异常状态时发送通知并执行告警任务。`always` 模式在异常持续期间重复发送通知；`once` 模式只在进入异常时发送。告警任务在两种模式下都只在进入异常状态时执行一次。
- 由异常恢复正常时发送恢复通知并执行恢复任务，两种模式相同。启动后首次判定即正常时不发送。
- 同一警报对同一节点的同类通知有静默期：首次发出后静默 15 分钟，之后每发一次时长翻倍，最长 24 小时；静默期内的通知丢弃，不排队。恢复时解除异常通知的静默，进入异常时解除恢复通知的静默。

### 13.3 监测通知（M11）

- 可用率按该服务最近 30 条结果（不分节点，只存内存，主控重启后重新累积）计算，状态分为正常（> 95%）、可用率低（> 80%）与故障（其余）。状态变化且开启失败通知时发送通知；开启触发任务时，转为异常执行告警任务，恢复正常执行恢复任务。
- 开启延迟通知时，对每条写入的监测记录（单节点 `avg_ping_count` 条结果的平均值）判断：高于最大延迟或低于最小延迟（值为 0 表示不限）时通知，静默期同 §13.2。
- 证书通知在开启失败通知时生效：取得的任何证书在到期前 7 天内可触发到期提醒；证书颁发者与到期时间同时变化时通知，内容含新旧颁发者与到期时间。`Certificate.verified` 为真才参与变化比较，字段缺省视为未校验；按（服务、节点）在内存保存上一份校验通过的证书，重启后重新累积。两类通知的静默期同 §13.2。
- 状态变化触发任务时，“告警节点”为引起状态变化的那条结果所属节点；执行时仍按管理员当前可操作节点取交集。
- 每条已匹配的原始结果均在写事务内确认当前服务、目标与覆盖，提交后才参与可用率计算；不改变平均延迟或最新证书的存储规则。初始状态按正常处理，第一条失败可以进入异常；正常与异常之间的转换各触发一次任务，可用率低与故障互转只发送状态通知。
- 延迟高于上限、低于下限及证书到期、证书变化按（服务、节点、类别）独立静默。延迟回到正常范围时解除高低延迟静默；证书距离到期超过7天时解除到期静默。证书变化静默不阻止更新校验通过的比较基线。服务或节点删除时清理对应内存，服务类型或目标改变时重新累积其可用率与证书基线。

### 13.4 计划任务

按主控本机时区的六段 Cron（秒、分、时、日、月、周，不接受年字段）调度。手动执行、定时执行与触发执行向覆盖范围内节点下发 `RunTask`；`alert_node` 只发给触发警报或监测的节点，手动执行此类任务返回 409。实际下发范围在执行时与管理员当前可操作节点取交集。允许同一任务重叠执行。启动只调度当前时刻之后的下一次，不补跑停机期间；表达式不变时编辑其他字段保留下一触发点，表达式变化后立即重算；运行中跨过多个到期点只执行一次，不积压补执行。

`run_id` 非零且不超过 2^63−1，主控按该 ID 保存目标节点及下发时刻，只接受目标节点结果。下发时离线、协议不一致，或等待期间连接断开，立即记失败；否则从下发起 7260 秒无结果记失败。节点命令最长运行 7200 秒。结果更新 `last_run_at` 为该次下发时刻、`last_success` 为结果；多节点后返回的结果覆盖前一个。失败通知包含按 UTF-8 宽松解码的输出与错误，开启成功通知时成功也发送；输出不入库、不写日志。停机时结束调度与待回结果等待。run_id水位以内部settings键`_task_run_id`持久化并在写事务分配，不属于用户配置或设置API字段。P5任务结果按节点、原控制连接与run_id匹配一次性等待通道，结果接收时记录完成顺序，异步写入仍以最后返回者为准。

### 13.5 IP 变更通知与动态域名

- IP 变更通知：节点公网地址与上次记录不同时按覆盖范围发送；首次上报、某地址族此前无记录时不通知，同次上报的两地址族变化合并一条。隐藏时 IPv4 为 `a.b.*.*`，IPv6 展开八组保留前四组、后四组为 `*`；`show_full_ip` 仅影响正文，通知变量仍取原地址。
- 公网IP广播消费者滞后时记录WARN和已丢失事件数，继续处理后续事件，不猜造缺失的中间变化。通知模板上下文保留该事件的新地址原值。 正文只列本次实际变化且此前有值的地址族，按IPv4、IPv6顺序空格连接；地址消失时新值显示“-”，新出现的地址族仍不通知。
- DDNS：开启了节点级 DDNS 的节点公网 IPv4 或 IPv6 变化时更新。先更新 A 记录，全部 A 成功后才更新 AAAA；失败重试从失败项继续，保留本次已确认成功项，总尝试次数为 `max_retries`，不加延迟；游标不持久化，上游已执行但响应超时等未确认结果仍可能再次执行；Cloudflare 的 TTL 设60秒；腾讯云先调用 DescribeDomainPurview，读取“记录TTL最低”后使用 max(60, 最小TTL)，该字段无有效值时报告上游错误；HE 更新接口不能设置 TTL，使用提供方动态记录的300秒。节点的“覆盖 DDNS 域名”按配置 ID 替换该配置的域名列表。没有手动触发。
- 自定义公共 DNS 用于解析域名所在区域；每项接受 IP 或 IP:端口，IPv6 带端口用方括号，默认端口 53；留空使用系统解析器。
- Cloudflare 与腾讯云记录不存在时创建，存在时更新；HE 只更新预先创建并启用动态更新的 A/AAAA，使用该主机的动态更新密钥，缺失记录按失败处理。某地址族无地址时跳过该族。腾讯云两项凭据分别为 SecretId 与 SecretKey；Webhook 凭据只用于变量替换；dummy 不发请求并视为成功。
- 同一节点的DDNS更新串行，更新期间仅保留最新地址，跨节点最多8个工作；停止时取消在途请求。域名使用规范ASCII/Punycode，沿父域SOA发现区域且仅用当前配置DNS。提供商分页更新全部同名同类型记录，只改地址/TTL并保留其他属性；缺失时Cloudflare创建DNS-only，DNSPod创建默认线路。失败只记脱敏错误，不记录凭据。

## 14. 内网穿透、终端与文件转发

- 请求 `Host` 命中已启用的绑定域名时按内网穿透处理。域名仅接受无协议、端口、路径的主机名，拒绝 IP 字面量与 localhost；比较时忽略端口、大小写和末尾点。系统设置“保留 Host”、节点对接地址主机、OAuth2 回调域名主机永远进入面板，即使规则建立后才变更这些设置。创建时也拒绝当前请求 Host（API50）；未匹配或停用规则的请求进入面板。
- 分派在解析访客 IP、封禁检查之后、面板路由之前。主控在节点数据连接适配的字节流上用 hyper HTTP/1.1 客户端转发，保留方法、路径、查询与请求头（含 Host），不追加 X-Forwarded-*；每请求一条 OpenStream，不复用，双向请求体与响应体均流式。101 升级后双向拷贝。穿透不套用面板请求体上限、压缩和缓存头改写。
- 节点离线、协议不一致、禁用、StreamError 或本地连接失败返回 502；30 秒内数据连接未建立返回 504。响应正文不含内部细节。一端中断、规则停用或删除时回收对应另一端连接。
- 主控为每个转发会话发送 `OpenStream`，令牌 30 秒过期（api.md §10.4）。内网穿透等待节点数据连接最多 30 秒；终端与文件会话接口等待 10 秒（api.md §1.9），节点数据连接建立后浏览器须在 30 秒内连接。
- 终端、文件与内网穿透只做字节转发，不落盘，不记录内容。管理员会话失效时关闭其连接。
- 删除节点数据时关闭该节点的终端、文件与内网穿透会话及数据连接，引用该节点的内网穿透规则置为停用（§9.1）。

规则的local_address按DNS/IPv4/[IPv6]加1–65535端口校验，不预解析DNS；name非空，新建enabled默认true。更改节点、目标地址、绑定域名或停用规则时，提交后关闭旧隧道，仅修改名称不打断。每个请求在同一数据库读快照中匹配规则与当前保留Host；规则写入在同事务检查域名冲突、节点存在及令牌范围。

## 15. 主题包与扩展

- 主题安装在 `<data_dir>/themes/<id>/<revision>/`。内置默认主题随网页内嵌，其导出包由网页构建生成并嵌入主控。
- 导入校验、覆盖与导出按 [themes.md](themes.md) §2；安全要求见 §4。
- 当前主题的 `requires` 与 `optional` 决定扩展公开与认证数据接口是否开放（[extensions.md](extensions.md) §1）。

## 16. 非功能需求

- 流量、性能与资源：data-delivery.md §4、architecture.md §5 与 §7。
- 安全：architecture.md §6、data-delivery.md §2.6。
- 平台：主控支持 Linux `x86_64` 与 `aarch64`；节点端支持 Linux `x86_64` 与 `aarch64`，以及 Windows `x86_64`（Windows 10 与 Windows Server 2016 起）；macOS 不在范围内。
- 语言：简体中文与英文。
- 浏览器：近两个大版本的 Chrome、Edge、Firefox、Safari；移动端自 360 px 宽起可用。
- 时区：服务端存 UTC；流量周期、到期天数与卡片网络信息时间窗按北京时间（`Asia/Shanghai`）计算。

## 17. 与现网的有意差异

除下表外按现网还原。

| 项目 | 现网 | 本项目 | 原因 |
| --- | --- | --- | --- |
| 品牌与插画 | Nezha 标志、名称、页脚署名；概览区、后台页头与头像插画 | 去掉原品牌与全部插画，不放替代插画；头像处用简单图标，页脚用自有项目名 | 用户要求与原创要求 |
| 流量统计 | 借告警规则实现 | 由流量与到期功能块提供 | 解耦 |
| 流量进度条 | 填充已用百分比，月流量数字为已用百分比 | 填充剩余百分比，月流量数字为剩余百分比（ui.md §3.3） | 用户要求的样式变更 |
| 节点配置关联 | 节点配置写死在脚本内，部分按名称匹配 | 按节点 ID 关联 | 改名不丢配置 |
| 浏览器数据分发 | WebSocket 推送 | 可缓存文件轮询，在线人数用在线心跳统计 | 解决带宽占满 |
| 节点卡片在线状态 | 国旗左侧的在线状态圆点 | 名称区下方的圆角长条，仅默认主题的列表卡片（ui.md §3.3） | 用户要求的样式变更 |
| 语言 | 另有繁体中文、俄语、西班牙语、德语、泰米尔语 | 仅简体中文与英文 | 用户要求 |
| 到期信息分隔 | 到期日期与剩余天数之间为间隔号“·” | 为纯装饰的竖向分割线，不参与框选与复制（ui.md §3.3） | 用户要求的样式变更 |
| 默认延迟分界 | 香港档绿色 ≤ 50 ms；亚洲近距离档绿色 ≤ 90 ms、橙色 ≤ 130 ms；其他档绿色 ≤ 180 ms、黄色 ≤ 230 ms | 香港档绿色 ≤ 55 ms；亚洲近距离档绿色 ≤ 90 ms、橙色 ≤ 130 ms（与现网相同）；其他档绿色 ≤ 175 ms、黄色 ≤ 220 ms（出厂默认，可在默认主题设置中调整，themes.md §1） | 用户要求（香港档与其他档）；亚洲近距离档无差异 |
| 网络数据颜色与阈值 | 档位与分界固定 | 默认主题设置中可增删档位与分级，出厂值见 themes.md §1 | 用户要求的功能 |
| 大包 TCPing | 现网节点端补丁对 IPv4 TCPing 固定发送大包 | 每个 TCPing 监测点可选大包或小包；大包可单独设尺寸（整个 IP 包长度 40–1400 字节，出厂 1200，[dev-agent.md](dev-agent.md) §5）；Windows 节点不支持大包时按小包执行并标注 | 用户要求的功能 |
| 节点地区 | 按公网 IP 归属判定 | 新增节点或公网 IP 变化时向 NextTrace 查询并保存在主控；后台可手动指定（指定值优先，清空后恢复按 IP 判定）与刷新 IP 数据（N04） | 用户要求的功能 |
| 节点端平台 | 现网节点端为 Linux | 节点端增加 Windows `x86_64`；远程终端依赖 ConPTY（N11） | 用户要求的功能 |
| 安装命令 | 现网提供 Linux、macOS、Windows 三项 | Linux、Windows 两项（ui.md §4.2） | 用户要求 |
| 网络监测历史保留 | 关系库路径不按时间删除 | 保留 30 天，超期自动删除（§6） | 用户要求 |
| 节点命令输出 | 不限制 | 最多保留 1 MiB，超出部分丢弃并标注（N10） | 用户确认的资源上限 |
| 节点重连 | 固定间隔 | 1 秒起逐次翻倍，最长 30 秒（N05） | 用户确认 |
| 节点协议升级 | 没有按协议版本下发更新 | 协议版本不一致时主控下发更新，基础通道格式固定（M23） | 用户要求的功能 |
| 节点删除 | 删除节点只删面板记录 | 删除时可选同时卸载节点端；离线节点可选择上线后卸载或立即只删数据；节点本机可禁用远程卸载（M24、N17） | 用户要求的功能 |
| 终端与文件权限 | 节点按账号归属使用终端与文件管理 | 本项目仅管理员可用，MCP 的同类工具同样限管理员 | 用户确认 |
| 现网已知缺陷 | 见 §18 | 修复 | 缺陷 |

## 18. 现网已知缺陷

复刻时修复，不按现网还原。

### 18.1 对游客隐藏的节点，登录后卡片网络信息为空

| 项目 | 内容 |
| --- | --- |
| 现象（已复现） | 节点开启“对游客隐藏”后，管理员登录前台能看到该节点，但列表卡片的三网数据全部为“—”；同一卡片的流量与到期显示正常 |
| 原因 | 网络摘要脚本不带登录凭证调用面板接口，节点清单与历史都不含隐藏节点；生成的单一静态文件对所有人共用，缺少的正是隐藏节点。流量与到期由浏览器带凭证请求，所以正常 |

修复要求：

- 主控内为**所有**节点计算扩展数据；公开文件只含游客可见节点。
- 认证接口 `/api/v1/ext/netcard/summary` 与 `/api/v1/ext/traffic/summary` 返回管理员可查看的全部节点（含对游客隐藏的节点），响应为 `private, no-store`。
- 前端按登录状态选择数据源。
- 游客在任何情况下都取不到隐藏节点的数据。

任务与验收：[extensions.md](extensions.md) K06（卡片网络信息）、T09（流量与到期）。隐藏节点登录后有数据，游客公开文件不含它。

## 19. 测试与验收

- 各任务按 §4 表中的验收执行；扩展与分发任务按各自文档。
- 公开私有隔离按 [data-delivery.md](data-delivery.md) §2.6 的清单做自动化泄露测试。
- 每个接口覆盖权限边界：游客、管理员访问资源、管理员令牌权限不足；历史成员凭据或会话不得获得管理员权限。
- 迁移用升级前版本生成的数据库验证 `migrate --check` 与启动迁移。
- P1、P3 验收时测量并记录 [architecture.md](architecture.md) §7 的主控资源指标；D06 按参考规模压测并记录结果。
