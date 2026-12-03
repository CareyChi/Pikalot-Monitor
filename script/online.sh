#!/usr/bin/env bash
# 在线获取管理命令，完整校验后在内存中执行，保留终端输入。
set -euo pipefail
url='https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh'
prefix=''
if trace=$(curl -fsSL --connect-timeout 3 --max-time 5 https://blog.cloudflare.com/cdn-cgi/trace); then
    if grep -Fxq 'loc=CN' <<< "$trace"; then prefix='https://gh-proxy.org/'; fi
else
    printf '%s\n' '无法判断公网 IP 地区，直接访问 GitHub。' >&2
fi
if ! code=$(curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 30 -H 'Cache-Control: no-cache' -- "${prefix}${url}") ||
    [[ "$code" != *$'\n# Linux 管理脚本入口。\n'* ]] || ! printf '%s\n' "$code" | /bin/bash -n; then
    printf '%s\n' '管理脚本下载或校验失败' >&2
    exit 4
fi
# shellcheck disable=SC1090
source <(printf '%s\n' "$code")
# shellcheck disable=SC2034
GITHUB_PROXY_PREFIX="$prefix"
# shellcheck disable=SC2034
GITHUB_PROXY_READY=1
main "$@"
