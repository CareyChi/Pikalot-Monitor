# 管理脚本

`script/pikalot.sh` 是唯一的安装与管理入口。组件只有两个：**主控**（`master`，网页内嵌其中，随主控一起安装、升级、卸载，不单独列出）与**节点端**（`agent`）。二者可装在同一台主机。

## 1. 环境

- Linux（systemd），`x86_64` 与 `aarch64`；Bash 4 及以上。
- 需要 root。依赖 `curl`、`tar`、`sha256sum`；缺失时列出名称并退出。

## 2. 用法

```
pikalot.sh                                   交互菜单（仅终端）
pikalot.sh <命令> <master|agent> [参数]      无头调用
```

| 命令 | master | agent | 说明 |
| --- | --- | --- | --- |
| `install` | ✓ | ✓ | 下载、校验、安装、注册服务、启动 |
| `upgrade` | ✓ | ✓ | 保留配置与数据；启动失败回滚旧版本 |
| `uninstall` | ✓ | ✓ | 默认保留配置与数据，`--purge` 删除 |
| `start` / `stop` / `restart` | ✓ | ✓ | |
| `status` | ✓ | ✓ | 版本、服务状态；支持 `--json` |
| `logs` | ✓ | ✓ | `--lines N`、`--follow` |
| `config` | ✓ | ✓ | 查看（密钥打码）与修改配置项 |
| `backup` / `restore` | ✓ | — | 数据库与配置的一致性备份与恢复 |
| `reset-password` | ✓ | — | 重置管理员密码 |

交互菜单按“主控”“节点端”两组列出上述命令，最终调用与无头模式相同的函数。

## 3. 参数

通用：`--version <版本>`、`--channel stable|dev`（默认 `stable`）、`--yes`、`--non-interactive`、`--download-base <URL>`（镜像）、`--local <目录>`（离线安装，仍校验 SHA-256）。

主控安装：`--listen`（默认 `127.0.0.1:8008`）、`--data-dir`、`--site-name`、`--admin-user`、`--admin-password-file`。未提供密码时随机生成，仅在安装结束时打印一次。

节点端安装：

| 参数 | 说明 |
| --- | --- |
| `--server <wss://…>` | 必填 |
| `--enroll-token-file <文件>` 或 `--enroll-token <值>` | 必填其一；也可用环境变量 `PIKALOT_ENROLL_TOKEN` |
| `--name` | 初始节点名 |
| `--nic <名称,…>` | 只统计指定网卡 |
| `--allow-exec`、`--allow-terminal`、`--allow-file`、`--allow-nat`、`--allow-update` | 逐项开启远程能力，默认全部关闭 |
| `--insecure-plaintext` | 允许 `ws://` |

## 4. 行为要求

- 带命令调用即为无头模式。无头模式、无终端或指定 `--non-interactive` 时**不读取任何输入**；缺少必填参数时报出参数名并退出。
- 卸载与 `--purge` 在无头模式下必须带 `--yes`。
- 退出码：0 成功；1 执行失败；2 参数错误；3 环境不满足；4 校验失败。
- 重复 `install` 已安装组件时报告现状并退出 1，提示用 `upgrade`。
- 下载后先校验 `SHA256SUMS`，通过后才解包与替换。临时文件用 `mktemp`，退出时清理。
- 开发版标签含 `+`，拼接下载地址时编码为 `%2B`。
- `stable` 取最新正式版，`dev` 取最新预发布。
- 服务以专用低权限用户运行；节点端仅在启用大包探测时授予 `CAP_NET_RAW`，开启远程控制能力时按所需权限运行并在安装输出中注明。
- 配置与令牌文件权限 `0600`。令牌与密码不写日志，不回显。
- 单独卸载一个组件不影响同机的另一个。
- 脚本不修改防火墙与反向代理。主控安装结束时输出反向代理要点：`/data/` 可缓存、`/api/` 与节点接入路径不缓存且支持 WebSocket。
- 通过 `shellcheck`；脚本使用 LF 换行。

示例：

```bash
./pikalot.sh install master --site-name "My Monitor" --non-interactive
PIKALOT_ENROLL_TOKEN=... ./pikalot.sh install agent --server wss://monitor.example.com --nic eth0 --non-interactive
./pikalot.sh uninstall agent --yes
```

## 5. 后台安装命令

后台生成的节点安装命令使用固定版本的脚本下载地址与节点端无头参数，令牌经环境变量传入。生成时可勾选远程能力，默认不勾选。

## 6. 任务

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| S01 | 框架与参数解析 | §2–§4 的模式判定与退出码 | P1 | 未开始 |
| S02 | 节点端安装与卸载 | 在干净 Debian 与 Ubuntu 上验证 | P1 | 未开始 |
| S03 | 主控安装与卸载 | 同上，含首个管理员 | P1 | 未开始 |
| S04 | 升级与回滚 | 模拟启动失败时回滚 | P2 | 未开始 |
| S05 | 备份、恢复、重置密码 | 依赖 M21 | P3 | 未开始 |
| S06 | 交互菜单 | 与无头模式共用实现 | P2 | 未开始 |
