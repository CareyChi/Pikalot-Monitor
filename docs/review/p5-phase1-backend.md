# P5 阶段一：共享层审查

日期：2026-12-02。

## 范围与基线

起点为本地 Git 基线 `9c870a251133803aecc286f5eea57146bc722b97`，终点为本次 P5 最终本地工作树，尚未提交。包含准备文档 T00–T02、主库迁移 T03、证书字段 T04、出站客户端 T05、令牌认证与权限 T06a/T06b、P5 设置 T08。T07 按实际单管理员基线不适用。下列共享文件仅核对 P5 新增或实际修改段及其直接调用关系。

本档案在全部实际审查及相关复验结束后，从唯一实时台账 `.claude/p5-review.md` 整理。问题编号、原始等级与发现时行号保留；后续行号可能随修复移动。每批先完成全部范围检查并汇总清单，再集中修复和完整复审。

## 文件清单

- `agent/Cargo.lock`
- `agent/Cargo.toml`
- `agent/crates/agent/src/probe.rs`
- `agent/crates/agent/src/probe/tests.rs`
- `agent/protocol/protocol.proto`
- `agent/protocol/src/lib.rs`
- `docs/api.md`
- `docs/architecture.md`
- `docs/data-delivery.md`
- `docs/dev-agent.md`
- `docs/dev-master.md`
- `docs/dev-web.md`
- `docs/ui.md`
- `master/Cargo.lock`
- `master/crates/core/Cargo.toml`
- `master/crates/core/migrations/V0004__p5_features.sql`
- `master/crates/core/src/api_token.rs`
- `master/crates/core/src/api_token/tests.rs`
- `master/crates/core/src/lib.rs`
- `master/crates/core/src/monitoring.rs`
- `master/crates/core/src/settings.rs`
- `master/crates/core/src/settings/p5.rs`
- `master/crates/core/src/settings/p5/tests.rs`
- `master/crates/core/src/storage/migrations.rs`
- `master/crates/core/src/storage/mod.rs`
- `master/crates/core/src/storage/p5_tests.rs`
- `master/crates/core/src/storage/tests.rs`
- `master/crates/server/Cargo.toml`
- `master/crates/server/src/main.rs`
- `master/crates/server/src/service.rs`
- `master/crates/server/src/service/account.rs`
- `master/crates/server/src/service/account/api_auth.rs`
- `master/crates/server/src/service/agent_tests.rs`
- `master/crates/server/src/service/api_tokens.rs`
- `master/crates/server/src/service/api_tokens/permissions.rs`
- `master/crates/server/src/service/api_tokens/tests.rs`
- `master/crates/server/src/service/connection_settings.rs`
- `master/crates/server/src/service/monitoring.rs`
- `master/crates/server/src/service/node_config.rs`
- `master/crates/server/src/service/node_removal.rs`
- `master/crates/server/src/service/node_upgrade.rs`
- `master/crates/server/src/service/outbound.rs`
- `master/crates/server/src/service/outbound/tests.rs`
- `master/crates/server/src/service/presence.rs`
- `master/crates/server/src/service/realtime.rs`
- `master/crates/server/src/service/relay.rs`
- `master/crates/server/src/service/relay/tests.rs`
- `master/crates/server/src/service/relay/tests/p5_tokens.rs`
- `master/crates/server/src/service/server_management.rs`
- `master/crates/server/src/service/snapshot.rs`
- `master/crates/server/src/service/system_settings.rs`
- `master/crates/server/src/service/system_settings/p5_tests.rs`
- `master/crates/server/src/service/theme.rs`
- `master/crates/server/src/service/theme/package.rs`
- `master/crates/server/src/service/theme/settings.rs`
- `master/crates/server/src/service/waf_management.rs`

## 各批完整审查与复审

| 审查批次 | 必须修复 | 建议修复 | 完整结论与复审 |
| --- | --- | --- | --- |
| 准备文档完整核对 | R001、R002、R009 | — | 原 R001 的成员恢复前提与已完成单管理员代码冲突，D015/R002 撤销该前提；保留原判定及有效的令牌默认拒绝修订。删除不跟随链接语义补齐，未改变 P1–P4 状态。 |
| 文档整组复审 | R015、R017 | R016 | 提供商 TTL 按真实接口能力区分，上传缺长 411 错误码及独立历史迁移目录补齐；全量文档差异再次复审通过。 |
| T03 迁移完整独立审查 | 0 | R010 | 11 张表、约束、索引与删除行为无实现问题；补真实 V3→V4 CLI 迁移验收，升级后 check 空输出，复审通过。 |
| T04/T05 独立全范围审查 | R003–R006、R011 | R012–R014 | 按全部清单一次修复协议构造、依赖锁、TLS 验证、HTTP CA 加载及出站测试；未参与实现者整组复审通过。 |
| T06a/T06b 难点审查 | 0 | 0 | 令牌模型、全部路由权限矩阵、公开边界与长连接撤销分别独立核对，范围及证据见对应难点档案。 |
| T08 独立全范围审查 | R018–R020 | — | 隔离无效认证夹具；完整对象必填键与旧新覆盖在同一写事务校验；整组复审和定向测试通过。 |
| R01 共享层交叉审查 | 0 | 0 | 逐项核对迁移、可忽略协议字段、出站限制、默认拒绝、节点范围、撤销与设置写事务的真实接线，无新增问题。 |

## 必须修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R001 | T02 | 必须修复 | docs/api.md:237、365–393、567–573、750、960；docs/dev-master.md:388、553 | 单管理员旧规则仍残留于登录错误、快照/历史权限、安装密钥、任务覆盖与令牌表，成员按文档调用会被误拒绝，扩展令牌允许列表与默认拒绝冲突 | 原先拟统一成员权限，但D015证实此诊断的成员前提错误；历史记录保留，按R002撤销成员恢复并统一为已完成的管理员契约；扩展接口令牌默认拒绝的有效修订保留。文档集中修正后，经T02整组独立复审及T27实际差异核对完整通过 | 已修复 | 已通过 |
| P5-R002 | T02、T27 | 必须修复 | docs/api.md:50–57、880–893；docs/dev-master.md:45–103；web/src/shared/session.ts:11、141；web/src/shared/router.ts:13、24、66；web/src/admin/routes.ts:28、100–150；navigation.ts:47–80 | 本轮恢复成员及用户管理会逆转0f967a0/9c870a2已完成的单管理员认证、会话和路由，旧netcard断言也被无必要地破坏 | 按D015仅撤销本轮成员差异，保留P5导航/令牌；恢复原会话、守卫、既有路由与文档，移除API51/M16/A15，不改netcard测试 | 已修复 | 已通过 |
| P5-R003 | T04 | 必须修复 | master/crates/server/src/service/agent_tests.rs:604–608 | 新增协议字段后现有Certificate字面构造缺verified，主控测试目标编译失败 | 只补verified: Some(true)，保持既有用例语义，通过P5测试目标编译验证 | 已修复 | 已通过 |
| P5-R004 | T04 | 必须修复 | agent/Cargo.toml:50；agent/Cargo.lock:1103–1125 | manifest新增rcgen而锁文件没有，--locked定向测试无法运行 | 正常解析并保存锁文件，核对依赖后执行锁定版本的T04/协议测试 | 已修复 | 已通过 |
| P5-R005 | T04 | 必须修复 | agent/crates/agent/src/probe.rs:222–248 | 证书链通过但握手签名失败时仍留verified=true，T13会把未证明私钥持有的证书当已校验 | 证书及握手签名均通过才置真，签名失败保持假；加入失败签名与HTTP503的定向验证 | 已修复 | 已通过 |
| P5-R006 | T04 | 必须修复 | agent/crates/agent/src/probe.rs:125–127、172–173 | 普通HTTP也预先加载系统CA，系统证书库不可用时HTTP探测在请求前失败，构成本轮回归 | 仅HTTPS构造平台验证器，测试注入保持惰性；验证HTTP不依赖TLS验证器 | 已修复 | 已通过 |
| P5-R009 | T02、T19 | 必须修复 | docs/dev-agent.md:251 | 新增delete后仍总称符号链接跟随，可能被实现为删除目标或递归进入目录，单项删除语义不明确 | 明确delete删除链接本身，不跟随、不递归；保留原list/download/upload行为 | 已修复 | 已通过 |
| P5-R011 | T05 | 必须修复 | master/crates/server/src/service/outbound/tests.rs:32、85–88、166、207 | 定向rustfmt --check退出1，4处新增测试格式不符合门槛 | 集中格式化新增测试，保持断言 | 已修复 | 已通过 |
| P5-R015 | T02、T15–T17 | 必须修复 | docs/dev-master.md:468；docs/api.md:834–838 | 所有提供商统一TTL60无法由HE更新接口实现，且腾讯免费套餐最小600；按文档实现会错误宣称TTL或导致真实合法配置更新失败 | 核对官方能力后统一记录分提供商TTL决定并修订两份契约，不新增设置 | 已修复 | 已通过 |
| P5-R017 | T02、T25 | 必须修复 | docs/dev-master.md:190 | D019已把历史迁移改独立目录，但访问方式段仍保留migrations/history旧路径，按其接入会触发主库递归收集冲突 | 同步该处为master/crates/core/history-migrations；复核文档不再含旧路径 | 已修复 | 已通过 |
| P5-R018 | T08 | 必须修复 | master/crates/server/src/service/system_settings/p5_tests.rs:119–143 | 同一固定时钟/IP的无效Bearer触发旧WAF，后续预期401及成功更新断言未运行，首轮HTTP2项仅1通过 | 每个无效认证场景独立夹具/IP，保持旧WAF及401断言，集中修后重跑受影响用例 | 已修复 | 已通过 |
| P5-R019 | T08 | 必须修复 | master/crates/core/src/settings/p5.rs:29、157 | PATCH IP通知对象省略notification_group_id仍被serde Option接受，违反完整对象契约且GET缺键 | 明确要求键存在但允许null，补单字段缺失的原子回滚测试 | 已修复 | 已通过 |
| P5-R020 | T08 | 必须修复 | master/crates/server/src/service/system_settings.rs:52、86；core/src/settings/p5.rs:164–170 | admin:*且限节点[1]的令牌仍可将IP通知指向节点2或全局排除式覆盖，越过节点范围 | NodeAccess传入同一设置写事务；修改IP通知时新旧覆盖都须显式include且在子集内，范围外403并整体回滚；补HTTP验证 | 已修复 | 已通过 |

## 建议修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R010 | T03 | 建议修复 | .claude/p5-plan.md:185；.claude/p5-evidence/t03.md:12 | 库级迁移已验证，真实CLI待迁移路径及迁移后空输出尚未验证 | 虚构V3数据库运行migrate --check、migrate、再次check并保存输出；完成前保持待验证 | 已修复 | 已通过 |
| P5-R012 | T05 | 建议修复 | master/crates/server/src/service/outbound/tests.rs:128–153 | 总期限测试只断言Timeout，外层deadline被删时仍可能等请求60秒后误通过 | 用2秒宽裕外层等待验证100ms测试deadline，非性能测量 | 已修复 | 已通过 |
| P5-R013 | T05 | 建议修复 | master/crates/server/src/service/outbound.rs:72–78；outbound/tests.rs | 测试客户端会读取环境代理，回环请求可能被送到代理而无法抵达模拟服务；未确认当前环境有代理 | 定向测试进程设NO_PROXY=*与no_proxy=*，不改变产品代理行为 | 已修复 | 已通过 |
| P5-R014 | T05 | 建议修复 | master/crates/server/src/service/outbound.rs:77 | 采用文档已更名的danger_accept_invalid_certs；行为相同，非已证实编译错误 | 改用tls_danger_accept_invalid_certs | 已修复 | 已通过 |
| P5-R016 | T02、T24 | 建议修复 | docs/api.md:1044、§1.5 | 上传缺Content-Length规定411但统一错误码表未定义对应code，返回契约不完整 | 补LENGTH_REQUIRED稳定错误码与411映射，后续票据接口据此实现 | 已修复 | 已通过 |

## 实际验证与结论

T03 库级定向 21 项通过，真实 CLI 升级/check 已完成；T04 Windows 10 项、T05 6 项、T06a 11 项、T06b 10 项、T08 7 个唯一用例通过。令牌查询 EXPLAIN 使用 token_hash 唯一索引与用户主键，均 SEARCH 且无 SCAN。T06b 的受影响原调用测试仅调整认证包装并保留原断言，没有重跑前批专项。

证据：`.claude/p5-evidence/t03.md` 至 `t08.md`（T06 分 a/b），以及 [T06a](p5-t06a.md)、[T06b](p5-t06b.md)。最终全仓格式、Clippy、网页 lint/类型检查和构建均通过，详见 `.claude/p5-evidence/v01.md`。

本档案涉及 13 条必须修复、5 条建议修复，均已处理并复审通过，未解决必须修复项为 0。跨阶段引用同一编号不重复计数；全局去重数量见 [P5 审查总表](p5-summary.md)。Linux 与其他目标没有实际执行，不计为跨平台通过。
