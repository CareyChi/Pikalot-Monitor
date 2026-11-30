# Pikalot Monitor

自托管服务器监控面板：节点端上报指标与监测结果，主控汇总，网页展示。

| 目录 | 内容 |
| --- | --- |
| `web/` | 前台与后台网页，嵌入主控发布 |
| `agent/` | 节点端（Linux 与 Windows） |
| `master/` | 主控 |
| `script/` | 安装与管理脚本（Linux 的 `pikalot.sh`，Windows 的 `pikalot.ps1`） |
| `docs/` | 文档 |

开发文档：[开发批次](docs/milestones.md) · [主控](docs/dev-master.md) · [节点端](docs/dev-agent.md) · [网页](docs/dev-web.md) · [后端 API 开发与上线](docs/api.md)

文档入口：[架构](docs/architecture.md) · [数据分发](docs/data-delivery.md) · [扩展功能](docs/extensions.md) · [主题](docs/themes.md) · [界面](docs/ui.md) · [脚本](docs/scripts.md) · [工作流](docs/workflow.md) · [额度与替补](docs/quota.md)

协作规则见 [AGENTS.md](AGENTS.md)。

## 许可证

[GPL-3.0](LICENSE)
