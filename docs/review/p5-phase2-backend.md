# P5 阶段二：通知与自动化审查

日期：2026-12-02。

## 范围与基线

起点为本地 Git 基线 `9c870a251133803aecc286f5eea57146bc722b97`，终点为本次 P5 最终本地工作树，尚未提交。覆盖 T09–T17：通知/组、计划任务及节点命令、警报、监测通知、IP 通知和五类 DDNS 提供商。下列共享文件仅核对 P5 新增或实际修改段及其直接调用关系。

本档案在全部实际审查及相关复验结束后，从唯一实时台账 `.claude/p5-review.md` 整理。问题编号、原始等级与发现时行号保留；后续行号可能随修复移动。每批先完成全部范围检查并汇总清单，再集中修复和完整复审。

## 文件清单

- `agent/crates/agent/src/command.rs`
- `agent/crates/agent/src/command/control_tests.rs`
- `agent/crates/agent/src/command/linux.rs`
- `agent/crates/agent/src/command/tests.rs`
- `agent/crates/agent/src/command/windows.rs`
- `agent/crates/agent/src/control.rs`
- `agent/crates/agent/src/control_tests.rs`
- `agent/crates/agent/src/lib.rs`
- `master/crates/core/src/alert.rs`
- `master/crates/core/src/alert/tests.rs`
- `master/crates/core/src/ddns.rs`
- `master/crates/core/src/ddns/tests.rs`
- `master/crates/core/src/lib.rs`
- `master/crates/core/src/monitoring.rs`
- `master/crates/core/src/monitoring/p5_notify_tests.rs`
- `master/crates/core/src/node_management.rs`
- `master/crates/core/src/notification.rs`
- `master/crates/core/src/notification/tests.rs`
- `master/crates/core/src/storage/cleanup.rs`
- `master/crates/core/src/storage/cleanup/p5_tests.rs`
- `master/crates/core/src/task.rs`
- `master/crates/core/src/task/tests.rs`
- `master/crates/core/src/transfer.rs`
- `master/crates/server/src/main.rs`
- `master/crates/server/src/service.rs`
- `master/crates/server/src/service/agent.rs`
- `master/crates/server/src/service/alert_api.rs`
- `master/crates/server/src/service/alert_api/tests.rs`
- `master/crates/server/src/service/alert_engine.rs`
- `master/crates/server/src/service/alert_engine/tests.rs`
- `master/crates/server/src/service/ddns.rs`
- `master/crates/server/src/service/ddns/api.rs`
- `master/crates/server/src/service/ddns/cloudflare.rs`
- `master/crates/server/src/service/ddns/dns.rs`
- `master/crates/server/src/service/ddns/he.rs`
- `master/crates/server/src/service/ddns/tencentcloud.rs`
- `master/crates/server/src/service/ddns/tencentcloud/tests.rs`
- `master/crates/server/src/service/ddns/tests.rs`
- `master/crates/server/src/service/ddns/tests/api_tests.rs`
- `master/crates/server/src/service/ddns/tests/dns_tests.rs`
- `master/crates/server/src/service/ddns/webhook.rs`
- `master/crates/server/src/service/ip_notify.rs`
- `master/crates/server/src/service/ip_notify/tests.rs`
- `master/crates/server/src/service/maintenance.rs`
- `master/crates/server/src/service/monitor_notify.rs`
- `master/crates/server/src/service/monitor_notify/tests.rs`
- `master/crates/server/src/service/monitoring.rs`
- `master/crates/server/src/service/node_removal.rs`
- `master/crates/server/src/service/notification_api.rs`
- `master/crates/server/src/service/notification_api/tests.rs`
- `master/crates/server/src/service/notify.rs`
- `master/crates/server/src/service/notify/tests.rs`
- `master/crates/server/src/service/probe_scheduler.rs`
- `master/crates/server/src/service/probe_scheduler/p5_notify_tests.rs`
- `master/crates/server/src/service/server_management.rs`
- `master/crates/server/src/service/task_api.rs`
- `master/crates/server/src/service/task_channel.rs`
- `master/crates/server/src/service/task_channel/tests.rs`
- `master/crates/server/src/service/task_runner.rs`
- `master/crates/server/src/service/task_runner/tests.rs`
- `master/crates/server/src/service/traffic.rs`

## 各批完整审查与复审

| 审查批次 | 必须修复 | 建议修复 | 完整结论与复审 |
| --- | --- | --- | --- |
| T11 节点命令独立全审 | R021–R023 | — | 退出前检查、Linux 读管道取消与信号结果语义集中修复；代码独立复审通过，Windows 可执行 7 项通过，Linux 2 项未实际运行。 |
| T09 通知独立全审 | R024–R026 | — | 共享 8 个发送许可覆盖队列与保存测试；模板展开总预算 8MiB；停机取消慢保存测试。12 个受影响用例通过后整组复审关闭。 |
| T10 计划任务独立全审 | R028 | R043 | 新增实际通知用例补齐成功/失败/宽松 UTF-8 输出分支；修正不合法结果夹具及重复字段构造后通过，不修改生产结果契约。 |
| T12 警报独立全审 | R029、R030 | — | all/ignore 排除语义及离线时非 offline 直接通过修复；核心、前端与服务端直接用例全部通过。 |
| R02 监测/IP/DDNS 全范围审查 | R036 | 0 | T13/T14 无新问题；DDNS 旧密钥合并、构建校验和落库统一到写事务。提供商分页、签名、TTL 与字段保持已交叉核验。整组复审通过。 |
| 全部服务端定向失败诊断 | R048、R049 | — | 完整运行后统一定位为实时 Hub 夹具未更新与 DNS SOA owner 错误；只修模拟输入并增强断言，相关用例全部通过。 |
| V01 全部静态门槛后的集中修复 | R066、R068 | — | 三处 P5 格式及五处 Clippy 诊断统一处理；两组完整独立 diff 复审无新增，主控格式/Clippy 与 4 个 core、1 个 server 受影响用例通过。 |

## 必须修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R021 | T11 | 必须修复 | agent/crates/agent/src/command.rs:70–71、184–204；command/linux.rs:52–65 | Linux命令用setsid脱离原进程组且继承输出管道时，kill原组后两个阻塞读线程仍不返回，finish及节点退出可无限等待 | Linux输出读取与收尾改为可取消、有界；补脱离原组但持有管道的用例，测试显式回收临时后代 | 已修复 | 已通过 |
| P5-R022 | T11 | 必须修复 | agent/crates/agent/src/command.rs:74–78 | Linux shell被信号终止时code()为None但结果error_code也为None，违反协议并可能被主控丢弃 | 无退出码的异常终止回failed、错误信息且不含exit_code；补信号终止用例 | 已修复 | 已通过 |
| P5-R023 | T11 | 必须修复 | agent/crates/agent/src/command.rs:61–70 | RunTask入队但尚未首次调度时发生退出/卸载，execute先启动shell再检查已停止状态，可能执行副作用命令 | 启动前检查停止状态，以可注入start验证停止后不会启动进程 | 已修复 | 已通过 |
| P5-R024 | T09 | 必须修复 | master/crates/server/src/service/notify.rs:572、636 | 8 条队列投递占满时并发调用保存测试仍直接执行 deliver，可超过约定的总发送并发 8；现有门闩测试只覆盖队列路径 | 队列发送和保存测试共用 8 个发送许可，等待支持取消；补混合路径门闩测试 | 已修复 | 已通过 |
| P5-R025 | T09 | 必须修复 | master/crates/server/src/service/notify.rs:441–522 | 模板重复引用接近 1MiB 的命令输出时无展开上限，可把小模板扩成极大 String/JSON/Form，造成内存耗尽；输入与响应上限不能约束展开结果 | 按 D039 在替换和编码过程中累计预算，限制出站 URL/headers/body 合计8MiB，超限不发并返回脱敏错误；补多处重复及编码膨胀测试 | 已修复 | 已通过 |
| P5-R026 | T09 | 必须修复 | master/crates/server/src/service/notify.rs:636–659；master/crates/server/src/service.rs:346–360 | 保存测试请求只依赖出站10秒超时，不观察通知停止令牌；停机时慢测试可占满全局10秒关闭期限，触发强制退出 | 保存测试与队列请求均接停止取消，停止后不再发新请求；补阻塞上游在取消后及时结束且不保存的测试 | 已修复 | 已通过 |
| P5-R028 | T10 | 必须修复 | master/crates/server/src/service/task_runner/tests.rs；task_runner.rs:194–249 | 任务用例全部未配置通知组，未验证成功通知开关、失败通知及非法UTF-8输出的宽松解码，规划要求的任务通知分支没有联动断言 | 增加仅回环通知接收夹具，验证成功关闭/开启、失败输出与错误、非法UTF-8和输出不入库，保持既有18项断言 | 已修复 | 已通过 |
| P5-R029 | T12、T25、T29 | 必须修复 | master/crates/core/src/alert.rs:38–46、74–80；docs/api.md:831 | 正式cover=all用ignore排除，但实现只读取servers；提交ignore不会排除节点，报警与周期流量保留范围均错误，ignore节点引用也未校验 | 增独立ignore映射并按all/only分别判定和校验，补两字段不混用、排除/保留与令牌403回归，同步编辑器真实契约 | 已修复 | 已通过 |
| P5-R030 | T12 | 必须修复 | master/crates/server/src/service/alert_engine.rs:59–80、139–147、301–305 | 在线CPU窗口10次失败后离线仅追加false，9/10仍异常，可继续CPU报警或与offline条件共同触发，违反离线时非offline条件通过；原测试只验单样本 | 最终判定中当前离线使所有非offline条件直接通过，明确优先于持久异常暖机；补高失败窗转离线、混合规则与恢复任务仅一次回归 | 已修复 | 已通过 |
| P5-R036 | T15 | 必须修复 | master/crates/server/src/service/ddns/api.rs:108–114、157–170 | Webhook编辑省略access_secret应保留原值，但请求构建预校验把它当空串；已合法保存的http://#ACCESS_SECRET#:9/（虚构密钥127.0.0.1）仅改名称也被错误422拒绝。若改模板依赖旧密钥，校验与最终持久值亦不一致 | 请求构建校验使用同一写事务内合并后的有效密钥，保持省略保留、显式清空语义；补创建后省略编辑和无效清空原子回滚回归 | 已修复 | 已通过 |
| P5-R048 | T12 | 必须修复 | master/crates/server/src/service/alert_engine/tests.rs:313、538、640 | 三个警报用例Fixture::set只写DB再load_from_db，而已有hub实时状态不会重载；CPU/last_seen未更新导致过期离线或旧CPU，未真正模拟预期输入 | TaskTestPeer测试helper经真实record_metrics接点上报，Fixture持有连接、刷新时钟并断言实时CPU/last_seen/在线；不改生产缓存恢复或30秒在线口径，保留三项全部原动作断言 | 已修复 | 已通过 |
| P5-R049 | T15 | 必须修复 | master/crates/server/src/service/ddns/tests/dns_tests.rs:118；master/crates/server/src/service/ddns/dns.rs:44–62 | 自定义DNS Walk夹具对deep.example.com查询在Answer返回example.com的SOA，owner不匹配，不能作为有效的父级查找响应，最终返回Dns错误 | Walk在匹配example.com查询时返回该域SOA，严格断言app.deep.example.com→deep.example.com→example.com全部查询；Negative仍保留NXDOMAIN权威区SOA且仅一次查询；不改生产解析或公网回退 | 已修复 | 已通过 |
| P5-R066 | T09、T10、T12、T21、T24、V01 | 必须修复 | master/crates/core/src/storage/cleanup.rs:51、110；master/crates/server/src/service/agent.rs:3、1431、1538；service/notify.rs:618 | 整仓cargo fmt检查发现三文件本批新增字段/接线/函数签名不符合rustfmt输出，格式门槛exit1 | 收齐本轮全部门槛诊断后只对这些P5差异按rustfmt结果格式化，不重排无关代码；复检主控格式并独立核对语义未变；主会话完整独立核对修前/修后四文件及Result调用方，确认格式之外仅R068已列等价表达；JG1rVls_iBTLe4SvvWmtLvnu主控整仓fmt复检exit0，0输出。 | 已修复 | 已通过 |
| P5-R068 | T12、T13、T15、V01 | 必须修复 | master/crates/core/src/ddns.rs:403；core/src/ddns/tests.rs:361；core/src/storage/cleanup.rs:185、727；server/src/service/probe_scheduler/p5_notify_tests.rs:304 | 全仓Clippy的-D warnings发现5条P5诊断：判空后unwrap、克隆元素构造单元素切片、两处多余Ok/?包装、只读两个元素却构造Vec；core诊断阻断server，经D071补查收齐 | 完整门槛结束后统一改用匹配分支、from_ref切片、直接返回原Result、固定数组；保留验证错误优先级/原子清理/原断言，集中独立复审并重跑直接受影响用例及主控门槛；两组完整独立diff复审0新增，p6lgMvtNnIZBiYnEWkwSIhZk核心4/4、xn5d_7JknFk17iMUj541LhlK服务端1/1均通过，3ulDyAaxALdCQA8w3-BNmc9m整仓Clippy -D warnings通过。 | 已修复 | 已通过 |

## 建议修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R043 | T10 | 建议修复 | master/crates/server/src/service/task_channel.rs:29、94；task_channel/tests.rs:110 | 联合生产编译报告TaskCompletion.run_id从不读取，重复保存已包含在TaskResult中的运行ID；后续-D warnings门槛会被该P5死字段阻塞 | 采纳：移除重复字段，测试从真实TaskResult断言同一run_id，不改变匹配键或结果校验；Z3整轮编译暴露另3处构造遗漏，root全仓搜索后同步移除外层重复字段，内部TaskResult的run_id与全部断言保留；仅重跑直接受影响通道和结果排序2项 | 已修复 | 已通过 |

## 实际验证与结论

本阶段各独立定向结果保存在 `.claude/p5-evidence/t09.md` 至 `t17.md`。通知初始 12 项（core 4、server 8），同批另外 5 项属于 T10 TaskChannel；通知修后直接影响 12 项有通过证据；计划任务 19 个唯一用例通过；警报 server 10 项、监测通知 8 项、IP 通知 5 项、DDNS server 21 项均已有实际通过结果。联合 server 86 个原始目标中首轮 80 项通过、6 项失败；收齐完整根因后只重跑 6 项失败及 3 项直接受夹具影响用例，9/9 通过，不将重复执行计为新增唯一用例。

功能联调验证了通知 500→502 与原子保存、手动/Cron 任务和禁用命令、离线/CPU 警报及恢复、监测状态/延迟、IP 变更与 DDNS webhook。固定并发门闩和有界缓冲是正确性用例，没有运行压测或性能测量。

本档案涉及 14 条必须修复、1 条建议修复，均已处理并复审通过，未解决必须修复项为 0。跨阶段引用同一编号不重复计数；全局去重数量见 [P5 审查总表](p5-summary.md)。真实 Cloudflare、腾讯云和 HE 账号未调用；Windows 命令验证不替代 Linux 进程组实机验收。
