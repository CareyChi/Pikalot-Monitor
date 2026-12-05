# 未完成事项

本文件列出已规划但尚未完成的工作。完成一项即从本文件删除，并按对应开发文档更新任务状态。

## 1. 去掉资源归属与成员角色

用户将另行规划移除范围后执行，执行前不改本节内容。

- 代码现状：节点、监测服务、通知方式、通知组、计划任务、告警规则仍带 `owner_id`；`users` 仍有 `role` 列，取值 `admin`、`member`；节点接入仍按所属账号的连接密钥校验，并可能以 `owner_mismatch` 拒绝；`PROBE_COVERAGE` 与卡片网络信息的覆盖查询仍带归属条件；登录、个人信息与 MCP `meta.whoami` 仍返回 `role`，API23 与 MCP `server.get` 仍返回 `owner`。
- 目标：系统只有一个管理员；上述资源不记录归属；节点只认管理员账号的连接密钥，不一致按认证失败拒绝；`REJECT_REASON_OWNER_MISMATCH = 2` 改为保留编号；`server_count` 统计全部节点。
- 网页随之去掉对 `role` 的读取。
- 执行时同步修改 [api.md](api.md) §1.2、API13、API23、MCP `meta.whoami` 与 `server.get`、`RejectReason`，[dev-master.md](dev-master.md) §2、§8.2、§9，[architecture.md](architecture.md) 节点登记一句，[dev-web.md](dev-web.md) 后台路由一句。
- 现网核实（2026-12-06，只读）：只有 1 个管理员账号；21 个节点与 21 条监测服务全部归属它；通知、任务、告警、DDNS、内网穿透均为 0 行。

## 2. 数据库统一迁移

依赖第 1 项，与其同批执行。新增一个迁移，一次完成：

- 删除表 `ddns_profiles`、`nat_rules`（代码已不读写）。
- `nodes` 删除列：`owner_id`、`enable_ddns`、`ddns_profile_ids`、`ddns_domain_override`、`agent_version`、`protocol_version`、`supports_terminal`、`supports_large_packet`、`force_update_disabled`（后五列代码已不读写，展示改读主控内存）。保留 `ipv4`、`ipv6`、`use_ipv6_for_region`、`connected_address`、`connected_tls`、`remote_uninstall_disabled`，用途见 [dev-master.md](dev-master.md) §8.2 的标注。
- `services`、`notification_groups`、`notifications`、`tasks`、`alert_rules` 删除 `owner_id` 及其索引。
- `users` 删除非管理员账号与 `role` 列；`settings` 删除键 `ddns_dns_servers`。
- 要求：单个事务内完成，失败整体回滚；重建含外键的表时关闭外键，避免级联删除 `probe_records`、`transfer_*`、`node_geo`、`endpoint_*` 等关联数据；结束后 `PRAGMA foreign_key_check` 无结果、`integrity_check` 为 ok；迁移测试逐值核对保留列。
- 执行前确认主控升级流程在迁移前备份数据库文件。
- 完成后删除 [dev-master.md](dev-master.md) §8.1、§8.2 中标注“代码不再读写，待迁移删除”的表与列。

## 3. 审查与验收

- 本批改动（DDNS 与内网穿透移除、节点上报信息改读主控内存、节点端“查看当前配置”、服务器列表与后台宽度、主控更新区布局）未做阶段审查：后端与节点端按 [workflow.md](workflow.md) 的阶段后端审查，网页按阶段前端审查。
- 功能联调与界面验收：服务器列表 IP 列（截断、0.5 秒悬停浮层、点击复制）、新列顺序、后台内容宽度与前台对齐、主控更新区首行并排，按 [ui.md](ui.md) §6 截图；节点端“查看当前配置”在 Linux 与 Windows 的实机输出；主控重启后服务器列表各列显示横杠、节点重连后恢复。
- 系统设置“GitHub 镜像优先级（仅中国大陆出口）”中“口”字显示为方框：文案码点正常，网页只内置 Inter 字体，中文由系统字体回退，原因待在浏览器中定位。

## 4. 待核对的文档差异

- [ui.md](ui.md) 节点配置开关为 8 项，[dev-agent.md](dev-agent.md) N13 为 9 项，差别在是否含“禁用自动更新”；按界面实际开关统一。
- API23 的实现是否另返回 `protocol_version`、`use_ipv6_for_region`：核对后补入 [api.md](api.md) 或从响应中去掉。
- [dev-master.md](dev-master.md) 写“版本不一致的节点不下发”监测任务，下发代码未按协议版本过滤；核对后统一。
- Windows 与 Linux 管理脚本显示配置时的打码规则不同（Linux 对含 `secret`、`password`、`token` 的键打码，Windows 只对 `secret`）；Windows 重写配置时丢弃未知键，Linux 保留。

## 5. 监测结果写入冲突

现网 2026-12-06 把监测服务改为跟随系统默认（2 秒）后，主控日志出现一次 `probe_records` 主键冲突（`UNIQUE constraint failed: probe_records.node_id, probe_records.ts, probe_records.service_id`），之后未复现。需检查监测调度在配置变更重排时是否会对同一节点、同一服务在同一时间戳重复写入结果，并确定处理方式。
