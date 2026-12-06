#!/usr/bin/env bash
# 在线获取管理命令，完整校验后在内存中执行，保留终端输入。
set -euo pipefail
url='https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh'
prefix=''
proxy=''
args=()
while (( $# )); do
    if [[ "$1" == --proxy ]]; then
        if [[ -n "$proxy" || $# -lt 2 || ! "$2" =~ ^(https://)?[a-zA-Z0-9][a-zA-Z0-9.-]*(:[0-9]+)?(/[a-zA-Z0-9._~/-]*)?$ ]]; then
            printf '%s\n' '--proxy 需要一个 HTTPS 镜像域名或 URL，且只能指定一次。' >&2
            exit 2
        fi
        proxy="$2"
        shift 2
    else
        args+=("$1")
        shift
    fi
done
set -- "${args[@]}"
if [[ -n "$proxy" && "${1:-}" != install && "${1:-}" != upgrade ]]; then
    printf '%s\n' '--proxy 仅适用于 install 和 upgrade。' >&2
    exit 2
fi
configured_github_mirrors() {
    local component="${1:-}" mirrors
    if [[ -v PIKALOT_GITHUB_MIRRORS ]]; then
        printf '%s\n' "$PIKALOT_GITHUB_MIRRORS"
    elif [[ "$component" == master && -x /opt/pikalot/master/pikalot-master ]] &&
        mirrors="$(/opt/pikalot/master/pikalot-master github-mirrors --config /etc/pikalot/master.toml 2>/dev/null)"; then
        printf '%s\n' "$mirrors"
    elif [[ "$component" == agent && -f /etc/pikalot/agent.toml ]] &&
        grep -Eq '^[[:space:]]*github_mirrors[[:space:]]*=' /etc/pikalot/agent.toml; then
        awk '/^[[:space:]]*github_mirrors[[:space:]]*=/ {
            while (match($0, /"https:\/\/[^"\\]*(\\.[^"\\]*)*"/)) {
                print substr($0, RSTART + 1, RLENGTH - 2)
                $0 = substr($0, RSTART + RLENGTH)
            }
            exit
        }' /etc/pikalot/agent.toml
    else
        printf '%s\n' 'https://gh-proxy.org/'
    fi
}
prefixes=('')
if [[ -n "$proxy" ]]; then
    prefix="https://${proxy#https://}"
    prefixes=("${prefix%/}/")
elif trace=$(curl -fsSL --connect-timeout 3 --max-time 5 https://blog.cloudflare.com/cdn-cgi/trace); then
    if grep -Fxq 'loc=CN' <<< "$trace"; then
        mapfile -t prefixes < <(configured_github_mirrors "${2:-}")
        if (( ${#prefixes[@]} == 0 )); then prefixes=(''); fi
    fi
else
    printf '%s\n' '无法判断公网 IP 地区，直接访问 GitHub。' >&2
fi
loaded=0
for prefix in "${prefixes[@]}"; do
    if code=$(curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 --max-time 30 -H 'Cache-Control: no-cache' -- "${prefix}${url}") &&
        [[ "$code" == *$'\n# Linux 管理脚本入口。\n'* ]] && printf '%s\n' "$code" | /bin/bash -n; then
        loaded=1
        break
    fi
done
if (( loaded == 0 )); then
    printf '%s\n' '管理脚本下载或校验失败' >&2
    exit 4
fi
# shellcheck disable=SC1090
source <(printf '%s\n' "$code")
# shellcheck disable=SC2034
GITHUB_PROXY_PREFIX="$prefix"
# shellcheck disable=SC2034
GITHUB_PROXY_PREFIXES=("${prefixes[@]}")
# shellcheck disable=SC2034
GITHUB_PROXY_READY=1
main "$@"
