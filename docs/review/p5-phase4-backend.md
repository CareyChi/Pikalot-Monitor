# P5 阶段四：资源历史审查

日期：2026-12-02。

## 范围与基线

起点为本地 Git 基线 `9c870a251133803aecc286f5eea57146bc722b97`，终点为本次 P5 最终本地工作树，尚未提交。覆盖 T25/T26：独立资源历史库、迁移/CLI、30 秒记录、保留清理、权限查询与服务启动/停机接线；周期流量保留只审本次新增关联。下列共享文件仅核对 P5 新增或实际修改段及其直接调用关系。

本档案在全部实际审查及相关复验结束后，从唯一实时台账 `.claude/p5-review.md` 整理。问题编号、原始等级与发现时行号保留；后续行号可能随修复移动。每批先完成全部范围检查并汇总清单，再集中修复和完整复审。

## 文件清单

- `master/crates/core/history-migrations/V0001__node_metrics.sql`
- `master/crates/core/src/history.rs`
- `master/crates/core/src/history/tests.rs`
- `master/crates/core/src/lib.rs`
- `master/crates/core/src/storage/cleanup.rs`
- `master/crates/core/src/storage/cleanup/p5_tests.rs`
- `master/crates/core/src/storage/migrations.rs`
- `master/crates/core/src/storage/mod.rs`
- `master/crates/server/src/main.rs`
- `master/crates/server/src/service.rs`
- `master/crates/server/src/service/d06_measure.rs`
- `master/crates/server/src/service/maintenance.rs`
- `master/crates/server/src/service/resource_history.rs`
- `master/crates/server/src/service/resource_history/tests.rs`
- `master/crates/server/src/service/snapshot.rs`
- `master/crates/server/tests/p5_history_cli.rs`

## 各批完整审查与复审

| 审查批次 | 必须修复 | 建议修复 | 完整结论与复审 |
| --- | --- | --- | --- |
| 文档迁移目录完整复审 | R017 | — | 统一独立 history-migrations 路径，避免主库迁移递归收集冲突。 |
| T25/T26 全范围独立审查 | 新增0；复用R029 | R031 | 存储、采样、查询、清理、CLI 与测试全部核对；周期保留按真实 ignore 覆盖修正。同文件路径/硬链接/Windows 新建路径别名限制补齐。 |
| 修复整组独立复审 | 0新增 | 0新增 | 文件身份及最近祖先检查、init/migrate 两次校验、事务和范围边界符合契约；核心与真实 CLI 回归通过。 |
| R04 历史阶段收尾 | 0 | 0 | 记录/查询/清理/关闭状态和主控装配一致，真实 EXPLAIN 与联调补齐；没有重测旧监测历史或流量专项。 |
| V01 共享清理函数检查 | R066、R068 | — | P5 格式与两处等价 Result 表达统一修正；4 个直接 core 用例、整仓格式/Clippy 及构建通过。 |

## 必须修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R017 | T02、T25 | 必须修复 | docs/dev-master.md:190 | D019已把历史迁移改独立目录，但访问方式段仍保留migrations/history旧路径，按其接入会触发主库递归收集冲突 | 同步该处为master/crates/core/history-migrations；复核文档不再含旧路径 | 已修复 | 已通过 |
| P5-R029 | T12、T25、T29 | 必须修复 | master/crates/core/src/alert.rs:38–46、74–80；docs/api.md:831 | 正式cover=all用ignore排除，但实现只读取servers；提交ignore不会排除节点，报警与周期流量保留范围均错误，ignore节点引用也未校验 | 增独立ignore映射并按all/only分别判定和校验，补两字段不混用、排除/保留与令牌403回归，同步编辑器真实契约 | 已修复 | 已通过 |
| P5-R066 | T09、T10、T12、T21、T24、V01 | 必须修复 | master/crates/core/src/storage/cleanup.rs:51、110；master/crates/server/src/service/agent.rs:3、1431、1538；service/notify.rs:618 | 整仓cargo fmt检查发现三文件本批新增字段/接线/函数签名不符合rustfmt输出，格式门槛exit1 | 收齐本轮全部门槛诊断后只对这些P5差异按rustfmt结果格式化，不重排无关代码；复检主控格式并独立核对语义未变；主会话完整独立核对修前/修后四文件及Result调用方，确认格式之外仅R068已列等价表达；JG1rVls_iBTLe4SvvWmtLvnu主控整仓fmt复检exit0，0输出。 | 已修复 | 已通过 |
| P5-R068 | T12、T13、T15、V01 | 必须修复 | master/crates/core/src/ddns.rs:403；core/src/ddns/tests.rs:361；core/src/storage/cleanup.rs:185、727；server/src/service/probe_scheduler/p5_notify_tests.rs:304 | 全仓Clippy的-D warnings发现5条P5诊断：判空后unwrap、克隆元素构造单元素切片、两处多余Ok/?包装、只读两个元素却构造Vec；core诊断阻断server，经D071补查收齐 | 完整门槛结束后统一改用匹配分支、from_ref切片、直接返回原Result、固定数组；保留验证错误优先级/原子清理/原断言，集中独立复审并重跑直接受影响用例及主控门槛；两组完整独立diff复审0新增，p6lgMvtNnIZBiYnEWkwSIhZk核心4/4、xn5d_7JknFk17iMUj541LhlK服务端1/1均通过，3ulDyAaxALdCQA8w3-BNmc9m整仓Clippy -D warnings通过。 | 已修复 | 已通过 |

## 建议修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R031 | T25 | 建议修复 | master/crates/core/src/history.rs:24–54 | 历史库路径校验仅比较规范化字符串，既有硬链接或 Windows 新建路径大小写别名可落到主库同一文件，破坏独立迁移与写队列边界 | 采纳：迁移前核文件身份及路径别名，并补已有硬链接与新建大小写别名定向用例；作者集中修复后由主会话复审 | 已修复 | 已通过 |

## 实际验证与结论

历史核心/迁移、查询 HTTP、CLI 回归和有界保留证据见 `.claude/p5-evidence/t25.md`、`t38.md`、`v01.md`。CLI 覆盖初始化、迁移待执行/空输出、主库与历史同文件/别名拒绝。历史查询按节点和时间范围使用 node_metrics 主键；EXPLAIN 为 SEARCH 且无 SCAN，聚合的临时 B-tree 不作为全表扫描。

T39 实际连续记录 3 个 30 秒样本、查询九个 AVG 指标系列，关闭 history_db_path 后重启为 API22=404、meta=false；T40 的 1d/7d/30d、缺失点断档、游客/关闭门禁和图表重建均通过。每次清理最多 5000 行并提交单独事务；保留期由正式契约决定，没有压力写入或体积/性能测量。

本档案涉及 4 条必须修复、1 条建议修复，均已处理并复审通过，未解决必须修复项为 0。跨阶段引用同一编号不重复计数；全局去重数量见 [P5 审查总表](p5-summary.md)。Linux 同文件及链接实机行为尚未验证；Windows 实际执行的文件别名/CLI 结果不外推其他平台。
