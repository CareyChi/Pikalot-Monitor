# P5 阶段五：网页与界面审查

日期：2026-12-02。

## 范围与基线

起点为本地 Git 基线 `9c870a251133803aecc286f5eea57146bc722b97`，终点为本次 P5 最终本地工作树，尚未提交。覆盖 T27–T37 的 P5 后台导航、新页面/表单、服务新增字段、系统 P5 设置、OAuth 和前台资源历史。T33 用户管理依单管理员基线不适用。下列共享文件仅核对 P5 新增或实际修改段及其直接调用关系。

本档案在全部实际审查及相关复验结束后，从唯一实时台账 `.claude/p5-review.md` 整理。问题编号、原始等级与发现时行号保留；后续行号可能随修复移动。每批先完成全部范围检查并汇总清单，再集中修复和完整复审。

## 文件清单

- `web/src/admin/AdminLayout.vue`
- `web/src/admin/admin.test.ts`
- `web/src/admin/alertRules.test.ts`
- `web/src/admin/alertRules.ts`
- `web/src/admin/apiTokens.test.ts`
- `web/src/admin/apiTokens.ts`
- `web/src/admin/components/AlertRuleFormDialog.vue`
- `web/src/admin/components/ApiTokenFormDialog.vue`
- `web/src/admin/components/DdnsFormDialog.vue`
- `web/src/admin/components/IpChangeNotifySettings.vue`
- `web/src/admin/components/NatFormDialog.vue`
- `web/src/admin/components/NotificationFormDialog.vue`
- `web/src/admin/components/NotificationGroupFormDialog.vue`
- `web/src/admin/components/NotificationGroupSelect.vue`
- `web/src/admin/components/OAuthActions.vue`
- `web/src/admin/components/ResourceDeleteDialog.vue`
- `web/src/admin/components/ResourceFormError.vue`
- `web/src/admin/components/ServiceFormDialog.vue`
- `web/src/admin/components/TaskFormDialog.vue`
- `web/src/admin/ddns.ts`
- `web/src/admin/ddnsNat.test.ts`
- `web/src/admin/nat.ts`
- `web/src/admin/navigation.test.ts`
- `web/src/admin/navigation.ts`
- `web/src/admin/netcard.test.ts`
- `web/src/admin/notifications.test.ts`
- `web/src/admin/notifications.ts`
- `web/src/admin/oauth.test.ts`
- `web/src/admin/oauth.ts`
- `web/src/admin/pages/AlertRulesPage.vue`
- `web/src/admin/pages/ApiTokensPage.vue`
- `web/src/admin/pages/DdnsPage.vue`
- `web/src/admin/pages/LoginPage.vue`
- `web/src/admin/pages/NatPage.vue`
- `web/src/admin/pages/NotificationGroupsPage.vue`
- `web/src/admin/pages/NotificationsPage.vue`
- `web/src/admin/pages/ProfilePage.vue`
- `web/src/admin/pages/ServicesPage.vue`
- `web/src/admin/pages/SettingsPage.vue`
- `web/src/admin/pages/TasksPage.vue`
- `web/src/admin/profile.test.ts`
- `web/src/admin/resourceForms.css`
- `web/src/admin/routes.ts`
- `web/src/admin/security.test.ts`
- `web/src/admin/serviceNotifications.test.ts`
- `web/src/admin/services.test.ts`
- `web/src/admin/services.ts`
- `web/src/admin/settings.test.ts`
- `web/src/admin/settings.ts`
- `web/src/admin/settingsP5.test.ts`
- `web/src/admin/tasks.test.ts`
- `web/src/admin/tasks.ts`
- `web/src/admin/themes.test.ts`
- `web/src/admin/traffic.test.ts`
- `web/src/i18n/modules/admin.ts`
- `web/src/i18n/modules/alertRules.ts`
- `web/src/i18n/modules/apiTokens.ts`
- `web/src/i18n/modules/ddns.ts`
- `web/src/i18n/modules/nat.ts`
- `web/src/i18n/modules/notifications.ts`
- `web/src/i18n/modules/oauth.ts`
- `web/src/i18n/modules/resourceHistory.ts`
- `web/src/i18n/modules/services.ts`
- `web/src/i18n/modules/settingsP5.ts`
- `web/src/i18n/modules/tasks.ts`
- `web/src/public/nodeDetail/RealtimeChartCard.vue`
- `web/src/public/nodeDetail/resourceHistory.test.ts`
- `web/src/public/nodeDetail/resourceHistory.ts`
- `web/src/public/pages/NodeDetailPage.vue`
- `web/src/public/themeHost.ts`
- `web/src/theme-sdk/context.ts`
- `web/src/theme-sdk/index.ts`
- `web/src/theme-sdk/resourceHistory.test.ts`
- `web/src/theme-sdk/resourceHistory.ts`
- `web/src/theme-sdk/types.ts`

## 各批完整审查与复审

| 审查批次 | 必须修复 | 建议修复 | 完整结论与复审 |
| --- | --- | --- | --- |
| T27 全范围独立审查 | R002 | R007、R008 | 去除越界成员恢复，既有访问元数据和用户菜单保持基线；导航与 P5 分段接线复审通过，22 项定向通过。 |
| R05 T28–T37 完整独立审查 | R032–R034；复用R029 | R035 | 全部 P5 控制器/组件、实际旧文件 diff、11 份新测试与 8 份旧测试 diff、i18n 核对；小数、缺省字段、尝试次数文案和迟到响应断言统一修复。 |
| T38/T40 第一轮完整范围 | R041、R042、R045 | R044、R046、R047 | 61 场景×6 套完成后汇总布局、fetch receiver、列表空态、组名、DTO 和通知错误文案六项；集中修复、114 项定向和受影响场景复验通过。 |
| 全部同类失败交互诊断 | R059、R061 | 0新增 | 历史日期裁切与 9 条 P5 异步失败焦点路径全部检查后统一修复。11 文件独立复审保留构造期 data 问题在原 R059 内继续处理。 |
| R059 构造期最小修复复审 | 原R059复审 | — | 改为读取已有 props.data，补实际主题切换与页面重建；11 项单测及 36 个历史场景、18 次实例重建通过。 |
| V01 首轮全部诊断后修复 | R064、R065 | — | URL 常量绑定避开锁定语言服务的生成错误；外层显式 ShallowRef 保持只读 SDK。八文件完整独立复审无新增，41 项定向和整仓类型检查通过。 |

## 必须修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R002 | T02、T27 | 必须修复 | docs/api.md:50–57、880–893；docs/dev-master.md:45–103；web/src/shared/session.ts:11、141；web/src/shared/router.ts:13、24、66；web/src/admin/routes.ts:28、100–150；navigation.ts:47–80 | 本轮恢复成员及用户管理会逆转0f967a0/9c870a2已完成的单管理员认证、会话和路由，旧netcard断言也被无必要地破坏 | 按D015仅撤销本轮成员差异，保留P5导航/令牌；恢复原会话、守卫、既有路由与文档，移除API51/M16/A15，不改netcard测试 | 已修复 | 已通过 |
| P5-R029 | T12、T25、T29 | 必须修复 | master/crates/core/src/alert.rs:38–46、74–80；docs/api.md:831 | 正式cover=all用ignore排除，但实现只读取servers；提交ignore不会排除节点，报警与周期流量保留范围均错误，ignore节点引用也未校验 | 增独立ignore映射并按all/only分别判定和校验，补两字段不混用、排除/保留与令牌403回归，同步编辑器真实契约 | 已修复 | 已通过 |
| P5-R032 | T29 | 必须修复 | web/src/admin/components/AlertRuleFormDialog.vue:118–123、206–222 | 卡片min/max允许浮点数，但普通HTML表单内type=number默认step=1；输入80.5等合法阈值时浏览器在submit事件前阻止提交，脚本单元调用无法发现 | 在P5警报表单使用现有自定义校验并关闭原生表单约束，或仅给本任务有效数值输入配置正确步长；补实际浏览器小数阈值提交验证，不修改既有PkInput | 已修复 | 已通过 |
| P5-R033 | T29 | 必须修复 | web/src/admin/alertRules.ts:24、89–93、142–148、186–195 | API48服务器映射缺省为空，但高级JSON强制要求servers存在；粘贴省略servers的合法all条件会被拒绝，无法按正式缺省语义往返编辑 | servers与ignore均允许缺省空映射，编辑器显示空对象；未编辑的缺省字段在JSON往返中保持缺省，新增对应导入/往返/提交用例 | 已修复 | 已通过 |
| P5-R034 | T32 | 必须修复 | web/src/i18n/modules/ddns.ts:7、14 | 中文把maxRetries显示为最大重试次数，用户填3会理解为首次之外再重试3次，而API49/D050规定含首次共3次；英文亦需明确首次计入 | 双语统一明确总尝试次数含首次，补表单文案语义断言 | 已修复 | 已通过 |
| P5-R041 | T28、T29、T40 | 必须修复 | web/src/admin/resourceForms.css:53–55；web/src/ui/PkTabs.vue（既有样式，仅作调用依据） | 1440px真实浏览器中P5通知/警报分段标签占满约1000px，右上操作按钮被挤至下一行左侧，不符合ui.md左上约400px标签与右上操作布局；新页面class被既有full-width scoped规则覆盖 | 在P5页面样式提高所需约束的选择器优先级，保持既有PkTabs不动；完整界面扫描后集中修复并复验1440/390/360 | 已修复 | 已通过 |
| P5-R042 | T37、T40 | 必须修复 | web/src/theme-sdk/resourceHistory.ts:123–126 | options.fetcher(...)给原生window.fetch绑定options作为this，真实Chrome抛Illegal invocation，1d/7d/30d均进入错误态且无metrics请求；现mock未覆盖receiver语义 | 局部取出fetcher后按函数调用，补原生receiver约束回归和真实三范围加载/图表验证；全矩阵结束后统一修复 | 已修复 | 已通过 |
| P5-R045 | T28–T30、T32、T34、T40 | 必须修复 | web/src/admin/pages/NotificationsPage.vue:133–233；NotificationGroupsPage.vue:116–204；AlertRulesPage.vue:144–263；TasksPage.vue:145–284；DdnsPage.vue:116–228；NatPage.vue:116–222；ApiTokensPage.vue:96–163 | 七个P5新列表把完整thead/tbody放入已有PkTable默认行插槽形成多层tbody，并把空态放在宽表格colspan居中；390px真实画面中空态文案位于屏外，任务页看似全空白 | 按既有PkTable的head与默认行插槽和empty/emptyText接入，使空态占可视容器宽；保留有数据时表格横向滚动，不修改PkTable及旧ServicesPage；全扫描后集中改七页并复验明暗1440/390/360 | 已修复 | 已通过 |
| P5-R059 | T37、T40 | 必须修复 | web/src/public/nodeDetail/RealtimeChartCard.vue:112、141–148 | R042恢复历史数据请求后，P5 absoluteTime长日期标签在绘图区两端仍居中且右留白仅8px，1440真实截图中MM-DD HH:mm被画布截断 | 按实际轴字体测量末端日期半宽+原8px留白，padding回调运行时读取absoluteTime，实时仍8；补实时→历史切换与明暗窄屏画布边界回归；第一批修复84用例通过，但11文件完整独立复审发现uPlot先调用padding后赋实例data，历史切页/主题重建会读undefined。按D067改props.data并补两条真实生命周期回归后再完整复审。；D067完整独立复审通过，11项单测和lint通过，WUEnx1uAtOH5IIUw1QViWNZC的36场景/18次真实重建全部通过，无裁切或异常。主会话实际查看1440/390最终30天截图确认端点完整。 | 已修复 | 已通过 |
| P5-R061 | T28–T34、T40 | 必须修复 | web/src/admin/components/{Notification,NotificationGroup,AlertRule,Task,Ddns,Nat,ApiToken}FormDialog.vue；ResourceDeleteDialog.vue；pages/ApiTokensPage.vue | 测试通知保存失败后提交按钮disabled使焦点退回body，按钮恢复未归位；1440明暗真实Chrome等待100ms后Tab仍离开文档，键盘无法继续表单操作 | 全范围9处实证焦点落body，7处Tab后仍逸出；复用仅P5的ResourceFormError组件，错误块role=alert/tabindex=-1，挂载时聚焦，保留输入、字段级错误及原动作；不改旧PkDialog/PkButton/ServiceFormDialog；11文件完整独立复审通过；6文件84定向用例及11文件lint通过，qQToAfrb3HPzTVY3rfZ0vx8D实际54次失败交互在1440/390/360明暗均聚焦错误、Tab仍在弹窗且文档有焦点。 | 已修复 | 已通过 |
| P5-R064 | T28、T32、V01 | 必须修复 | web/src/admin/components/NotificationFormDialog.vue:117–201；DdnsFormDialog.vue:187–263 | 全仓vue-tsc在两P5表单报19处TS2339，模板生成层引用不存在的value属性而类型门槛失败；源码实际为reactive(form)且没有draft.value，具体生成原因须完整核查 | 按D069将两静态URL原文提为脚本常量并绑定placeholder，避免锁定语言服务误把双斜线替换为注释；保持reactive表单访问和接口，补两语言占位断言，统一验证；八文件完整独立复审0新问题，3文件41/41及六文件lint通过，Hji-ECnIqLWkXUv1uQDIhMqB全仓typecheck exit0，22条诊断全部清零。 | 已修复 | 已通过 |
| P5-R065 | T37、V01 | 必须修复 | web/src/public/nodeDetail/resourceHistory.ts:46、53、62 | 全仓vue-tsc发现嵌套Ref自动解包导致value字段不存在，以及外层Ref被推断只读造成两处赋值错误，类型门槛失败 | 按D069显式声明外层ShallowRef变量类型，保留内层Readonly Ref与既有订阅/清空/迟到隔离；增加生产同型readonly computed回归；八文件完整独立复审0新问题，3文件41/41及六文件lint通过，Hji-ECnIqLWkXUv1uQDIhMqB全仓typecheck exit0，22条诊断全部清零。 | 已修复 | 已通过 |

## 建议修复

| 问题编号 | 涉及任务 | 问题等级 | 文件与行号 | 触发条件与影响 | 处理与实际验证 | 修复状态 | 复审结果 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P5-R007 | T27 | 建议修复 | web/src/admin/AdminLayout.vue:43 | children分支内仍使用空数组兜底，增加无必要分支 | 传入已存在的children数组 | 已修复 | 已通过 |
| P5-R008 | T27 | 建议修复 | web/src/admin/AdminLayout.vue:191、206、256、270；pages/P5Page.vue:17–18 | 定向ESLint实测0错误6条属性换行警告 | 仅对新增SFC属性按现有格式拆行，再运行定向lint | 已修复 | 已通过 |
| P5-R035 | T32 | 建议修复 | web/src/admin/ddnsNat.test.ts:268–284 | 旧请求与卸载回归均返回空数组且不检查列表，错误覆盖已有结果仍可通过 | 采纳：新旧及卸载请求用不同非空fixture，断言旧信号取消及最新列表在旧回复和dispose后保持 | 已修复 | 已通过 |
| P5-R044 | T28、T35、T40 | 建议修复 | web/src/admin/components/NotificationGroupSelect.vue:23–25、47–51 | 系统设置已有通知组ID时，异步列表加载完成后仍显示占位#3而不显示实际组名；真实Chrome等待输入解禁后重现，稳定displayValue函数未触发组合框文本重算 | 采纳：让已选组标签随groups更新而刷新，同时保留用户正在搜索的内容；完整矩阵结束后与R041/R042集中修复并浏览器复验 | 已修复 | 已通过 |
| P5-R046 | T30、T38 | 建议修复 | master/crates/core/src/task.rs:31、61–70；web/src/admin/tasks.ts:14、22 | API44的trigger任务读取返回schedule:null，前端读取DTO继承仅允许省略或字符串的写DTO，真实响应与类型和mock不一致 | 采纳：读取DTO独立声明schedule为string或null，写DTO继续允许省略；补null读取夹具并同步API§6.2；并入界面整批修复 | 已修复 | 已通过 |
| P5-R047 | T28、T38 | 建议修复 | master/crates/server/src/service/notification_api.rs:147–151；web/src/admin/components/NotificationFormDialog.vue:57–60 | 通知保存测试Webhook失败返回502/UPSTREAM_FAILED，表单沿用节点错误翻译，错误指向“节点返回失败”而非测试通知 | 采纳：仅P5通知保存上下文使用双语测试通知失败提示，保留原节点错误文案，补502失败保留输入和弹窗的断言；并入界面整批修复 | 已修复 | 已通过 |

## 实际验证与结论

新增/改动页面按 Chrome 实机执行 1440px 与 390px 明暗、360px 明暗横滚检查；使用当前网页代码与回环虚构 API，实际点击和网络请求验证，不用 SSR 代替界面验收。初轮 61×6 的失败报告全部保留，后续只重验受影响场景，不能把所有尝试数当通过数。

R061 最后 54 次真实失败交互均聚焦错误、Tab 留在弹窗且输入保留；最终历史矩阵 36/36，通过网络往返 6 次与主题往返 12 次，共 18 次 Canvas 重建，标签无裁切。最终报告没有横滚、运行异常、未模拟 API 或外网请求；截图已由主会话实际查看。证据见 `.claude/p5-evidence/t27.md` 至 `t37.md`、`t40.md`、`v01/frontend-fixes.md`。

整仓网页 lint、类型检查和构建通过。原有 127 条 lint 警告位于未修改文件或原有段落，未把它们作为 P5 修复范围。

本档案涉及 12 条必须修复、6 条建议修复，均已处理并复审通过，未解决必须修复项为 0。跨阶段引用同一编号不重复计数；全局去重数量见 [P5 审查总表](p5-summary.md)。实际界面平台仅 Chrome/Windows；其他浏览器与操作系统未验证。
