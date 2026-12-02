# 网页开发文档

本文件是网页（`web/`，前台与后台）功能范围、实现规则、验收标准与任务状态的依据。界面与交互细节见 [ui.md](ui.md)，主题模块见 [themes.md](themes.md)，数据读取见 [data-delivery.md](data-delivery.md)，接口见 [api.md](api.md)。项目目标、角色、里程碑与现网差异见 [dev-master.md](dev-master.md)。

任务状态为“未开始”“进行中”“✔ 完成”，完成对应验收后才能标记完成。任务编号唯一且不复用。

## 1. 范围

网页分前台与后台，构建后嵌入主控，随主控安装、升级与卸载。网页有自己的版本号（`web/package.json`）：发版时随一版主控交付（[api.md](api.md) §11.1）。浏览器按近两个大版本的 Chrome、Edge、Firefox、Safari 支持；移动端自 360 px 宽起可用。界面语言为简体中文与英文。

## 2. 技术栈与代码布局

| 层 | 选型 |
| --- | --- |
| 框架 | Vue 3 + TypeScript 6.x + Vite，Vue Router、vue-i18n（Vue 工具链不支持 TypeScript 7.0） |
| 状态与数据层 | Pinia；轮询器与主题 SDK 数据接口自行实现，不引入请求缓存库 |
| 样式 | 单文件组件局部样式 + CSS 变量，不使用原子化 CSS 框架 |
| 交互组件 | Reka UI（下拉、多选、弹窗、分段标签的键盘与焦点行为） |
| 图表 | uPlot |
| 终端 | `@xterm/xterm` |
| 图标、旗帜、字体 | `@lucide/vue`、flag-icons、Inter（随主控分发并附 OFL 许可文本，页面不请求第三方字体服务） |
| 地区数据 | `cldr-localenames-full`（分发时附版权与许可声明） |
| 检查与测试 | vue-tsc、ESLint（eslint-plugin-vue）、Vitest |

```
web/
  src/public/           前台外壳与数据层
  src/admin/            后台
  src/theme-sdk/        主题接口
  src/themes/default/   默认主题
```

默认主题只使用公开的主题 SDK。主题只经 SDK 取数据，不直接访问 store。引入依赖或素材前确认许可证与 GPL-3.0 兼容。

## 3. 任务

任务内引用的“现网差异”指 [dev-master.md](dev-master.md) §17。

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| F01 | 顶栏 | 站点图标与名称（点击回首页）、登录（已登录为“管理后台”）、语言、明暗主题（亮色、暗色、跟随系统，默认跟随系统）、在线人数（data-delivery.md D08） | P1（在线人数 P3） | 进行中 |
| F02 | 概览 | 总数、在线、离线、网络四张卡片（[ui.md](ui.md) §3.2）；点击在线或离线过滤列表。实现为默认主题的 `Overview` 槽位组件，只经公开主题 SDK 取数据（[themes.md](themes.md) §2）。验收：与现网还原一致（ui.md §3.2 逐项核对）；首页渲染 `Overview` 槽位，传入的 `summary` 与按 `useNodes()` 数据计算的结果一致（§7） | P1 | 进行中 |
| F03 | 节点卡片列表 | 默认主题卡片；管理员登录后包含对游客隐藏的节点；列表卡片的在线状态为名称区下方的圆角长条（ui.md §3.3），与现网圆点的差异见 [dev-master.md](dev-master.md) §17；计费与套餐按 [api.md](api.md) API23 解析、[ui.md](ui.md) §3.3 展示；颜色档位（默认主题设置，themes.md §1）与样例覆盖见 themes.md §1 颜色覆盖对照表 | P1，P3 完整 | 进行中 |
| F07 | 按国家/地区分组标签 | 概览与节点列表之间一行国家/地区标签（ui.md §3.2），“全部”默认选中，点击单选过滤；标签为当前可见节点的生效地区（N04）实际存在的国家或地区，每个标签为国旗与名称；与搜索、在线/离线过滤取交集。验收：游客与管理员登录后标签集合随可见节点变化（管理员登录后含对游客隐藏的节点）；地区未知的节点只在“全部”中；中英文名称随界面语言，英文界面美国与英国显示 United States、United Kingdom；标签国旗与节点卡片国旗同源；移动端标签行横向滚动；地区标签行渲染 `pk-region-tabs`、`pk-region-tab`、`pk-region-tab--active` | P2 | 进行中 |
| F08 | 节点搜索 | 国家/地区标签行左侧的搜索框（ui.md §3.2）：输入框内部右侧为搜索按钮；输入框有内容时在搜索按钮左侧显示清空按钮。点击搜索按钮或回车执行。匹配范围为节点名称（包含匹配）、节点生效地区的中文或英文常用短名（包含匹配，与界面语言无关）、两位地区代码（与搜索词完全相等）；搜索词恰为两个英文字母且是有效国家/地区代码时，地区一侧只按代码完全匹配，不做中英文名包含匹配（如 us 不因英文名 Russia、Australia 命中），节点名称仍照常包含匹配；均不区分大小写，任一项命中即显示，地区未知的节点只按名称匹配；只搜游客可见节点（管理员登录后含全部对游客隐藏的节点）；清空按钮在搜索状态下撤销搜索条件；与地区标签、在线/离线过滤取交集；不新增接口。验收：输入过程中不实时过滤；中文输入法组字时的回车不触发搜索；回车与点击搜索按钮效果一致；输入框为空时不显示清空按钮；清空后未搜索过则列表不变，已搜索则恢复无搜索条件的卡片列表；手动删空后执行搜索等同撤销；撤销搜索不改变已选国家/地区标签与在线/离线过滤；无结果时列表为空；匹配范围验收：节点名称、地区中英文短名（如搜“日本”或 japan 均命中日本节点）与两位代码（搜 jp 命中日本节点，代码不参与子串匹配）按上文规则生效，地区未知节点只按名称匹配；搜 us 不因英文名 Russia、Australia 命中（除非节点名称本身包含 us）；移动端搜索框单独占一行；搜索框渲染 `pk-search`、`pk-search-input`、`pk-search-button`、`pk-search-clear` | P2 | 进行中 |
| F09 | 节点详情 | 基本信息与实时图表；实时图从打开页面起累积；管理员登录后多显示节点端版本与系统版本号；游客只能看实时；资源图的 1 天、7 天、30 天在资源历史未启用时禁用；`DetailExtra` 渲染的验收在 H03 完成后执行 | P1（资源历史 P5） | 进行中 |
| F10 | 网络页 | 各监测目标独立展示接口返回的序列（接口按范围降采样，见 architecture.md §5），网页不做时间窗、不合并地区、不过滤、不再抽样；单元格、曲线、丢包叠加与削峰见 ui.md §3.4；游客只能通过公开 API03 看 1 天历史，管理员通过 API21 可看 1 天、7 天与 30 天 | P2 | 进行中 |
| F11 | 多语言 | 简体中文与英文 | P1 起 | 进行中 |
| F12 | 偏好记忆 | 主题、语言保存在浏览器本地；地区标签选择与搜索词保存在当前标签页内：刷新页面与进入详情再返回时保持，点击站点名或 Logo 回首页时清除，关闭标签页后失效；记住的地区不在当前可见节点中时（如退出登录后）回到“全部” | P2 | 进行中 |
| F13 | 网页骨架 | `web/package.json`（`version` 为 `0.1.0`；`engines.node` 为 `24.22.3`，`packageManager` 为 `pnpm@12.24.0`；脚本 `dev`、`typecheck`、`lint`、`test`、`build` 见 §8）、`web/pnpm-lock.yaml`（`--frozen-lockfile` 必需）、`web/index.html`（import map 声明 `vue` 与 `@pikalot/theme-sdk`）、Vite、TypeScript、ESLint 与 Vitest 配置，以及 `web/src/public/`、`web/src/admin/`、`web/src/theme-sdk/`、`web/src/themes/default/` 的最小入口，并含一个对 `web/src/theme-sdk/` 导出做断言的最小 Vitest 测试用例（不使用 passWithNoTests，骨架阶段 `test` 即执行真实测试）。与 M25、N18、N19、S08 同批提交（[dev-master.md](dev-master.md) §3.1）。验收：在 `web/` 下 `pnpm install --frozen-lockfile`、`typecheck`、`lint`、`test`、`build` 全部通过，与 ci.yml 的网页步骤一致 | P1 | ✔ 完成 |
| A01 | 管理员登录与外壳 | 管理员登录页、导航、返回前台、明暗主题 | P1 | 进行中 |
| A02 | 服务器 | 列表与编辑（含手动地区与刷新 IP 数据，M05、N04）、当前对接地址与端口列（M22）、UUID 复制、安装命令、批量删除（删除弹窗含“同时卸载节点端 Agent”，离线节点二选一“上线后卸载”与“立即删除节点数据”，M24）；标注开启“禁用强制更新”的节点（[dev-agent.md](dev-agent.md) §6），以及“待升级”“需手动升级”与更新失败原因（M23）；标注“已禁用远程卸载”“待卸载”及卸载失败、超时或被禁用的原因（M24）；节点配置、批量配置与强制升级随 N13、N14 | P1（运维操作 P4） | 进行中 |
| A04 | 服务监控 | 对应 M07；通知与触发任务字段随 M11 | P2（通知字段 P5） | 进行中 |
| A05 | 系统设置 | 对应 ui.md §4.3，含 M22 的三项设置与下发无响应超时，以及 TCPing 的默认大包尺寸与新增监测点的默认选项（[dev-agent.md](dev-agent.md) §5） | P1 起按功能补齐 | 进行中 |
| A06 | 个人信息 | 对应 M04；第三方账号绑定随 M20 | P1（绑定 P5） | 进行中 |
| A07 | 流量与到期设置页 | extensions.md §2 | P3 | 未开始 |
| A08 | 卡片网络信息设置页 | extensions.md §3 | P3 | 未开始 |
| A09 | 主题管理页 | themes.md；启用前显示所选主题的列表卡片样例（themes.md §1），验收见 H04；模块设置开关“前台主题加载失败时自动回退到默认主题”（默认关闭，themes.md §2）；导入、导出与配置导入询问（themes.md §2）；网络数据颜色与阈值设置及还原为默认设置（themes.md §1） | P3 | 未开始 |
| A10 | 通知与通知组 | 对应 M09 | P5 | ✔ 完成 |
| A11 | 告警规则 | 对应 M10，表单并支持高级 JSON | P5 | ✔ 完成 |
| A12 | 计划任务 | 对应 M12 | P5 | ✔ 完成 |
| A13 | 终端与文件管理 | 对应 N11、N12 | P4 | 未开始 |
| A14 | 动态域名与内网穿透 | 对应 M14、M15 | P5 | ✔ 完成 |
| A16 | 在线用户与 Web 应用防火墙 | 在线用户页：IP、用户 ID、连接时间、封禁，数据来自在线心跳（data-delivery.md D08）；防火墙页对应 M17 | P3 | 未开始 |
| A17 | API 令牌 | 对应 M18、M19 | P5 | ✔ 完成 |

P5 本地验收记录见 [P5 审查总表](review/p5-summary.md)。F09 的资源历史图、A04 的监测通知与触发任务字段、A05 的五类 P5 设置、A06 的第三方登录与绑定均已完成本批验收；这些跨批任务的原总体状态保留。新增页面、表单和上述增量在 Chrome 的 1440 px、390 px 明暗及 360 px 窄屏通过界面验收，其他浏览器与平台未验证。

同时由网页实现、任务与状态记在各自文档中的任务：U01–U06（[ui.md](ui.md) §6）；H01–H05（[themes.md](themes.md) §5）；D05、D08 的页面部分（[data-delivery.md](data-delivery.md) §6）；T06、T07、T09、K03、K05、K06 的页面部分（[extensions.md](extensions.md)）。

P1 前端任务的依赖。共享层（F11、U01、H01）先完成并验收，再派依赖它们的任务（[workflow.md](workflow.md)）。括号内为对应的界面任务（[ui.md](ui.md) §6）。

- F11 多语言：无前置。H01 的 `useLocale` 依赖它。
- F01 顶栏（U03 §3.1）：依赖 F11、U01。“登录”入口依赖 A01 的登录路由；在线人数依赖 D08（P3）。
- F02 概览（U03 §3.2）：依赖 H01 的 `Summary` 与 `Overview` 槽位、U01。组件位于默认主题目录（`web/src/themes/default/`），与 H03 同目录，在 H03 之后派发。
- F03 节点卡片列表（U02）：依赖 H01 的 `NodeCard` 槽位与 `useNodes`、H03 默认主题、U01。
- F09 节点详情（U04，宿主实现）：依赖 H01 的 `NodeView` 与 `HistoryState` 数据类型、U01、F11（页面文字与语言）、U04 的页面规则（ui.md §3.4）；实时与元数据依赖 API01、API02，网络页依赖 API03、API21，资源图依赖 API22（P5），管理员登录后的版本字段依赖 API20；`DetailExtra` 槽位渲染在其后，依赖 H03 的默认主题挂载位（H03 之后验收）。
- A01 登录与外壳（U05 §4.1）：依赖 F11、U01。
- A02 服务器、A06 个人信息（U05 §4.2）：依赖 A01、F11、U01；与 H01 无依赖。
- A05 系统设置（U06 §4.3）：依赖 A01、F11、U01；主题下拉与列表卡片样例依赖 A09 与 H04（P3）。

各任务所需接口的上线状态见 [api.md](api.md) §13。

## 4. 路由

使用 history 模式。

| 路径 | 页面 | 权限 | 里程碑 |
| --- | --- | --- | --- |
| `/` | 首页 | 游客 | P1 |
| `/node/:id` | 节点详情；查询参数 `tab=detail\|network`，默认 `detail`，可直接访问 | 游客（可见节点） | P1 |
| `/login` | 登录 | 游客 | P1 |
| `/admin/servers` | 服务器（`/admin` 重定向到此） | 管理员 | P1 |
| `/admin/services` | 服务监控 | 管理员 | P2 |
| `/admin/tasks` | 任务 | 管理员 | P5 |
| `/admin/notifications`、`/admin/alert-rules` | 通知、警报规则（两段标签） | 管理员 | P5 |
| `/admin/ddns` | 动态域名解析 | 管理员 | P5 |
| `/admin/nat` | 内网穿透 | 管理员 | P5 |
| `/admin/groups` | 分组（通知分组，A10） | 管理员 | P5 |
| `/admin/profile` | 个人信息 | 管理员 | P1 |
| `/admin/settings` | 系统设置 | 管理员 | P1 |
| `/admin/settings/traffic`、`/admin/settings/netcard`、`/admin/settings/themes` | 流量与到期、卡片网络信息、主题 | 管理员 | P3 |
| `/admin/settings/online-users`、`/admin/settings/waf` | 在线用户、Web 应用防火墙 | 管理员 | P3 |
| `/admin/settings/api-tokens` | API 令牌 | 管理员 | P5 |
| `/admin/terminal/:serverId` | 终端与文件管理，新标签页全屏 | 管理员 | P4 |

- 未登录访问 `/admin/*` 跳到 `/login`，管理员登录后回到原地址。历史成员凭据或会话不授权访问后台页；其他无权访问的后台页跳到 `/admin/servers`。
- 未知路径与不可见的节点跳回首页。
- 尚未到里程碑的页面不出现在导航中。

## 5. 数据层

### 5.1 前台

- 启动时读取会话（API10）。游客数据源为 `/data/v1/live.json` 与 `/data/v1/meta/<hash>.json`；已登录为 API19 与 API20。扩展数据按主题声明读取公开文件或认证接口（[themes.md](themes.md) §3）。
- 轮询、可见性、退避、乱序与 meta 切换按 [data-delivery.md](data-delivery.md) §2.5。随机抖动为周期的 0–10%。
- 按 meta 的 `columns` 解析 `nodes`，不按固定下标。
- 登录或退出时清空节点数据与扩展数据，再从新数据源读取。认证请求返回 401 时切回游客数据源。
- 心跳（随 [data-delivery.md](data-delivery.md) D08 实现）：页面打开时用 `crypto.getRandomValues` 生成 32 个十六进制字符的页面 ID，按 API08 上报与注销。429 时不重试、不提示。
- 详情页实时图从打开页面起累积。
- 网络页丢包按 [extensions.md](extensions.md) §3.4 在浏览器推算，削峰按 [ui.md](ui.md) §3.4。

### 5.2 后台

- 页面进入时读取列表，操作成功后重新读取。服务器页每 3 秒读取 API19 刷新在线状态；连接设置迁移区块显示时每 3 秒读取 API33。
- 请求统一带 `X-CSRF-Token`；登录状态下每 10 分钟调用一次会话续期（API11）。收到 401 跳到登录页。
- 错误按 `code` 与 `fields` 显示 [ui.md](ui.md) §5 要求的简短文字；`detail` 原样附在后面。
- 在线用户与封禁记录每页 25 条。

资源历史使用 API22 的独立数据状态与60秒缓存，不改变网络历史 `useNodeHistory` 契约；身份或启用状态变化时取消在途请求并清空缓存和已持有引用。游客只显示实时曲线，历史未启用时登录后的历史范围仍禁用。历史容量曲线按 mem_used、swap_used、disk_used 原始字节绘图并格式化字节单位，CPU为百分比，网络为字节/秒；不以当前容量推算历史百分比，null保持缺失。实时曲线与当前值显示不变。

### 5.3 浏览器存储

| 内容 | 存储 |
| --- | --- |
| 语言、明暗主题 | `localStorage` |
| 地区标签选择、搜索词 | `sessionStorage`（F12 规则） |
| 页面 ID、CSRF 令牌、节点数据 | 只在内存 |

## 6. 显示规则

- 界面语言：浏览器保存的选择优先；没有时用系统设置的站点语言。
- 时间显示用浏览器本地时区；流量周期与到期天数由主控按北京时间计算；卡片网络时间窗的聚合由主控按北京时间计算，当前时间窗起点由浏览器按北京时间计算（[extensions.md](extensions.md) §3.2）；公开备注计费的剩余天数由浏览器按当前时刻计算（[api.md](api.md) API23）；计费区（API23：N 以 D 或续期后的 D′ 的 UTC 零点计，续期顺延以浏览器本地零点比较）与流量区（北京日历日）口径不同，各按本节。
- 明暗默认跟随系统。
- 前台节点列表按权重从高到低，权重相同按 ID 从小到大。
- 节点详情与网络页默认范围：详情为实时，网络为 1 天。
- 数值缺失显示“—”。速率按 [ui.md](ui.md) §3.3（1024 进制），流量与配额按 [extensions.md](extensions.md) §2.3（十进制）；内存与磁盘容量按 1024 进制保留两位小数。
- 运行时间不足 1 天显示小时与分钟，否则显示天与小时。启动时间与最后上报时间显示为 `YYYY-MM-DD HH:mm:ss`。
- 页面标题为站点名称，详情页为“节点名 - 站点名称”。站点图标用本项目自有图标。
- 页脚版权文字为“© Pikalot Monitor”。登录后显示的面板版本号为主控版本。
- 自定义代码：前台在取得 meta 后把 `custom_code` 解析为 HTML 片段并插入文档，其中的 `style` 与 `script` 生效；后台对 `dashboard_custom_code` 做同样处理。内容变化后刷新页面生效。

## 7. 主题宿主与 SDK

主题加载、样例、失败处理与安全按 [themes.md](themes.md)。内置默认主题的代码随前台网页打包，其 `theme.assets_base` 为 `null`，宿主直接使用打包的代码；清单取 `web/src/themes/default/theme.json`。以下加载方式用于 `assets_base` 非 `null` 的已安装主题（H05）。宿主把 Vue 与主题 SDK 构建为独立 ES 模块，在 `index.html` 的 import map 中以 `vue` 与 `@pikalot/theme-sdk` 声明。主题入口 `index.js` 默认导出 `defineTheme` 的返回值，样式取 `style.css`，两者按 `assets_base` 加载。加载超过 15 秒、模块抛错或默认导出无效记为加载失败。

```ts
import type { Component, Ref } from 'vue'

export declare function defineTheme(theme: {
  slots?: {
    NodeCard?: Component   // 属性：{ node: NodeView }，点击进入详情由宿主处理
    Overview?: Component   // 属性：{ summary: Summary }
    DetailExtra?: Component // 属性：{ node: NodeView }，渲染在宿主详情主体之后
    Footer?: Component     // 无属性；默认实现为宿主页脚，替换后拿不到 panel_version
  }
}): ThemeDefinition

export declare function useThemeSettings<T extends ThemeSettings = ThemeSettings>(): Readonly<Ref<T>>
export declare function useLocale(): Readonly<Ref<'zh-CN' | 'en'>>
export declare function useNodes(): Readonly<Ref<NodeView[]>>
export declare function useExtension<M extends 'traffic' | 'netcard'>(module: M, nodeId: number): Readonly<Ref<ExtensionState<M>>>
export declare function useNodeHistory(nodeId: number, range: '1d' | '7d' | '30d'): Readonly<Ref<HistoryState>>
export declare function useResourceHistory(nodeId: number, range: '1d' | '7d' | '30d'): Readonly<Ref<ResourceHistoryState>>
export declare const RegionFlag: Component   // 属性：{ region: string | null }；region 为 null 时不渲染
```

类型声明如下。时间为 UTC 毫秒（[api.md](api.md) §1.6），容量为字节，速率为字节每秒，延迟为毫秒。`Component` 与 `Ref` 来自 `vue`。

```ts
export type SettingValue = string | number | boolean | Array<Record<string, string | number | boolean>>
export type ThemeSettings = Record<string, SettingValue>   // 主题设置值（API02、API20 的 theme.settings），缺省项已补默认值

export interface ThemeDefinition {
  readonly slots: {
    NodeCard?: Component
    Overview?: Component
    DetailExtra?: Component
    Footer?: Component
  }
}

export interface NodeView {
  id: number                       // API02 nodes.id
  name: string
  region: string | null            // 生效地区两位大写代码（architecture.md §4）；未知为 null
  online: boolean                  // API01 online 列
  lastActive: number               // API01 last_active 列，最后上报时间
  publicNote: string               // API02 public_note 原文（自定义字段为 JSON 文本，格式见 API23）；无备注为空字符串
  host: NodeHost
  agentVersion: string | null      // 节点端版本；仅登录后由 API20 提供，游客为 null
  platformVersion: string | null   // 系统版本号；仅登录后由 API20 提供，游客为 null
  billing: NodeBilling | null    // publicNote 按 API23 解析出的 billingDataMod；解析失败或两个顶层键都没有时为 null
  plan: NodePlan | null          // publicNote 按 API23 解析出的 planDataMod，规则同上
  live: NodeLive
}

export interface NodeBilling {
  startDate: string | null
  endDate: string | null         // 原始值，`0000-00-00` 表示无到期
  autoRenewal: boolean           // API23 的 autoRenewal 为 "1" 时为真
  cycle: string | null           // API23 的周期存储值，原样显示
  amount: string | null          // "0" 免费，"-1" 按量，其他为金额原样
}

export interface NodePlan {
  bandwidth: string | null
  trafficVol: string | null
  trafficType: 'in' | 'both' | 'none' | null
  ipv4: boolean                  // API23 的 IPv4 为 "1" 时为真
  ipv6: boolean
  networkRoute: string[]         // 逗号分隔后的数组
  extra: string[]                // 逗号分隔后的数组，每项一个标签
}

export interface NodeHost {
  platform: string | null          // 发行版名称，不含系统版本号（API02 platform）
  arch: string | null
  cpuModel: string | null
  cpuCores: number | null          // 逻辑核数，整数
  memTotal: number | null          // 字节
  swapTotal: number | null         // 字节
  diskTotal: number | null         // 字节
  virtualization: string | null
  bootTime: number | null          // 启动时间，UTC 毫秒
}

export interface NodeLive {        // API01 除 id、online、last_active 外的动态列
  cpu: number                      // CPU 使用率，%，两位小数
  memUsed: number                  // 字节
  swapUsed: number                 // 字节
  diskUsed: number                 // 字节
  netUpSpeed: number               // 上行速率，字节每秒
  netDownSpeed: number             // 下行速率，字节每秒
  netUpTotal: number               // 上行累计，字节
  netDownTotal: number             // 下行累计，字节
  uptime: number                   // 运行时间，秒
  load1: number | null             // Windows 节点为 null
  load5: number | null
  load15: number | null
  tcpCount: number | null          // 跳过连接数统计时为 null
  udpCount: number | null
  processCount: number | null      // 跳过进程数统计时为 null
  temperature: number | null       // ℃；未启用或读不到为 null
}

export type ListFilter = 'all' | 'online' | 'offline'

export interface Summary {
  total: number                    // 可见节点数（登录后含对游客隐藏的节点）
  online: number
  offline: number
  netUpSpeed: number               // 在线节点 netUpSpeed 之和，字节每秒
  netDownSpeed: number             // 在线节点 netDownSpeed 之和，字节每秒
  netUpTotal: number               // 全部可见节点 netUpTotal 之和，字节
  netDownTotal: number             // 全部可见节点 netDownTotal 之和，字节
  filter: ListFilter               // 列表的在线与离线过滤，默认 'all'
  setFilter(value: ListFilter): void
}

export interface ExtensionDataMap {
  traffic: TrafficData
  netcard: NetcardData
}

export interface ExtensionState<M extends keyof ExtensionDataMap> {
  status: 'loading' | 'ready' | 'error' | 'absent'
  data: ExtensionDataMap[M] | null // 仅 status 为 ready 且该节点有结果时非空
}

export interface TrafficData {     // API04 nodes 的单节点项
  id: number
  quotaBytes: number | null        // 配额，字节；null 为无限
  direction: 'in' | 'out' | 'both' // 计费方向：入站、出站、双向
  resetDay: number                 // 重置日，1–31
  expiresOn: string | null         // 到期日期 YYYY-MM-DD，北京时间；null 为无到期日期
  usedBytes: number | null         // 当前周期已用量（含校准），字节；null 为暂无数据
}

export interface NetcardData {     // API05 nodes 的单节点值，附时间窗起点与分组定义
  windowStart: number              // 本次聚合的时间窗起点，UTC 毫秒（API05 window_start）
  windowStartTime: string          // 时间窗起点时刻，北京时间 HH:MM（API05 window_start_time）；当前时间窗起点由主题按当前时钟计算（extensions.md §3.2）
  blocked: boolean                 // IP 是否被墙
  groups: NetcardGroup[]           // 与 API05 顶层 groups 同序；本节点无可用值的分组，latencyMs 与 loss 为 null
}

export interface NetcardGroup {
  key: string                      // 分组键（API75 的 key）
  name: string                     // 分组名称（API75 的 name）
  latencyMs: number | null         // 延迟，毫秒，保留两位小数（API05 latency_ms）；无值为 null
  loss: number | null              // 丢包率，0–100 的百分数（API05 loss）；无值为 null
}

export interface HistoryState {
  status: 'loading' | 'ready' | 'error'
  data: HistoryData | null
}

export interface HistoryData {     // API03 结构，API21 相同
  nodeId: number
  services: HistoryService[]       // 游客视图不含对游客隐藏的监测服务
  series: HistorySeries[]
}

export type ResourceMetric = 'cpu' | 'mem_used' | 'swap_used' | 'disk_used' | 'process_count' | 'net_up_speed' | 'net_down_speed' | 'tcp_count' | 'udp_count'
export interface ResourceHistorySeries {
  t: number[]
  d: (number | null)[]
}
export interface ResourceHistoryData {
  series: Record<ResourceMetric, ResourceHistorySeries>
}
export interface ResourceHistoryState {
  status: 'loading' | 'ready' | 'error' | 'absent'
  data: ResourceHistoryData | null
}

export interface HistoryService {
  id: number                       // 监测服务 ID
  name: string
}

export interface HistorySeries {
  serviceId: number
  t: number[]                      // 时间，UTC 毫秒
  d: number[]                      // 延迟，毫秒，两位小数；0 为无回应（API03）；与 t 等长
}
```

- SDK 版本为 `1.0`；清单 `sdkVersion` 主版本须一致。
- 主题声明依赖之外的模块，`useExtension` 返回 `absent`。游客请求 7 天与 30 天历史返回 `error`。
- `RegionFlag` 由 SDK 导出，节点卡片与地区标签的国旗均经它渲染（与 F07 同源）。
- 地区标签行与搜索框由宿主渲染，公开样式类名：`pk-region-tabs`、`pk-region-tab`、`pk-region-tab--active`、`pk-search`、`pk-search-input`、`pk-search-button`、`pk-search-clear`。
- 公开设计变量：`--pk-background`、`--pk-foreground`、`--pk-card`、`--pk-muted`、`--pk-muted-foreground`、`--pk-border`、`--pk-primary`（值见 [ui.md](ui.md) §2.1）与 `--pk-card-radius`（默认 16 px）。
- 主题根节点带类名 `pk-theme`，主题样式限定在其内。
- 样例渲染时宿主用固定虚构数据实现同一套 SDK 接口，主题不区分。
- 组合式函数须在槽位组件的 `setup` 中调用。`useThemeSettings<T>()` 返回当前主题的设置值（API02、API20 的 `theme.settings`，缺省项已补默认值，API66），`T` 由主题自定义。`useLocale()` 随界面语言切换更新（§6）。
- `useNodes()` 返回管理员会话可见的全部节点，按权重降序、ID 升序排列，不经过地区标签、搜索与在线或离线过滤，随 `live` 轮询更新，数据未到时为空数组。列表的过滤与分组由宿主完成。
- `NodeView` 字段映射：API01 的 `id`、`online`、`last_active` 分别为 `id`、`online`、`lastActive`，其余动态列按驼峰映射到 `live`。API02 的 `weight` 不进入 SDK。`billing`、`plan` 由 `publicNote` 按 API23 解析（解析失败或两个顶层键都没有时为 `null`），其中的剩余天数与进度由主题按 API23 计算。
- 不进入 SDK 的字段：API01 的 `v`、`seq`、`at`、`meta` 与顶层在线人数 `online`（在线人数见 F01）；API02、API20 的 `hash`、`panel_version`、`site`、`extensions`；API03 的 `v`；API04、API05 的 `generated_at`。
- 数据源由宿主按登录状态选择（[themes.md](themes.md) §3）。游客历史使用公开 API03（`/data/v1/node/<id>/net-1d.json`，固定 1 天）；管理员历史使用 API21（`range` 为 `1d`、`7d` 或 `30d`）。
- 宿主为每个模块保存一份扩展数据，`useExtension` 只返回该节点的视图，卡片各自不请求。扩展数据每 60 秒读取一次（[data-delivery.md](data-delivery.md) §2.5）。
- `useExtension` 的状态：`absent` 为主题未在 `requires` 与 `optional` 中声明该模块，或接口返回 404（模块停用）；`error` 为读取失败，`data` 为 `null`，不保留旧数据；`ready` 且 `data` 为 `null` 为该节点无结果（未配置，或结果中不含该节点）。登录或退出时先回到 `loading`。`netcard` 的 `groups` 按 API05 顶层 `groups` 的顺序排列，本节点缺少的分组补为 `latencyMs` 与 `loss` 为 `null`。
- `useNodeHistory` 的状态：游客请求 7 天与 30 天时为 `error`，且不发出请求；其他失败（404、403、5xx）为 `error`。宿主按（节点，范围）保存结果，首次使用时请求，不自动刷新。
- `useResourceHistory` 返回 `ResourceHistoryState`：loading、ready、error、absent，均带 data（仅ready有值）；`ResourceHistoryData`仅包含API22的series，series的九个键及`t`/`d`数组与API22一致。成功结果缓存60秒，同节点/范围合并在途请求；游客或功能关闭为absent；请求失败（含404）为error且不保留旧数据，界面按meta判断是否禁用。
- `Summary` 由宿主从 `useNodes()` 的数据计算，主题只读。`setFilter` 设置列表的在线与离线过滤，不改变 `Summary` 的计数。
- 私有字段不进入 SDK：IP、UUID、私有备注、连接密钥、令牌以及其他仅后台可见的字段（[data-delivery.md](data-delivery.md) §2.6）。游客的 `agentVersion` 与 `platformVersion` 为 `null`。
- 地区代码以大写返回。主题比较地区代码时不区分大小写（[themes.md](themes.md) §1 的代码示例为小写）。

## 8. 构建与嵌入

- Node 24.22.3、pnpm 12.24.0，版本由 `package.json` 与 `pnpm-lock.yaml` 固定。
- 脚本：`pnpm -C web dev`、`typecheck`、`lint`、`test`、`build`。
- 产物目录 `web/dist`。构建时为可压缩文件生成 br 与 gzip 副本；除 `index.html` 外文件名带内容哈希。
- 构建同时生成内置默认主题的导出包（zip，含清单与默认主题资源），供主控嵌入。
- 本地开发时 Vite 把 `/api`、`/data`、`/themes` 与 WebSocket 代理到本机主控。
- 页面请求一律用相对路径。

## 9. 测试与验收

- 轮询器覆盖可见性、退避、乱序与 meta 切换用例（D05）。
- 丢包推算与削峰用固定样本覆盖各分支。
- 主题 SDK、数据源切换与退出后清除隐藏节点数据做组件测试。
- 界面任务按 [ui.md](ui.md) §6：1440 px 与 390 px、明暗各一套截图，对照参考截图检查，使用虚构节点数据；另在 360 px 宽确认无横向滚动。
- 界面检查按 [ui.md](ui.md) §5 的通用要求。
