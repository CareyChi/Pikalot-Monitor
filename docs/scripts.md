# 管理脚本

`script/pikalot.sh` 与 `script/pikalot.ps1` 是独立于二进制发布的安装与管理入口。组件只有两个：**主控**（`master`，网页内嵌其中，随主控一起安装、升级、卸载，不单独列出）与**节点端**（`agent`）。二者可装在同一台主机。

## 1. 环境

- Linux（systemd 或 OpenRC，包括 Alpine Linux），`x86_64` 与 `aarch64`；Bash 4 及以上。共用 musl 静态发布包。
- Linux：需要 root。依赖 `curl`、`tar`、`sha256sum`。Alpine Linux 手动执行脚本前安装 `apk add --no-cache bash curl ca-certificates`，脚本自动补齐 coreutils、flock 及主控所需的 runuser；要求 OpenRC 已安装并启动。
- Windows（仅节点端，`pikalot.ps1`）：Windows 10 与 Windows Server 2016 起，`x86_64`；Windows PowerShell 5.1；需要管理员权限。

## 2. 用法

首次使用或从旧版管理脚本迁移时，在 root SSH 终端执行：

```bash
if [ -f /etc/alpine-release ]; then apk add --no-cache bash curl ca-certificates coreutils; fi
install -d -o root -g root -m 0755 /opt/pikalot/manager
p=$(mktemp /opt/pikalot/manager/.bootstrap.XXXXXX)
url='https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh'
if trace=$(curl -fsSL --connect-timeout 3 --max-time 5 https://blog.cloudflare.com/cdn-cgi/trace); then
    if printf '%s\n' "$trace" | grep -Fxq 'loc=CN'; then url="https://gh-proxy.org/$url"; fi
else
    printf '%s\n' '无法判断公网 IP 地区，直接访问 GitHub。' >&2
fi
curl -fsSL -o "$p" --proto '=https' --proto-redir '=https' "$url" && bash -n "$p" && bash "$p" bootstrap
rm -f -- "$p"
```

Windows 在管理员 PowerShell 执行：

```powershell
$dir = Join-Path $env:ProgramFiles 'Pikalot Manager'
New-Item -ItemType Directory -Path $dir -Force | Out-Null
$p = Join-Path $dir ('.bootstrap-' + [guid]::NewGuid() + '.ps1')
try {
    $url = 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    try {
        $trace = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 -ErrorAction Stop -Uri 'https://blog.cloudflare.com/cdn-cgi/trace').Content
        if ($trace -cmatch '(?m)^loc=CN\r?$') { $url = 'https://gh-proxy.org/' + $url }
    } catch { Write-Warning '无法判断公网 IP 地区，直接访问 GitHub。' }
    Invoke-WebRequest -UseBasicParsing -ErrorAction Stop -Uri $url -OutFile $p
    powershell.exe -NoProfile -ExecutionPolicy Bypass -File $p bootstrap
} finally {
    Remove-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
}
```

Linux 安装至 `/opt/pikalot/manager/pikalot.sh`，命令入口为 `/usr/local/bin/pika`；Windows 安装至 `%ProgramFiles%\Pikalot Manager\pikalot.ps1`，同目录的 `pika.cmd` 通过系统 PATH 提供命令入口（重新打开管理员 CMD 后生效）。安装、升级及打开交互菜单前检查 GitHub Raw 的 main 分支管理脚本，下载至管理目录、语法检查并按内容比较后原子替换；有新脚本时转由新版执行原命令。离线时已安装的脚本仍可打开菜单、执行维护操作，但安装或升级要求在线检查成功。脚本与主控、节点端的版本及发布渠道无关；旧版主控的后台更新入口在首次迁移时切换到该管理脚本。卸载组件不会删除管理入口。

首次下载管理脚本，以及管理脚本检查更新、查询 GitHub Release、下载组件、SHA256SUMS 与 nexttrace 时，按本机公网出口 IP 地区选择下载方式。通过 Cloudflare trace 的 `loc` 判断，仅 `CN` 使用 `https://gh-proxy.org/` 加在原始 GitHub URL 前；其余地区直连。每次管理脚本进程仅查询一次；查询失败时提示并保持直连。不改变下载后的校验流程。

```
pika                                        交互菜单（仅终端；Windows 仅节点端）
pika bootstrap                              单独安装或更新管理脚本
pika <命令> <master|agent> [参数]             无头调用（Windows 仅节点端）
```

| 命令 | master | agent | 说明 |
| --- | --- | --- | --- |
| `install` | ✓ | ✓ | 下载、校验、安装、注册服务、启动 |
| `upgrade` | ✓ | ✓ | 保留配置与数据；启动失败回滚旧版本（§4.1） |
| `uninstall` | ✓ | ✓ | 删除服务与程序目录（主控含 nexttrace）；默认保留配置与数据，`--purge` 一并删除 |
| `start` / `stop` / `restart` | ✓ | ✓ | |
| `status` | ✓ | ✓ | 版本、服务状态；支持 `--json`（§4） |
| `logs` | ✓ | ✓ | `--lines N`、`--follow` |
| `config` | ✓ | ✓ | 查看（密钥打码）与修改配置项 |

交互菜单按“主控”“节点端”两组列出上述命令，最终调用与无头模式相同的函数。`pikalot.ps1` 只管理节点端，命令与上表 agent 列一致，交互菜单只显示节点端一组。

## 3. 参数

通用：`--version <版本>`、`--channel stable|dev`（默认 `stable`）、`--yes`、`--non-interactive`。`--version` 指所操作组件自己的版本号，缺省取所选渠道的最新版本。下载地址由脚本内常量记录的本项目 GitHub 仓库地址拼接。以下节点端参数与 `pikalot.ps1` 相同，形式均为 `--xxx`。

### 主控安装

交互菜单中安装主控时，依次询问面板服务端口、节点对接地址、节点是否使用 TLS。“节点是否使用 TLS”默认为“否”，直接回车即不使用 TLS。

| 参数 | 说明 |
| --- | --- |
| `--port <端口>` | 面板服务端口，默认 `8008` |
| `--agent-address <域名或 IP:端口>` | 节点对接地址，须带端口；无头模式必填，缺少端口时按参数错误处理（退出码 2） |
| `--agent-tls` / `--no-agent-tls` | 节点是否使用 TLS；未指定时不使用 |
| `--data-dir <目录>` | 数据目录 |
| `--site-name <名称>` | 站点名称 |
| `--admin-user <用户名>`、`--admin-password-file <文件>` | 首个管理员。未提供密码时随机生成，仅在安装结束时打印一次 |

主控监听所有地址。端口、节点对接地址与 TLS 安装后可在后台系统设置中修改，修改经节点检测后生效（[dev-master.md](dev-master.md) M22）。

Linux 主控安装按下列顺序执行。`init` 以 `pikalot` 用户运行，因此在它之前配置与目录已就绪：

1. 检查依赖与环境；已安装则报告现状并退出 1（§4）。
2. 创建系统用户 `pikalot`（`--system`，不可登录，无家目录）；已存在则沿用。
3. 创建目录并设置属主与权限：

| 路径 | 属主 | 权限 |
| --- | --- | --- |
| `/opt/pikalot`、`/etc/pikalot`、`/var/lib/pikalot` | `root` | `0755` |
| `/opt/pikalot/master` | `root` | `0755` |
| 数据目录（默认 `/var/lib/pikalot/master`，`--data-dir` 可改） | `pikalot` | `0700` |
| 备份目录（`<数据目录>/backup`） | `pikalot` | `0700` |

4. 下载、校验并放入程序目录；nexttrace 按 §4 放入（`root`，`0755`）。
5. 写入 `/etc/pikalot/master.toml`（含渠道与数据目录），随后属主设为 `root:pikalot`、权限设为 `0640`。
6. 管理员密码：`--admin-password-file` 指定的文件由脚本以 `root` 读取，内容写入数据目录内的临时文件（属主 `pikalot`，`0600`），只供 `init` 读取；原文件的内容与权限不改动。`init` 结束（成功或失败）后删除该临时文件。未提供密码时由 `init` 随机生成并打印一次。
7. 以 `pikalot` 用户执行 `pikalot-master init --config <配置文件>` 及其参数（建库、迁移、写入设置与首个管理员）。
8. 注册并启动服务 `pikalot-master`（`User=pikalot`，授予 `CAP_NET_BIND_SERVICE`）。
9. 输出面板端口、节点对接地址、TLS 设置，以及反向代理或 CDN 的要点。

### 节点端安装

节点端用连接密钥认证，以节点 UUID 区分节点；首次连接时主控自动登记节点（[architecture.md](architecture.md) §4）。交互菜单中安装节点端时询问主控地址、是否使用 TLS 与连接密钥，密钥输入不回显。“是否使用 TLS”默认为“否”，直接回车即明文连接，与不带 `--tls` 一致。

| 参数 | 说明 |
| --- | --- |
| `--server <域名或 IP:端口>` | 必填，主控的节点对接地址，须带端口 |
| `--tls` | 使用 TLS 连接主控；不带时为明文连接 |
| `--secret-file <文件>` | 连接密钥文件；也可用环境变量 `PIKALOT_AGENT_SECRET`。二者必有其一 |
| `--uuid <UUID>` | 节点 UUID；未指定时沿用本机已有配置中的值，没有则生成 |
| `--nic <名称,…>` | 网卡白名单，只统计指定网卡 |
| `--disable-command-execute` | 禁用命令执行，同时禁用计划任务命令、终端、文件管理 |
| `--disable-nat` | 禁用内网穿透 |
| `--disable-force-update` | 禁用强制更新 |
| `--disable-auto-update` | 禁用自动更新 |
| `--disable-probe` | 禁用主动监测请求 |
| `--disable-remote-uninstall` | 禁用远程卸载 |

安装脚本按上述参数写入节点端配置文件（权限见 §4），服务启动命令不带任何节点端启动参数，之后以配置文件为准。

禁用项默认都不启用。其余节点端本机配置项安装后用 `config agent` 查看与修改。对接地址与 TLS 也可由它在节点本机修改，用于连接设置迁移后节点无法连上时手动恢复（[dev-agent.md](dev-agent.md) §7）。

### Windows 节点端

- 安装目录为 `%ProgramFiles%\Pikalot Agent`，配置与密钥目录为 `%ProgramData%\Pikalot Agent`，服务名为 `PikalotAgent`。服务以 LocalSystem 运行，开机自动启动。
- 需要管理员权限。配置与密钥文件仅 SYSTEM 与 Administrators 可访问（移除继承的 ACL，只授予这两组）。
- 参数、退出码、密钥传入方式（环境变量或文件）与 Linux 节点端相同。下载后先校验 `SHA256SUMS`，通过后才解包与替换。
- 不带命令调用时启动交互菜单，询问项与默认值与 Linux 节点端一致（“是否使用 TLS”默认“否”）。

## 4. 行为要求

- 带命令调用即为无头模式。无头模式、无终端或指定 `--non-interactive` 时**不读取任何输入**；缺少必填参数时报出参数名并退出。参数有默认值时缺省取默认值。
- 卸载与 `--purge` 在无头模式下必须带 `--yes`。
- 退出码：0 成功；1 执行失败；2 参数错误；3 环境不满足；4 校验失败。
- 重复 `install` 已安装组件时报告现状并退出 1，提示用 `upgrade`。组件的服务或程序目录存在即为已安装。
- `install` 中途失败时停止服务并删除本次安装创建的内容（服务、程序目录、配置与数据文件），安装前已存在的内容保留；输出失败步骤并按下述退出码退出。
- 安装时配置与数据已存在（此前未带 `--purge` 卸载）时沿用：主控不改写配置文件、不执行 `init`，改为以 `pikalot` 用户执行 `migrate`；节点端只改写本次参数指定的键，其余（含 `uuid`）保留。
- `config` 不带修改参数时查看配置。`config agent --set <键>=<值>`（可重复）按 [dev-agent.md](dev-agent.md) §6.1 的键修改配置文件，全部校验通过后写入。`config master` 的修改参数为 `--port`、`--agent-address`、`--agent-tls`、`--no-agent-tls`，以 `pikalot` 用户调用 `set-connection`。两者修改后都重启服务生效。
- `status --json` 输出 `component`、`installed`（布尔）、`version`、`service`（`running`、`stopped`、`not_installed`），主控另含 `web_version`、`protocol_version`、`agent_version`；未安装时版本字段为 `null`。节点端版本取自 `pikalot-agent --version`。
- 下载后先校验 `SHA256SUMS`，通过后才解包与替换。临时文件用 `mktemp`，退出时清理。
- 主控的 `install` 与 `upgrade` 同时安装官方 nexttrace 完整版（[architecture.md](architecture.md) §4.5）：从其官方 GitHub Release 下载脚本指定版本中与架构对应的资产（`nexttrace_linux_amd64`、`nexttrace_linux_arm64`，不用精简版），按脚本内记录的 SHA-256 校验通过后放入主控安装目录。该文件只供主控调用，不加入 `PATH`，不改动系统中已有的 nexttrace；`uninstall master` 一并删除。
- 主控与节点端分别发版，标签为 `master-v<版本>` 与 `agent-v<版本>`（[api.md](api.md) §11）。开发版标签含 `+`，拼接下载地址时编码为 `%2B`。
- 渠道版本在所操作组件的标签前缀下按 [api.md](api.md) §11.2 选取；不使用仓库级的“最新发布”判断节点端版本。`install` 取所选渠道的目标版本，不与已装版本比较。
- `upgrade` 带 `--channel` 即切换渠道。未给 `--version` 时按 §11.2 的版本顺序只向新版本更新；没有可更新版本时提示已是最新，退出码为 0，并写入所选渠道。
- 安装与升级时记录所用渠道，写入该组件的配置文件。重装沿用现有配置且未给出 `--channel` 时，使用配置中记录的渠道；主控重装沿用配置时若显式给出不同的 `--channel`，只改写渠道键。
- Linux 节点端服务以 root 运行，与原版一致；Windows 节点端服务以 LocalSystem 运行。主控服务以专用低权限用户运行，并能监听 1024 以下端口。
- 主控安装和升级设置固定的更新请求入口：systemd 使用 path/service/timer，OpenRC 使用受 supervise-daemon 管理的更新服务，按本地时间 00:00、06:00、12:00、18:00 调度自动更新。后台的自动更新开关通过该入口创建并启用、停用并移除自动更新定时器。更新服务原子领取排队请求；超时只撤销未领取的请求，已领取的请求继续执行，界面轮询并显示定时器的实际生效状态。手动更新和自动调度共用管理脚本更新入口。
- 配置与密钥文件权限：Linux 为 `0600`；Windows 按 §3 的 ACL 规则。连接密钥与密码不写日志，不回显。
- 单独卸载一个组件不影响同机的另一个。
- 脚本不修改防火墙与反向代理，反向代理可选。主控安装结束时输出面板端口、节点对接地址与 TLS 设置，以及使用反向代理或 CDN 时的要点：`/data/` 可缓存、`/api/` 与节点接入路径不缓存且支持 WebSocket。
- 通过 `shellcheck`；`pikalot.sh` 使用 LF 换行。`pikalot.ps1` 兼容 Windows PowerShell 5.1，以 UTF-8（带 BOM）保存。

示例：

```bash
./pikalot.sh install master --port 8008 --agent-address monitor.example.com:8008 --no-agent-tls --site-name "My Monitor" --non-interactive
PIKALOT_AGENT_SECRET=... ./pikalot.sh install agent --server monitor.example.com:443 --tls --nic eth0 --non-interactive
./pikalot.sh uninstall agent --yes
```

### 4.1 升级与回滚

主控（`upgrade master`）按下列顺序执行，网页随主控一起升级与回滚：

1. 下载目标版本并校验 `SHA256SUMS`。这一步旧版本照常运行；失败时直接退出，不改动任何文件。
2. 停止服务。
3. 以 `pikalot` 用户执行新版本程序的 `pikalot-master migrate --check --config <配置文件>`，判断主库与资源历史库是否有待执行的迁移。有待执行迁移时先检查备份目录所在分区的可用空间不小于待备份文件总大小，再把有待执行迁移的数据库文件连同存在的 `-wal`、`-shm` 文件复制到备份目录；备份文件权限为 `0600`、属主为 `pikalot`。空间不足或复制失败时放弃升级，启动旧版本并以 1 退出。没有待执行迁移时不备份。备份目录内记录升级前与目标版本号。
4. 保留旧程序，换上新程序。有待执行迁移时先以 `pikalot` 用户运行 `pikalot-master migrate --config <配置文件>`，等待它结束（不限时）；失败时按第 6 步处理。然后启动服务。
5. 健康检查：30 秒内服务处于运行状态，且 `GET http://127.0.0.1:<面板端口>/api/v1/health` 返回 200（[api.md](api.md) API07）。面板端口由以 `pikalot` 用户执行的 `pikalot-master panel-port --config <配置文件>` 取得；该子命令只读主库，向标准输出打印端口号。不从日志中解析端口。
6. 检查失败：停止服务，换回旧程序；本次备份过数据库时，删除当前的数据库文件及其 `-wal`、`-shm`，再把备份复制回原位并恢复属主 `pikalot`、权限 `0600`。启动旧版本，以 1 退出并输出新版本的最近日志位置。
7. 检查通过：删除旧程序。备份目录只保留最近一次备份，下一次需要备份时覆盖。

升级成功之后发现的问题，脚本不自动恢复数据库，也没有单独的回退命令。

**升级成功后回退**（手动执行）：该次升级做过数据库备份时（备份记录的目标版本是当前版本），先停止服务，删除当前数据库文件及其 `-wal`、`-shm`，把备份复制回原位并恢复属主 `pikalot`、权限 `0600`，再执行 `upgrade master --version <旧版本>`；升级之后写入的数据会丢失。该次升级没有做备份时，直接执行 `upgrade master --version <旧版本>`。备份记录的版本对不上时不得用它恢复。

主控启动满 60 秒后才向节点下发协议升级指令（dev-master.md M23），健康检查在此之前结束。

节点端（`upgrade agent`）：下载并校验，停止服务，保留旧程序，换上新程序并启动；30 秒内服务进程退出视为启动失败，换回旧程序并启动，以 1 退出。

### 4.2 安装位置与服务

| 项目 | 主控（Linux） | 节点端（Linux） |
| --- | --- | --- |
| 程序目录 | `/opt/pikalot/master`（含 nexttrace） | `/opt/pikalot/agent` |
| 配置文件 | `/etc/pikalot/master.toml` | `/etc/pikalot/agent.toml` |
| 数据目录 | `/var/lib/pikalot/master`（`--data-dir` 可改） | — |
| 备份目录 | `<数据目录>/backup` | — |
| systemd / OpenRC 服务 | `pikalot-master` | `pikalot-agent` |
| 运行用户 | `pikalot`（系统用户，不可登录；服务授予 `CAP_NET_BIND_SERVICE`）；`init`、`migrate`、`migrate --check`、`serve` 均以该用户执行 | `root` |
| 日志 | systemd 使用 journald，OpenRC 使用 `/var/log/pikalot-master.log` | systemd 使用 journald，OpenRC 使用 `/var/log/pikalot-agent.log` |

- 服务单元：主控 `ExecStart` 为程序目录中的 `pikalot-master serve --config /etc/pikalot/master.toml`，`Restart=on-failure`；节点端 `ExecStart=/opt/pikalot/agent/pikalot-agent`，`Restart=always`。两者 `RestartSec=5`，`After=network-online.target` 且 `Wants=network-online.target`，开机自启。Windows 节点端服务的启动命令为 `pikalot-agent.exe service`。
- `uninstall --purge` 删除所卸载组件的程序目录、配置文件与数据目录。两个组件都卸载并清除后删除空的 `/etc/pikalot`；`pikalot` 用户随主控清除。
- 后台远程卸载节点端（API25，[dev-agent.md](dev-agent.md) §9.4）的范围同 `uninstall agent --purge`。
- Windows 节点端位置见 §3；日志写入配置与密钥目录下的 `logs` 子目录，单个文件上限 10 MiB，保留 5 个。

## 5. 后台安装命令

后台生成的节点安装命令从 GitHub Raw 的 main 分支下载独立管理脚本至管理目录，通过节点端无头参数安装主控配套的节点端二进制版本（`--version`；开发版另带 `--channel dev`）。`--server` 与 `--tls` 取自系统设置中的节点对接地址与节点是否使用 TLS，连接密钥经环境变量传入。修改这两项设置后，已安装节点按连接设置迁移流程更新（[architecture.md](architecture.md) §4.4）；之后生成的命令使用最新设置。安装命令分 Linux 与 Windows 两项：Linux 命令调用 `pikalot.sh`，Windows 命令调用 `pikalot.ps1`，参数与环境变量相同。

## 6. 任务

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| S01 | 框架与参数解析 | §2–§4 的模式判定与退出码；§2 的 `start`、`stop`、`restart`、`status`（`--json`）、`logs`（`--lines`、`--follow`），以及 `config master`、`config agent`（查看时密钥打码）。`config master` 调用 [dev-master.md](dev-master.md) M22 的 `set-connection`；`config agent` 修改节点端本机配置，键见 [dev-agent.md](dev-agent.md) §6.1。验收：`status master` 显示 `pikalot-master --version` 的各项；`config` 输出中的密钥为打码值 | P1 | 进行中 |
| S02 | 节点端安装与卸载 | §3 节点端参数：密钥经环境变量或文件传入；不带禁用项时远程能力可用，带禁用项时对应能力被拒绝。在干净 Debian 与 Ubuntu 上验证 | P1 | 进行中 |
| S03 | 主控安装与卸载 | 在干净 Debian 与 Ubuntu 上验证，含首个管理员；端口、节点对接地址、TLS 的交互询问（TLS 默认“否”，直接回车即不使用 TLS）与无头参数；无头模式缺 `--agent-address` 时报出参数名并以 2 退出；nexttrace 按 §4 安装，主控服务用户能用它查到公网 IP 的地区；卸载主控后该文件一并删除；安装后目录、配置与数据库的属主与权限按 §3 中 Linux 主控安装的步骤，`init` 以 `pikalot` 用户完成 | P1 | 进行中 |
| S04 | 升级与回滚 | 按 §4.1 实现。验收：模拟启动失败时回滚；带数据库迁移的版本启动失败后，程序与数据库都恢复到升级前且旧版本能启动；磁盘空间不足时放弃升级且旧版本继续运行；不带迁移的版本不产生备份；回滚时备份复制回原位后属主为 `pikalot`、权限为 `0600` | P2 | 进行中 |
| S06 | 交互菜单 | 与无头模式共用实现；“是否使用 TLS”询问默认“否”，直接回车即不使用 TLS | P1 | 进行中 |
| S07 | Windows 节点端脚本 | `pikalot.ps1` 的节点端安装、升级、卸载、启停、状态、日志、配置与交互菜单，参数、退出码与 Linux 节点端一致（§3 Windows 节点端）；在 Windows 10 与 Windows Server 2016 上验证；脚本由仓库 Raw 独立分发，二进制发布资产包含 `pikalot-agent-windows-amd64.zip` | P1 | 进行中 |
| S08 | 管理脚本骨架 | `script/pikalot.sh` 与 `script/pikalot.ps1` 只含入口与注释，不含任何子命令（子命令由 S01 起实现）；`pikalot.ps1` 按 `.gitattributes` 保存为 CRLF。与 M25、N18、N19、F13 同批提交（[dev-master.md](dev-master.md) §3.1）。验收：`shellcheck script/*.sh` 通过；PSScriptAnalyzer 1.25.0（Error 级别）无错误，即 ci.yml 的两个静态检查步骤通过 | P1 | 进行中 |
