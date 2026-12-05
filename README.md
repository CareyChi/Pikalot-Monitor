# Pikalot Monitor

自托管服务器监控面板：节点端上报指标与监测结果，主控汇总，网页展示。

## 安装、更新与卸载

脚本从仓库实时获取并在内存中执行，不保存到本地。安装完成后输入 `pika` 打开程序内置管理菜单。更新旧版时也可直接使用以下命令，不依赖旧版管理脚本。

指定本次更新的 GitHub 镜像（域名或 HTTPS URL）：

```bash
pika upgrade master --proxy mirror.example.com
pika upgrade agent --proxy https://mirror.example.com/
```

指定后，版本查询、管理脚本、安装包和校验文件均通过该镜像获取。直接运行管理脚本也支持 `--proxy`；Windows 使用 `pika upgrade agent --proxy mirror.example.com`。旧版 `pika` 内置加载器不支持指定首次脚本下载地址时，先使用下方在线更新命令，并给脚本传入 `--proxy`。

### Linux

使用 root 的 Bash 终端。Alpine Linux 先执行：

```bash
apk add --no-cache bash curl ca-certificates coreutils
```

Alpine 若当前是 `ash`，先输入 `bash`。

#### 主控

**安装**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") --interactive-install master
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") --interactive-install master
```

**更新**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") upgrade master
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") upgrade master --proxy gh-proxy.org
```

**卸载**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") uninstall master --yes
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") uninstall master --yes
```

#### 节点端

**安装**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") --interactive-install agent
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") --interactive-install agent
```

**更新**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") upgrade agent
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") upgrade agent --proxy gh-proxy.org
```

**卸载**

GitHub 原链

```bash
s=$(curl -fsSL https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") uninstall agent --yes
```

GitHub 镜像

```bash
s=$(curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh) && bash -n <<< "$s" && bash <(printf '%s\n' "$s") uninstall agent --yes
```

### Windows（节点端）

在管理员 PowerShell 中执行。

**安装**

GitHub 原链

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('--interactive-install','agent') }
```

GitHub 镜像

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('--interactive-install','agent') }
```

**更新**

GitHub 原链

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('upgrade','agent') }
```

GitHub 镜像

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('upgrade','agent','--proxy','gh-proxy.org') }
```

**卸载**

GitHub 原链

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('uninstall','agent','--yes') }
```

GitHub 镜像

```powershell
& { . ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString((iwr -UseBasicParsing -EA Stop 'https://gh-proxy.org/https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1').RawContentStream.ToArray()).TrimStart([char]0xFEFF))); Invoke-PikalotMain -CliArgs @('uninstall','agent','--yes') }
```

### 说明

- 每条命令独立执行，无需预先定义函数。原链和镜像用于获取管理脚本，安装包仍由脚本按公网出口地区选择下载方式。
- 卸载默认保留配置和数据（Windows 保留配置和日志）；如需完全卸载，在 Linux 命令末尾添加 `--purge`，或在 Windows 的参数数组末尾添加 `,'--purge'`。
- 更新默认沿用已安装渠道；Linux 可追加 `--channel dev` 或 `--channel stable`，Windows 可在参数数组末尾追加 `,'--channel','dev'` 或 `,'--channel','stable'`。
- 节点端也可以直接使用主控后台生成的无头安装命令。
- Windows 安装后重新打开管理员 CMD 或 PowerShell，即可输入 `pika`。旧版可直接通过上述更新命令迁移。

更多参数与升级回滚规则见 [管理脚本](docs/scripts.md)。

## 项目结构

| 目录 | 内容 |
| --- | --- |
| `web/` | 前台与后台网页，嵌入主控发布 |
| `agent/` | 节点端（Linux 与 Windows） |
| `master/` | 主控 |
| `script/` | 在线安装、更新、卸载命令及内置菜单公共入口 |
| `docs/` | 文档 |

开发文档：[开发批次](docs/milestones.md) · [主控](docs/dev-master.md) · [节点端](docs/dev-agent.md) · [网页](docs/dev-web.md) · [后端 API 开发与上线](docs/api.md)

文档入口：[架构](docs/architecture.md) · [数据分发](docs/data-delivery.md) · [扩展功能](docs/extensions.md) · [主题](docs/themes.md) · [界面](docs/ui.md) · [脚本](docs/scripts.md)

## 许可证

[GPL-3.0](LICENSE)
