# P5 阶段三：穿透与外部接入审查

日期：2026-12-02。

## 范围与基线

起点为本地 Git 基线 `9c870a251133803aecc286f5eea57146bc722b97`，终点为本次 P5 最终本地工作树，尚未提交。覆盖 T18–T24：节点 NAT、MCP 单文件删除、穿透规则与节点删除联动、HTTP/WS 分派、OAuth、MCP 节点/文件工具及票据。下列共享文件仅核对 P5 新增或实际修改段及其直接调用关系。

审查独立性：T23 原实现由主会话负责，T24 原实现由开发代理负责；原实现冻结后，由未参与两项实现的另一代理完成联合初审。R039/R040 随后由该初审者集中修复，主会话对这批修复 diff 和回归另行独立复审。

本档案在全部实际审查及相关复验结束后，从唯一实时台账 `.claude/p5-review.md` 整理。问题编号、原始等级与发现时行号保留；后续行号可能随修复移动。每批先完成全部范围检查并汇总清单，再集中修复和完整复审。

## 文件清单

- `agent/crates/agent/src/control.rs`
- `agent/crates/agent/src/control_tests.rs`
- `agent/crates/agent/src/data_stream.rs`
- `agent/crates/agent/src/file_management.rs`
- `agent/crates/agent/src/file_management/delete_tests.rs`
- `agent/crates/agent/src/lib.rs`
- `agent/crates/agent/src/nat.rs`
- `agent/crates/agent/src/nat/control_tests.rs`
- `master/crates/core/src/account.rs`
- `master/crates/core/src/account/oauth_tests.rs`
- `master/crates/core/src/lib.rs`
- `master/crates/core/src/mcp_audit.rs`
- `master/crates/core/src/mcp_audit/tests.rs`
- `master/crates/core/src/nat.rs`
- `master/crates/core/src/nat/tests.rs`
- `master/crates/core/src/node.rs`
- `master/crates/core/src/node_management.rs`
- `master/crates/core/src/oauth.rs`
- `master/crates/core/src/oauth/tests.rs`
- `master/crates/core/src/waf.rs`
- `master/crates/server/src/main.rs`
- `master/crates/server/src/oauth_config_tests.rs`
- `master/crates/server/src/service.rs`
- `master/crates/server/src/service/account.rs`
- `master/crates/server/src/service/agent.rs`
- `master/crates/server/src/service/api_tokens.rs`
- `master/crates/server/src/service/http.rs`
- `master/crates/server/src/service/maintenance.rs`
- `master/crates/server/src/service/mcp.rs`
- `master/crates/server/src/service/mcp/fs.rs`
- `master/crates/server/src/service/mcp/logging.rs`
- `master/crates/server/src/service/mcp/logging/tests.rs`
- `master/crates/server/src/service/mcp/tests.rs`
- `master/crates/server/src/service/mcp/tests/admission.rs`
- `master/crates/server/src/service/mcp/tests/files.rs`
- `master/crates/server/src/service/mcp/tickets.rs`
- `master/crates/server/src/service/mcp/tools.rs`
- `master/crates/server/src/service/nat.rs`
- `master/crates/server/src/service/nat_proxy.rs`
- `master/crates/server/src/service/node_removal.rs`
- `master/crates/server/src/service/oauth.rs`
- `master/crates/server/src/service/oauth/config.rs`
- `master/crates/server/src/service/oauth/exchange.rs`
- `master/crates/server/src/service/oauth/state.rs`
- `master/crates/server/src/service/oauth/tests.rs`
- `master/crates/server/src/service/oauth/tests/concurrency.rs`
- `master/crates/server/src/service/oauth/tests/invariants.rs`
- `master/crates/server/src/service/oauth/tests/routes.rs`
- `master/crates/server/src/service/outbound.rs`
- `master/crates/server/src/service/relay.rs`
- `master/crates/server/src/service/relay/mcp.rs`
- `master/crates/server/src/service/relay/nat.rs`
- `master/crates/server/src/service/relay/tests.rs`
- `master/crates/server/src/service/relay/tests/p5_nat.rs`
- `master/crates/server/src/service/relay/tests/p5_nat/lifecycle.rs`
- `master/crates/server/src/service/system_settings.rs`
- `master/crates/server/src/service/task_channel.rs`
- `master/crates/server/src/service/task_channel/tests.rs`

## 各批完整审查与复审

| 审查批次 | 必须修复 | 建议修复 | 完整结论与复审 |
| --- | --- | --- | --- |
| T18/T19 完整独立 diff 审查 | 0 | 0 | NAT 连接/帧/背压/释放及删除不跟随最终链接、不递归、错误保留会话全部核对；T19 Windows 符号链接创建权限 1314，动态断言仍未验证。 |
| T20/T21 完整定向与独立审查 | R027 | 0 | 控制断线/替换按原代次只回收 NAT；单项生命周期修复后通过，包含全部 10 类关闭原因。独立全范围 diff 审查无新增。 |
| T22 OAuth 独立全审 | R037 | R038 | 两阶段共享 8 许可与点段名称拒绝集中修复；具名 AsyncHttpClient 明确 Send 边界，核心 5 项与 server/config 12 项通过，完整复审通过。 |
| T23/T24 两项难点独立全审 | R039、R040 | 0 | 请求体解析前检查开关及计限流；撤销事件丢项复核当前令牌，不误取消有效调用。票据/文件流/审计/生命周期全部核对。 |
| 联合服务端失败完整诊断 | R050、R051 | — | 仅修非法令牌数据库夹具、错误响应和关闭时序，保留生产取消与一次性票据契约；直接影响用例通过。 |
| R03 外部接入交叉审查 | 0 | 0 | 核挂载、认证扩展、NAT 分派、MCP 上传 body 例外及统一停机回收；仅审 P5 交叉接线，无新增问题。 |
| T39 全日志发现与集中修复 | R062、R063 | — | 真实 debug 载荷泄露后核完 SDK 全可达日志链；只过滤 rmcp 精确命名空间及桥接字段。宏问题修复后 3 项回归和真实 INFO/debug 全日志扫描通过。 |
| 最终 P5 格式接线复审 | R066 | — | 只调整 P5 行格式，完整 diff 核对无语义变更；整仓 fmt/Clippy/最终构建通过。 |

## 必须修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R009 | T02、T19 | 必须修复 | docs/dev-agent.md:251 | 新增delete后仍总称符号链接跟随，可能被实现为删除目标或递归进入目录，单项删除语义不明确 | 明确delete删除链接本身，不跟随、不递归；保留原list/download/upload行为 | 已修复 | 已通过 |
| P5-R027 | T21 | 必须修复 | master/crates/server/src/service/agent.rs:1433；master/crates/server/src/service/relay/nat.rs | NAT整组10项定向中控制连接断开后长响应未关闭，9项已通过；原P4控制注销不会主动关转发，NAT尚缺按控制代次回收 | 只添加NAT节点+原连接代次注销hook，覆盖当前注销和替换后旧连接注销，不改变旧终端/文件行为；追加替换场景并只重跑受影响生命周期用例 | 已修复 | 已通过 |
| P5-R037 | T22 | 必须修复 | master/crates/server/src/service/oauth.rs:39–44、217–245；oauth/state.rs:52–55；oauth/exchange.rs:33–56 | 未认证来源并发取得有效state并提交任意code时，state先被移除，每个回调独立请求慢提供方；等待首批失败前WAF尚未累计失败，出站连接与响应缓冲无并发边界 | OAuth实例共用8个立即获取的交换许可，覆盖token与userinfo全程；饱和立即按现有失败跳转清state且不记凭据失败，完成/异常/取消归还许可；补回环门闩验证 | 已修复 | 已通过 |
| P5-R039 | T23 | 必须修复 | master/crates/server/src/service/mcp.rs:396–417 | 每令牌限流在完整读体与JSON解析之后，合法令牌持续提交畸形JSON会提前返回且不计10次/秒和120次/分，绕过限流并重复消耗最多8MiB解析资源；关闭时也先读体 | 认证与Host/Origin通过后、读取请求体前执行开关及速率准入，未解析错误id为null；补畸形第11次429、窗口恢复及关闭时不读体回归 | 已修复 | 已通过 |
| P5-R040 | T23、T24 | 必须修复 | master/crates/server/src/service/mcp.rs:139–153 | 撤销广播积压超过256条无关令牌事件时，Lagged被当成当前令牌已吊销，取消仍有效令牌的慢调用，已执行命令可能丢失结果 | Lagged回到active_expiry真实状态重查，只有当前令牌撤销/过期、广播关闭才结束；补257条无关撤销不结束、随后真实撤销立即结束的确定性回归 | 已修复 | 已通过 |
| P5-R050 | T23 | 必须修复 | master/crates/server/src/service/mcp/tests.rs:260 | MCP旧成员拒绝用例向api_tokens插入不存在的created_at列，SQLite直接失败，尚未执行拒绝鉴权断言 | 用实际令牌创建接口生成合法32hex令牌并先验证ping200，再将其关联到直接插入的历史成员，严格验证401；既有迁移与认证不变 | 已修复 | 已通过 |
| P5-R051 | T24 | 必须修复 | master/crates/server/src/service/mcp/tests/files.rs:81 | 上传长度不符及双向中断用例的模拟节点读到ResetWithoutClosingHandshake导致测试失败，取消与传输释放尚未被完整验证 | 错误body即时到达可在排队upload刷出前合法取消；用oneshot门闩先确认真实upload操作再投递短/长/错误body，保留400/502、peer关闭、32槽回收及一次性票据断言，不接受任意WebSocket错误 | 已修复 | 已通过 |
| P5-R062 | T23、T24、T39 | 必须修复 | master/crates/server/src/service.rs:69–101；本轮master-debug-7.log:94、96；rmcp::service | 真实MCP server.exec在主控debug日志中由rmcp SDK打印完整arguments.command及结果output/structured_content，暴露命令输出，违反P5保密不变量；默认日志未命中 | 锁定SDK的INFO/WARN也含外部可控载荷，按D065只关闭rmcp根及::子目标全部事件/span；保留应用脱敏日志与审计、全局级别及旧WebSocket过滤；补过滤层和真实默认/debug命令/文件内容日志回归；五文件完整独立复审及R063修复复审通过；kokzEsap3IrtBm_dgaskWCBi实际3/3日志回归通过。zcq5fb0BHNdpRqhFMFw_SMbk续验10/10通过，原INFO四项来源与新debug实际命令/文件/错误均核验，两轮8份关闭日志×38标记及2个旧令牌摘要全扫描0命中，普通debug事件保留；主会话独立读取results/log-scan/listeners全部证据。 | 已修复 | 已通过 |
| P5-R063 | T23、T24 | 必须修复 | master/crates/server/src/service/mcp/logging/tests.rs:56、82、86、107 | 新增日志回归直接在tracing宏使用log.target点字段导致宏解析歧义，测试目标编译失败，无法验证桥接过滤及级别保持 | 完整编译和5文件独立复审均只发现这4处；统一使用本文件已采用的tracing::event!语法，保持log.target真实字段、级别及全部断言，再运行原3项用例；四行完整独立复审通过，kokzEsap3IrtBm_dgaskWCBi实际3/3通过，无忽略和warning，保留原始stdout/stderr。 | 已修复 | 已通过 |
| P5-R066 | T09、T10、T12、T21、T24、V01 | 必须修复 | master/crates/core/src/storage/cleanup.rs:51、110；master/crates/server/src/service/agent.rs:3、1431、1538；service/notify.rs:618 | 整仓cargo fmt检查发现三文件本批新增字段/接线/函数签名不符合rustfmt输出，格式门槛exit1 | 收齐本轮全部门槛诊断后只对这些P5差异按rustfmt结果格式化，不重排无关代码；复检主控格式并独立核对语义未变；主会话完整独立核对修前/修后四文件及Result调用方，确认格式之外仅R068已列等价表达；JG1rVls_iBTLe4SvvWmtLvnu主控整仓fmt复检exit0，0输出。 | 已修复 | 已通过 |

## 建议修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R016 | T02、T24 | 建议修复 | docs/api.md:1044、§1.5 | 上传缺Content-Length规定411但统一错误码表未定义对应code，返回契约不完整 | 补LENGTH_REQUIRED稳定错误码与411映射，后续票据接口据此实现 | 已修复 | 已通过 |
| P5-R038 | T22 | 建议修复 | master/crates/server/src/service/oauth/config.rs:60–62；web/src/admin/oauth.ts:7–8、47–48 | 提供方名精确为.或..仍被配置接受并列出，但浏览器会规范化对应URL点段，登录/绑定/解绑入口无法命中 | 采纳：拒绝精确.和..并补配置回归，保留正常含点名称 | 已修复 | 已通过 |

## 实际验证与结论

T18 Windows 4 项、T19 普通文件/目录与 Junction 3 项通过；T20/T21 共 16 个唯一用例通过。OAuth core 5 项、server/config 12 项，MCP server 23 项及日志新增 3 项均通过；实际命令和原始输出见 `.claude/p5-evidence/t18.md` 至 `t24.md`、联合 server 证据及 `t39.md`。

T39 的 HTTP 流式与 WS101、离线 502、停用回面板、API 权限/吊销、10 个 MCP 工具、一次性票据、缺长 411 保留票据、超过 8MiB 的真实流式上传、关闭/吊销取消及脱敏审计、OAuth 完整绑定/登录/解绑均通过。最终续验 10/10；旧 INFO 四项仅引用，两轮 8 份已关闭日志对 38 个字面/转义标记和 2 个旧令牌摘要扫描均无命中，普通 DEBUG 事件保留。

本档案涉及 10 条必须修复、2 条建议修复，均已处理并复审通过，未解决必须修复项为 0。跨阶段引用同一编号不重复计数；全局去重数量见 [P5 审查总表](p5-summary.md)。T19 开发状态仍为待验证；严格符号链接用例未跳过、未降断言、未改系统安全设置。Linux、真实第三方 OAuth/MCP 客户端和 CDN 路径未验证。
