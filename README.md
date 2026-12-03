# Pikalot Monitor

自托管服务器监控面板：节点端上报指标与监测结果，主控汇总，网页展示。

## 安装、更新与卸载

脚本从仓库实时获取并在内存中执行，不保存到本地。安装完成后输入 `pika` 打开程序内置管理菜单。更新旧版时也可直接使用以下命令，不依赖旧版管理脚本。

### Linux（主控与节点端）

使用 root 终端。Alpine Linux 先安装依赖：

```bash
apk add --no-cache bash curl ca-certificates coreutils
```

进入 Bash 后，复制下列命令定义本次终端会话的在线管理入口：

```bash
pikalot() (
    set -euo pipefail
    url='https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh'
    prefix=''
    if trace=$(curl -fsSL --connect-timeout 3 --max-time 5 https://blog.cloudflare.com/cdn-cgi/trace); then
        if grep -Fxq 'loc=CN' <<< "$trace"; then prefix='https://gh-proxy.org/'; fi
    else
        printf '%s\n' '无法判断公网 IP 地区，直接访问 GitHub。' >&2
    fi
    code=$(curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 30 -H 'Cache-Control: no-cache' -- "${prefix}${url}")
    [[ "$code" == *$'\n# Linux 管理脚本入口。\n'* ]]
    printf '%s\n' "$code" | bash -n
    source <(printf '%s\n' "$code")
    GITHUB_PROXY_PREFIX="$prefix"
    GITHUB_PROXY_READY=1
    main "$@"
)
```

选择所需命令：

| 操作 | 主控 | 节点端 |
| --- | --- | --- |
| 安装（交互询问） | `pikalot --interactive-install master` | `pikalot --interactive-install agent` |
| 更新 | `pikalot upgrade master` | `pikalot upgrade agent` |
| 卸载（保留配置与数据） | `pikalot uninstall master --yes` | `pikalot uninstall agent --yes` |
| 完全卸载 | `pikalot uninstall master --yes --purge` | `pikalot uninstall agent --yes --purge` |

节点端也可以直接使用主控后台生成的无头安装命令。更新默认沿用已安装渠道，添加 `--channel dev` 切换至开发版，`--channel stable` 切换至正式版。

### Windows（节点端）

在管理员 PowerShell 中执行，定义本次终端会话的在线管理入口：

```powershell
function Invoke-Pikalot {
    $cliArgs = @($args)
    $ErrorActionPreference = 'Stop'
    $url = 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $prefix = ''
    try {
        $trace = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 -Uri 'https://blog.cloudflare.com/cdn-cgi/trace').Content
        if ($trace -cmatch '(?m)^loc=CN\r?$') { $prefix = 'https://gh-proxy.org/' }
    } catch { Write-Warning '无法判断公网 IP 地区，直接访问 GitHub。' }
    $response = Invoke-WebRequest -UseBasicParsing -TimeoutSec 30 -Headers @{ 'Cache-Control' = 'no-cache' } -Uri ($prefix + $url)
    $code = [Text.Encoding]::UTF8.GetString($response.RawContentStream.ToArray()).TrimStart([char]0xFEFF)
    if (-not $code.StartsWith('# Pikalot Windows 节点端管理脚本。')) { throw '管理脚本内容无效' }
    . ([ScriptBlock]::Create($code))
    $script:GitHubProxyPrefix = $prefix
    $script:GitHubProxyReady = $true
    $rc = Invoke-PikalotMain -CliArgs $cliArgs
    if ($rc -ne 0) { throw "管理操作失败（退出码 $rc）" }
}
```

| 操作 | 命令 |
| --- | --- |
| 安装（交互询问） | `Invoke-Pikalot '--interactive-install' 'agent'` |
| 更新 | `Invoke-Pikalot 'upgrade' 'agent'` |
| 卸载（保留配置与日志） | `Invoke-Pikalot 'uninstall' 'agent' '--yes'` |
| 完全卸载 | `Invoke-Pikalot 'uninstall' 'agent' '--yes' '--purge'` |

安装完成后重新打开管理员 CMD 或 PowerShell，输入 `pika`。从程序菜单发起 Windows 更新或卸载时，独立窗口会在菜单进程退出后执行操作。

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
