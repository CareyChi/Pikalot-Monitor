#!/usr/bin/env bash
# Linux 管理脚本入口。
set -euo pipefail

readonly EXIT_OK=0
readonly EXIT_FAIL=1
readonly EXIT_ARG=2
readonly EXIT_ENV=3
readonly EXIT_VERIFY=4

readonly REPO_URL="https://github.com/CareyChi/Pikalot-Monitor"
readonly REPO_API_URL="https://api.github.com/repos/CareyChi/Pikalot-Monitor"
GITHUB_PROXY_PREFIX=""
GITHUB_PROXY_PREFIXES=('')
GITHUB_PROXY_READY=0

readonly OPT_BASE_DIR="/opt/pikalot"
readonly ETC_BASE_DIR="/etc/pikalot"
readonly VAR_BASE_DIR="/var/lib/pikalot"
readonly MANAGER_DIR="${OPT_BASE_DIR}/manager"
readonly MANAGER_SCRIPT="${MANAGER_DIR}/pikalot.sh"
readonly PIKA_COMMAND="/usr/local/bin/pika"

readonly MASTER_BIN_DIR="${OPT_BASE_DIR}/master"
readonly MASTER_BIN="${MASTER_BIN_DIR}/pikalot-master"
readonly MASTER_CONFIG="${ETC_BASE_DIR}/master.toml"
readonly MASTER_DEFAULT_DATA_DIR="${VAR_BASE_DIR}/master"
readonly MASTER_SERVICE="pikalot-master"
INIT_SYSTEM=systemd
if [[ ! -d /run/systemd/system && ( -f /etc/alpine-release || -x /sbin/openrc-run ) ]]; then
    INIT_SYSTEM=openrc
fi
readonly INIT_SYSTEM
if [[ "$INIT_SYSTEM" == openrc ]]; then
    readonly MASTER_UNIT="/etc/init.d/${MASTER_SERVICE}"
else
    readonly MASTER_UNIT="/etc/systemd/system/${MASTER_SERVICE}.service"
fi
readonly MASTER_USER="pikalot"
readonly MASTER_UPDATE_DIR="${OPT_BASE_DIR}/master-update"
readonly MASTER_UPDATE_UNIT="/etc/systemd/system/pikalot-master-update"

readonly NEXTTRACE_BIN="${MASTER_BIN_DIR}/nexttrace"
readonly NEXTTRACE_VERSION="v1.7.6"
readonly NEXTTRACE_URL_BASE="https://github.com/nxtrace/NTrace-core/releases/download/${NEXTTRACE_VERSION}"
readonly NEXTTRACE_SHA256_AMD64="3868c8190c961b534b8f2d0ed528796fc48d46a818ee5268fe2dfc6aa44b3a5e"
readonly NEXTTRACE_SHA256_ARM64="e4c4e818f6cebf8d8ee3df3976a304c8bac2bb3bea3160a23fd5bce18095c9e6"

readonly AGENT_BIN_DIR="${OPT_BASE_DIR}/agent"
readonly AGENT_BIN="${AGENT_BIN_DIR}/pikalot-agent"
readonly AGENT_CONFIG="${ETC_BASE_DIR}/agent.toml"
readonly AGENT_SERVICE="pikalot-agent"
if [[ "$INIT_SYSTEM" == openrc ]]; then
    readonly AGENT_UNIT="/etc/init.d/${AGENT_SERVICE}"
else
    readonly AGENT_UNIT="/etc/systemd/system/${AGENT_SERVICE}.service"
fi
readonly OPENRC_UPDATE_UNIT="/etc/init.d/pikalot-master-update"
readonly OPENRC_LOG_DIR="/var/log"

TMP_FILES=()
TMP_DIRS=()

cleanup() {
    local f d
    for f in ${TMP_FILES[@]+"${TMP_FILES[@]}"}; do
        rm -f -- "$f"
    done
    for d in ${TMP_DIRS[@]+"${TMP_DIRS[@]}"}; do
        rm -rf -- "$d"
    done
}

trap cleanup EXIT

err() {
    printf '%s\n' "$*" >&2
}

die() {
    local code="$1"
    shift
    err "$*"
    exit "$code"
}

check_bash_version() {
    if (( BASH_VERSINFO[0] < 4 )); then
        die "$EXIT_ENV" "需要 Bash 4 及以上版本"
    fi
}

check_root() {
    local uid
    uid="$(id -u)"
    if [[ "$uid" != "0" ]]; then
        die "$EXIT_ENV" "需要 root 权限运行"
    fi
}

check_command() {
    local cmd="$1"
    if ! command -v "$cmd" >/dev/null 2>&1; then
        die "$EXIT_ENV" "缺少依赖命令: ${cmd}"
    fi
}

check_commands() {
    local -a missing=()
    local cmd
    for cmd in "$@"; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            missing+=("$cmd")
        fi
    done
    if (( ${#missing[@]} > 0 )); then
        local IFS=' '
        die "$EXIT_ENV" "缺少依赖命令: ${missing[*]}"
    fi
}

check_linux_os() {
    local os
    os="$(uname -s)"
    if [[ "$os" != "Linux" ]]; then
        die "$EXIT_ENV" "不支持当前操作系统: ${os}（仅支持 Linux）"
    fi
}

write_manager_launcher() {
    local target="$1" candidate
    candidate="$(mktemp "${target%/*}/.pika.XXXXXX")" || return 1
    TMP_FILES+=("$candidate")
    if [[ "$target" == "$PIKA_COMMAND" ]]; then
        {
            printf '#!/bin/bash\n# Pikalot manager launcher\n'
            printf 'if [[ -x %q ]]; then exec %q manage "$@"; fi\n' "$MASTER_BIN" "$MASTER_BIN"
            printf 'if [[ -x %q ]]; then exec %q manage "$@"; fi\n' "$AGENT_BIN" "$AGENT_BIN"
            printf 'printf "Pikalot 未安装。\\n" >&2\nexit 1\n'
        } > "$candidate" || return 1
    else
        cat > "$candidate" <<'PIKALOT_ONLINE' || return 1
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
    elif [[ "$component" == agent && -f /etc/pikalot/update-policy ]]; then
        awk 'NR > 1 && /^https:\/\//' /etc/pikalot/update-policy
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
PIKALOT_ONLINE
    fi
    if [[ ! -f "$target" ]] || ! cmp -s -- "$candidate" "$target"; then
        chmod 0755 -- "$candidate" && mv -fT -- "$candidate" "$target" || return 1
    fi
}

sync_manager_entry() {
    if [[ -x "$MASTER_BIN" || -x "$AGENT_BIN" ]]; then
        install -d -o root -g root -m 0755 -- "${PIKA_COMMAND%/*}" || return 1
        if [[ -e "$PIKA_COMMAND" || -L "$PIKA_COMMAND" ]] &&
            ! grep -Fxq '# Pikalot manager launcher' "$PIKA_COMMAND"; then
            err "$PIKA_COMMAND 已被其他程序占用"
            return 1
        fi
        write_manager_launcher "$PIKA_COMMAND" || return 1
    elif [[ -f "$PIKA_COMMAND" ]] && grep -Fxq '# Pikalot manager launcher' "$PIKA_COMMAND"; then
        rm -f -- "$PIKA_COMMAND" || return 1
    fi
    rm -f -- "$MANAGER_SCRIPT" || return 1
    if [[ -d "$MANAGER_DIR" ]]; then
        rmdir -- "$MANAGER_DIR" 2>/dev/null || true
    fi
}

configured_github_mirrors() {
    local component="${1:-}" mirrors
    if [[ -v PIKALOT_GITHUB_MIRRORS ]]; then
        printf '%s\n' "$PIKALOT_GITHUB_MIRRORS"
    elif [[ "$component" == master && -x /opt/pikalot/master/pikalot-master ]] &&
        mirrors="$(/opt/pikalot/master/pikalot-master github-mirrors --config /etc/pikalot/master.toml 2>/dev/null)"; then
        printf '%s\n' "$mirrors"
    elif [[ "$component" == agent && -f /etc/pikalot/update-policy ]]; then
        awk 'NR > 1 && /^https:\/\//' /etc/pikalot/update-policy
    else
        printf '%s\n' 'https://gh-proxy.org/'
    fi
}

configure_github_proxy() {
    local trace
    GITHUB_PROXY_PREFIX=""
    GITHUB_PROXY_PREFIXES=('')
    if ! trace="$(curl -fsSL --connect-timeout 3 --max-time 5 -- https://blog.cloudflare.com/cdn-cgi/trace)"; then
        err "无法判断公网 IP 地区，直接访问 GitHub。"
        return
    fi
    if grep -Fxq 'loc=CN' <<< "$trace"; then
        mapfile -t GITHUB_PROXY_PREFIXES < <(configured_github_mirrors "${1:-}")
        if (( ${#GITHUB_PROXY_PREFIXES[@]} == 0 )); then GITHUB_PROXY_PREFIXES=(''); fi
        GITHUB_PROXY_PREFIX="${GITHUB_PROXY_PREFIXES[0]}"
    fi
}
github_curl() {
    local url="${!#}" prefix output
    local -a options=("${@:1:$#-1}")
    for prefix in "${GITHUB_PROXY_PREFIXES[@]}"; do
        if output=$(curl "${options[@]}" --connect-timeout 10 --max-time 600 "${prefix}${url}"); then
            printf '%s' "$output"
            return 0
        fi
    done
    return 1
}

check_service_commands() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        check_commands rc-service rc-update supervise-daemon
    else
        check_command systemctl
    fi
}

prepare_linux_install() {
    if [[ -f /etc/alpine-release ]]; then
        local -a packages=(bash curl ca-certificates coreutils flock) missing=()
        local package
        if [[ "$1" == master ]]; then packages+=(runuser); fi
        for package in "${packages[@]}"; do
            apk info -e "$package" >/dev/null 2>&1 || missing+=("$package")
        done
        if (( ${#missing[@]} )); then
            apk add --no-cache "${missing[@]}" || die "$EXIT_ENV" "安装 Alpine Linux 依赖失败"
        fi
    fi
    check_service_commands
}

service_registered() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        rc-service --exists "$1"
    else
        systemctl cat "$1.service" >/dev/null 2>&1
    fi
}

service_active() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        rc-service "$1" status >/dev/null 2>&1
    else
        systemctl is-active --quiet "$1"
    fi
}

service_action() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        rc-service "$2" "$1"
    else
        systemctl "$1" "$2"
    fi
}

service_reload() {
    if [[ "$INIT_SYSTEM" == systemd ]]; then
        systemctl daemon-reload
    fi
}

service_enable() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        rc-update add "$1" default && service_action start "$1"
    else
        systemctl enable --now "$1"
    fi
}

service_disable() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        local result=0
        service_action stop "$1" || result=1
        if [[ -L "/etc/runlevels/default/$1" ]]; then rc-update del "$1" default || result=1; fi
        return "$result"
    else
        systemctl disable --now "$1"
    fi
}

service_unit_mode() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then printf '0755'; else printf '0644'; fi
}

create_master_user() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        addgroup -S "$MASTER_USER" || return 1
        if ! adduser -S -D -H -s /sbin/nologin -G "$MASTER_USER" "$MASTER_USER"; then
            delgroup "$MASTER_USER"
            return 1
        fi
    else
        useradd --system --no-create-home --shell /usr/sbin/nologin "$MASTER_USER"
    fi
}

delete_master_user() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        deluser "$MASTER_USER" || return 1
        if grep -q "^$MASTER_USER:" /etc/group; then delgroup "$MASTER_USER"; fi
    else
        userdel "$MASTER_USER"
    fi
}

service_log_hint() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        printf '日志：%s/%s.log\n' "$OPENRC_LOG_DIR" "$1"
    else
        printf '日志：journalctl -u %s -n 50\n' "$1"
    fi
}

detect_arch() {
    local machine
    machine="$(uname -m)"
    case "$machine" in
        x86_64)  printf 'amd64' ;;
        aarch64) printf 'arm64' ;;
        *)       die "$EXIT_ENV" "不支持当前架构: ${machine}（仅支持 x86_64、aarch64）" ;;
    esac
}

nexttrace_sha256_for_arch() {
    case "$1" in
        amd64) printf '%s' "$NEXTTRACE_SHA256_AMD64" ;;
        arm64) printf '%s' "$NEXTTRACE_SHA256_ARM64" ;;
        *)     die "$EXIT_ENV" "不支持的 nexttrace 架构: $1" ;;
    esac
}

component_service_name() {
    case "$1" in
        master) printf '%s' "$MASTER_SERVICE" ;;
        agent)  printf '%s' "$AGENT_SERVICE" ;;
    esac
}

component_bin_dir() {
    case "$1" in
        master) printf '%s' "$MASTER_BIN_DIR" ;;
        agent)  printf '%s' "$AGENT_BIN_DIR" ;;
    esac
}

component_unit_path() {
    case "$1" in
        master) printf '%s' "$MASTER_UNIT" ;;
        agent)  printf '%s' "$AGENT_UNIT" ;;
    esac
}

is_component_installed() {
    local component="$1"
    local bin_dir unit_path service_name
    bin_dir="$(component_bin_dir "$component")"
    unit_path="$(component_unit_path "$component")"
    service_name="$(component_service_name "$component")"

    if [[ -d "$bin_dir" || -f "$unit_path" ]]; then
        return 0
    fi
    if service_registered "$service_name" >/dev/null 2>&1; then
        return 0
    fi
    return 1
}

run_as_master_user() {
    check_command runuser
    runuser -u "$MASTER_USER" -- "$@"
}

json_escape() {
    local s="$1"
    s="${s//\\/\\\\}"
    s="${s//\"/\\\"}"
    s="${s//$'\n'/\\n}"
    s="${s//$'\r'/\\r}"
    s="${s//$'\t'/\\t}"
    printf '%s' "$s"
}

json_str_or_null() {
    if [[ -z "${1+x}" || "$1" == "" ]]; then
        printf 'null'
    else
        printf '"%s"' "$(json_escape "$1")"
    fi
}

validate_port() {
    local port="$1"
    if [[ ! "$port" =~ ^[0-9]+$ ]]; then
        return 1
    fi
    if (( 10#$port < 1 || 10#$port > 65535 )); then
        return 1
    fi
    return 0
}

validate_endpoint() {
    local addr="$1"
    if [[ "$addr" != *:* ]]; then
        return 1
    fi
    local host="${addr%:*}"
    local port="${addr##*:}"
    if [[ -z "$host" ]] || ! validate_port "$port"; then
        return 1
    fi
    if [[ "$host" == \[*\] ]]; then
        local ipv6="${host#[}"
        ipv6="${ipv6%]}"
        if [[ -z "$ipv6" || "$ipv6" != *:* || "$ipv6" == *:::* ]]; then
            return 1
        fi
        if [[ ! "$ipv6" =~ ^[0-9a-fA-F:]+$ ]]; then
            return 1
        fi
        return 0
    fi
    if [[ "$host" == *:* || "$host" == *\[* || "$host" == *\]* ]]; then
        return 1
    fi
    local trimmed="${host%.}"
    if [[ -z "$trimmed" || "$trimmed" == .* || "$trimmed" == *. || "$trimmed" == *..* ]]; then
        return 1
    fi
    local IFS='.'
    local -a labels=()
    read -r -a labels <<< "$trimmed"
    local label
    for label in "${labels[@]}"; do
        if [[ -z "$label" ]] || (( ${#label} > 63 )); then
            return 1
        fi
        if [[ ! "$label" =~ ^[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?$ ]]; then
            return 1
        fi
    done
    return 0
}

validate_bool() {
    [[ "$1" == "true" || "$1" == "false" ]]
}

validate_uint() {
    [[ "$1" =~ ^[0-9]+$ ]]
}

validate_uuid() {
    [[ "$1" =~ ^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$ ]]
}

toml_quote_string() {
    local s="$1"
    s="${s//\\/\\\\}"
    s="${s//\"/\\\"}"
    printf '"%s"' "$s"
}

print_masked_toml() {
    local file="$1"
    local line indent key lower_key
    while IFS= read -r line || [[ -n "$line" ]]; do
        if [[ "$line" =~ ^([[:space:]]*)([A-Za-z0-9_.-]+)[[:space:]]*= ]]; then
            indent="${BASH_REMATCH[1]}"
            key="${BASH_REMATCH[2]}"
            lower_key="${key,,}"
            if [[ "$lower_key" == *secret* || "$lower_key" == *password* || "$lower_key" == *token* ]]; then
                printf '%s%s = "******"\n' "$indent" "$key"
                continue
            fi
        fi
        printf '%s\n' "$line"
    done < "$file"
}

cmd_service_action() {
    local action="$1"
    local component="$2"
    check_root
    check_service_commands

    if ! is_component_installed "$component"; then
        die "$EXIT_FAIL" "${component} 未安装"
    fi

    local service_name
    service_name="$(component_service_name "$component")"
    if ! service_action "$action" "$service_name"; then
        die "$EXIT_FAIL" "执行 ${action} ${service_name} 失败"
    fi
}

cmd_status() {
    local component="$1"
    local json_mode="$2"
    check_root
    check_service_commands

    local installed="false"
    local service_state="not_installed"
    local service_name
    service_name="$(component_service_name "$component")"

    if is_component_installed "$component"; then
        installed="true"
        if service_active "$service_name"; then
            service_state="running"
        else
            service_state="stopped"
        fi
    fi

    if [[ "$component" == "agent" ]]; then
        local version=""
        if [[ "$installed" == "true" && -x "$AGENT_BIN" ]]; then
            local ver_out=""
            if ver_out="$("$AGENT_BIN" --version 2>/dev/null)"; then
                ver_out="${ver_out%%$'\n'*}"
                ver_out="${ver_out%$'\r'}"
                version="${ver_out#pikalot-agent }"
            fi
        fi

        if [[ "$json_mode" == "1" ]]; then
            printf '{"component":"agent","installed":%s,"version":%s,"service":"%s"}\n' \
                "$installed" \
                "$(json_str_or_null "$version")" \
                "$service_state"
        else
            printf '组件: agent\n'
            printf '安装状态: %s\n' "$( [[ "$installed" == "true" ]] && printf '已安装' || printf '未安装' )"
            printf '服务状态: %s\n' "$service_state"
            printf '版本: %s\n' "${version:--}"
        fi
        return "$EXIT_OK"
    fi

    local version="" web_version="" protocol_version=""
    if [[ "$installed" == "true" && -x "$MASTER_BIN" ]]; then
        local ver_out="" line=""
        if ver_out="$("$MASTER_BIN" --version 2>/dev/null)"; then
            while IFS= read -r line; do
                line="${line%$'\r'}"
                case "$line" in
                    "主控版本: "*)       version="${line#主控版本: }" ;;
                    "网页版本: "*)       web_version="${line#网页版本: }" ;;
                    "协议版本: "*)       protocol_version="${line#协议版本: }" ;;
                esac
            done <<< "$ver_out"
        fi
    fi

    if [[ "$json_mode" == "1" ]]; then
        printf '{"component":"master","installed":%s,"version":%s,"service":"%s","web_version":%s,"protocol_version":%s}\n' \
            "$installed" \
            "$(json_str_or_null "$version")" \
            "$service_state" \
            "$(json_str_or_null "$web_version")" \
            "$(json_str_or_null "$protocol_version")"
    else
        printf '组件: master\n'
        printf '安装状态: %s\n' "$( [[ "$installed" == "true" ]] && printf '已安装' || printf '未安装' )"
        printf '服务状态: %s\n' "$service_state"
        printf '主控版本: %s\n' "${version:--}"
        printf '网页版本: %s\n' "${web_version:--}"
        printf '协议版本: %s\n' "${protocol_version:--}"
    fi
}

cmd_logs() {
    local component="$1"
    local lines="$2"
    local follow="$3"
    check_root
    check_service_commands

    if ! is_component_installed "$component"; then
        die "$EXIT_FAIL" "${component} 未安装"
    fi

    local service_name
    service_name="$(component_service_name "$component")"
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        local -a args=(-n "${lines:-10}")
        [[ "$follow" != 1 ]] || args+=(-f)
        tail "${args[@]}" -- "$OPENRC_LOG_DIR/$service_name.log" ||
            die "$EXIT_FAIL" "读取 ${service_name} 日志失败"
        return
    fi
    check_command journalctl
    local -a jargs=(-u "$service_name" --no-pager)
    if [[ -n "$lines" ]]; then
        jargs+=(-n "$lines")
    fi
    if [[ "$follow" == "1" ]]; then
        jargs+=(-f)
    fi

    if ! journalctl "${jargs[@]}"; then
        die "$EXIT_FAIL" "读取 ${service_name} 日志失败"
    fi
}

cmd_config_master_show() {
    check_root
    if [[ ! -f "$MASTER_CONFIG" ]]; then
        die "$EXIT_FAIL" "主控配置文件不存在: ${MASTER_CONFIG}"
    fi
    print_masked_toml "$MASTER_CONFIG"
}

cmd_config_master_set() {
    local port="$1"
    local agent_address="$2"
    local agent_tls="$3"

    check_root
    check_service_commands

    if ! is_component_installed master; then
        die "$EXIT_FAIL" "master 未安装"
    fi
    if [[ ! -x "$MASTER_BIN" ]]; then
        die "$EXIT_FAIL" "主控程序不存在或不可执行: ${MASTER_BIN}"
    fi
    if [[ ! -f "$MASTER_CONFIG" ]]; then
        die "$EXIT_FAIL" "主控配置文件不存在: ${MASTER_CONFIG}"
    fi

    local -a args=("$MASTER_BIN" set-connection --config "$MASTER_CONFIG")
    if [[ -n "$port" ]]; then
        args+=(--port "$port")
    fi
    if [[ -n "$agent_address" ]]; then
        args+=(--agent-address "$agent_address")
    fi
    if [[ "$agent_tls" == "true" ]]; then
        args+=(--agent-tls)
    elif [[ "$agent_tls" == "false" ]]; then
        args+=(--no-agent-tls)
    fi

    if ! run_as_master_user "${args[@]}"; then
        die "$EXIT_FAIL" "修改主控连接设置失败"
    fi
    if ! service_action restart "$MASTER_SERVICE"; then
        die "$EXIT_FAIL" "主控连接设置已写入，但重启 ${MASTER_SERVICE} 失败"
    fi
}

format_agent_toml_value() {
    local key="$1"
    local val="$2"
    case "$key" in
        server)
            if ! validate_endpoint "$val"; then
                die "$EXIT_ARG" "参数 server 无效，须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
            fi
            toml_quote_string "$val"
            ;;
        secret)
            if [[ -z "$val" ]]; then
                die "$EXIT_ARG" "参数 secret 不能为空"
            fi
            toml_quote_string "$val"
            ;;
        uuid)
            if ! validate_uuid "$val"; then
                die "$EXIT_ARG" "参数 uuid 须为标准 UUID 字符串"
            fi
            toml_quote_string "$val"
            ;;
        channel)
            if [[ "$val" != "stable" && "$val" != "dev" ]]; then
                die "$EXIT_ARG" "参数 channel 须为 stable 或 dev"
            fi
            toml_quote_string "$val"
            ;;
        report_interval_secs)
            if ! validate_uint "$val" || (( 10#$val < 1 || 10#$val > 4 )); then
                die "$EXIT_ARG" "参数 report_interval_secs 须为 1–4 的整数"
            fi
            printf '%d' "$((10#$val))"
            ;;
        ip_report_period_secs)
            if ! validate_uint "$val" || (( 10#$val < 30 )); then
                die "$EXIT_ARG" "参数 ip_report_period_secs 须为不小于 30 的整数"
            fi
            printf '%d' "$((10#$val))"
            ;;
        auto_update_period_mins)
            if ! validate_uint "$val"; then
                die "$EXIT_ARG" "参数 auto_update_period_mins 须为非负整数"
            fi
            printf '%d' "$((10#$val))"
            ;;
        disk_allowlist)
            if [[ "$val" != \[*\] ]]; then
                die "$EXIT_ARG" "参数 disk_allowlist 须为 TOML 数组格式，例如 [] 或 [\"/\"]"
            fi
            printf '%s' "$val"
            ;;
        nic_allowlist)
            if [[ "$val" != \{*\} ]]; then
                die "$EXIT_ARG" "参数 nic_allowlist 须为 TOML 内联表格式，例如 {} 或 { eth0 = true }"
            fi
            printf '%s' "$val"
            ;;
        tls|insecure_tls|temperature|skip_connection_count|skip_process_count|debug|use_ipv6_country_code|disable_auto_update|disable_command_execute|disable_force_update|disable_probe|disable_remote_uninstall)
            if ! validate_bool "$val"; then
                die "$EXIT_ARG" "参数 ${key} 须为 true 或 false"
            fi
            printf '%s' "$val"
            ;;
        *)
            die "$EXIT_ARG" "未知节点端配置键: ${key}"
            ;;
    esac
}

update_toml_key_in_file() {
    local file="$1"
    local key="$2"
    local rendered="$3"
    local tmp_file
    tmp_file="$(mktemp "$(dirname "$file")/.pikalot.XXXXXX")"
    TMP_FILES+=("$tmp_file")
    chmod 0600 "$tmp_file"

    local replaced=0
    local in_section=0
    local skip_section=0
    local line

    while IFS= read -r line || [[ -n "$line" ]]; do
        if [[ "$line" =~ ^[[:space:]]*\[([^]]+)\][[:space:]]*$ ]]; then
            local sec="${BASH_REMATCH[1]}"
            if [[ "$key" == "nic_allowlist" && "$sec" == "nic_allowlist" ]]; then
                skip_section=1
                continue
            fi
            skip_section=0
            if (( in_section == 0 && replaced == 0 )); then
                printf '%s = %s\n' "$key" "$rendered" >> "$tmp_file"
                replaced=1
            fi
            in_section=1
            printf '%s\n' "$line" >> "$tmp_file"
            continue
        fi
        if (( skip_section == 1 )); then
            continue
        fi
        if (( in_section == 0 )) && [[ "$line" =~ ^[[:space:]]*${key}[[:space:]]*= ]]; then
            if (( replaced == 0 )); then
                printf '%s = %s\n' "$key" "$rendered" >> "$tmp_file"
                replaced=1
            fi
            continue
        fi
        printf '%s\n' "$line" >> "$tmp_file"
    done < "$file"

    if (( replaced == 0 )); then
        printf '%s = %s\n' "$key" "$rendered" >> "$tmp_file"
    fi

    mv -f -- "$tmp_file" "$file"
    chmod 0600 "$file"
}

cmd_config_agent_show() {
    check_root
    if [[ ! -f "$AGENT_CONFIG" ]]; then
        die "$EXIT_FAIL" "节点端配置文件不存在: ${AGENT_CONFIG}"
    fi
    print_masked_toml "$AGENT_CONFIG"
    local policy="${AGENT_CONFIG%/*}/update-policy" line channel automatic="未下发"
    local -a mirrors=()
    printf '\n主控下发的更新策略：\n'
    if [[ ! -f "$policy" ]]; then
        printf '未收到主控下发\n'
        return
    fi
    {
        IFS= read -r channel || true
        while IFS= read -r line || [[ -n "$line" ]]; do
            case "$line" in
                automatic=true) automatic="开启" ;;
                automatic=false) automatic="关闭" ;;
                https://*) mirrors+=("$line") ;;
            esac
        done
    } < "$policy"
    printf '更新通道：%s\n自动更新：%s\nGitHub 镜像：\n' "$channel" "$automatic"
    if (( ${#mirrors[@]} )); then
        printf '%s\n' "${mirrors[@]}"
    else
        printf '直连\n'
    fi
}

cmd_config_agent_set() {
    local -a keys=()
    local -a rendered_vals=()
    local item key val rendered
    for item in "$@"; do
        key="${item%%=*}"
        val="${item#*=}"
        rendered="$(format_agent_toml_value "$key" "$val")"
        keys+=("$key")
        rendered_vals+=("$rendered")
    done

    check_root
    check_service_commands

    if [[ ! -f "$AGENT_CONFIG" ]]; then
        die "$EXIT_FAIL" "节点端配置文件不存在: ${AGENT_CONFIG}"
    fi

    local i
    for (( i = 0; i < ${#keys[@]}; i++ )); do
        update_toml_key_in_file "$AGENT_CONFIG" "${keys[$i]}" "${rendered_vals[$i]}"
    done

    if ! service_action restart "$AGENT_SERVICE"; then
        die "$EXIT_FAIL" "节点端配置已更新，但重启 ${AGENT_SERVICE} 失败"
    fi
}

parse_and_run_service_action() {
    local action="$1"
    local component="$2"
    shift 2

    while (( $# > 0 )); do
        case "$1" in
            --non-interactive) shift ;;
            *) die "$EXIT_ARG" "未知参数: $1" ;;
        esac
    done

    cmd_service_action "$action" "$component"
}

parse_and_run_status() {
    local component="$1"
    shift
    local json_mode=0

    while (( $# > 0 )); do
        case "$1" in
            --json)
                json_mode=1
                shift
                ;;
            --non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    cmd_status "$component" "$json_mode"
}

parse_and_run_logs() {
    local component="$1"
    shift
    local lines=""
    local follow=0

    while (( $# > 0 )); do
        case "$1" in
            --lines)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --lines 缺少值"
                fi
                if ! validate_uint "$2" || (( 10#$2 < 1 )); then
                    die "$EXIT_ARG" "参数 --lines 须为正整数"
                fi
                lines="$((10#$2))"
                shift 2
                ;;
            --follow)
                follow=1
                shift
                ;;
            --non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    cmd_logs "$component" "$lines" "$follow"
}

parse_and_run_config_master() {
    local port=""
    local agent_address=""
    local agent_tls=""
    local has_change=0

    while (( $# > 0 )); do
        case "$1" in
            --port)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --port 缺少值"
                fi
                if ! validate_port "$2"; then
                    die "$EXIT_ARG" "参数 --port 须为 1–65535 的整数"
                fi
                port="$((10#$2))"
                has_change=1
                shift 2
                ;;
            --agent-address)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --agent-address 缺少值"
                fi
                if ! validate_endpoint "$2"; then
                    die "$EXIT_ARG" "参数 --agent-address 须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
                fi
                agent_address="$2"
                has_change=1
                shift 2
                ;;
            --agent-tls)
                if [[ "$agent_tls" == "false" ]]; then
                    die "$EXIT_ARG" "--agent-tls 与 --no-agent-tls 不能同时指定"
                fi
                agent_tls="true"
                has_change=1
                shift
                ;;
            --no-agent-tls)
                if [[ "$agent_tls" == "true" ]]; then
                    die "$EXIT_ARG" "--agent-tls 与 --no-agent-tls 不能同时指定"
                fi
                agent_tls="false"
                has_change=1
                shift
                ;;
            --non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    if (( has_change == 0 )); then
        cmd_config_master_show
    else
        cmd_config_master_set "$port" "$agent_address" "$agent_tls"
    fi
}

parse_and_run_config_agent() {
    local -a sets=()

    while (( $# > 0 )); do
        case "$1" in
            --set)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --set 缺少值"
                fi
                if [[ "$2" != *=* ]]; then
                    die "$EXIT_ARG" "参数 --set 的值须为 键=值 格式"
                fi
                sets+=("$2")
                shift 2
                ;;
            --non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    if (( ${#sets[@]} == 0 )); then
        cmd_config_agent_show
    else
        cmd_config_agent_set "${sets[@]}"
    fi
}

parse_and_run_config() {
    local component="$1"
    shift
    case "$component" in
        master) parse_and_run_config_master "$@" ;;
        agent)  parse_and_run_config_agent "$@" ;;
    esac
}

trim_whitespace() {
    local s="$1"
    s="${s#"${s%%[![:space:]]*}"}"
    s="${s%"${s##*[![:space:]]}"}"
    printf '%s' "$s"
}

generate_uuid() {
    local u=""
    if [[ ! -r /proc/sys/kernel/random/uuid ]] || ! IFS= read -r u < /proc/sys/kernel/random/uuid; then
        die "$EXIT_FAIL" "读取 /proc/sys/kernel/random/uuid 生成节点 UUID 失败"
    fi
    u="$(trim_whitespace "$u")"
    if ! validate_uuid "$u"; then
        die "$EXIT_FAIL" "从 /proc/sys/kernel/random/uuid 读取的 UUID 无效"
    fi
    printf '%s' "${u,,}"
}

read_toml_string_key() {
    local file="$1"
    local key="$2"
    if [[ ! -f "$file" ]]; then
        return 1
    fi
    local line raw
    while IFS= read -r line || [[ -n "$line" ]]; do
        line="${line%$'\r'}"
        if [[ "$line" =~ ^[[:space:]]*\[[^]]+\][[:space:]]*$ ]]; then
            break
        fi
        if [[ "$line" =~ ^[[:space:]]*${key}[[:space:]]*=[[:space:]]*(.*)$ ]]; then
            raw="${BASH_REMATCH[1]}"
            if [[ "$raw" == \"* ]]; then
                local i ch esc=0 out="" len=${#raw}
                for (( i = 1; i < len; i++ )); do
                    ch="${raw:$i:1}"
                    if (( esc == 1 )); then
                        case "$ch" in
                            \\) out+="\\" ;;
                            \") out+='"' ;;
                            n)  out+=$'\n' ;;
                            r)  out+=$'\r' ;;
                            t)  out+=$'\t' ;;
                            *)  out+="$ch" ;;
                        esac
                        esc=0
                    elif [[ "$ch" == "\\" ]]; then
                        esc=1
                    elif [[ "$ch" == '"' ]]; then
                        printf '%s' "$out"
                        return 0
                    else
                        out+="$ch"
                    fi
                done
                return 1
            elif [[ "$raw" == \'* ]]; then
                local rest="${raw#\'}"
                if [[ "$rest" == *\'* ]]; then
                    printf '%s' "${rest%%\'*}"
                    return 0
                fi
                return 1
            fi
        fi
    done < "$file"
    return 1
}

format_toml_key() {
    local key="$1"
    if [[ "$key" =~ ^[A-Za-z0-9_-]+$ ]]; then
        printf '%s' "$key"
    else
        toml_quote_string "$key"
    fi
}

format_nic_allowlist() {
    local raw="$1"
    local IFS=','
    local -a items=()
    local -a pairs=()
    local item trimmed k
    read -r -a items <<< "$raw"
    for item in ${items[@]+"${items[@]}"}; do
        trimmed="$(trim_whitespace "$item")"
        if [[ -n "$trimmed" ]]; then
            k="$(format_toml_key "$trimmed")"
            pairs+=("${k} = true")
        fi
    done
    if (( ${#pairs[@]} == 0 )); then
        printf '{}'
        return 0
    fi
    local out="{ ${pairs[0]}"
    local i
    for (( i = 1; i < ${#pairs[@]}; i++ )); do
        out+=", ${pairs[$i]}"
    done
    out+=" }"
    printf '%s' "$out"
}

read_secret_from_file() {
    local file="$1"
    if [[ ! -f "$file" || ! -r "$file" ]]; then
        die "$EXIT_ARG" "连接密钥文件不存在或不可读: ${file}"
    fi
    local content
    content="$(cat -- "$file")"
    content="$(trim_whitespace "$content")"
    if [[ -z "$content" ]]; then
        die "$EXIT_ARG" "连接密钥文件为空: ${file}"
    fi
    printf '%s' "$content"
}

release_download_url() {
    local component="$1"
    local version="$2"
    local asset="$3"
    local tag="${component}-v${version}"
    local encoded_tag="${tag//+/%2B}"
    printf '%s/releases/download/%s/%s' "$REPO_URL" "$encoded_tag" "$asset"
}

parse_releases_json() {
    awk '
    { buf = buf $0 "\n" }
    END {
        len = length(buf)
        i = 1
        bracket = 0
        brace = 0
        expect = ""
        cur_key = ""
        while (i <= len) {
            c = substr(buf, i, 1)
            if (c == " " || c == "\t" || c == "\r" || c == "\n") {
                i++
                continue
            }
            if (c == "[") {
                if (bracket == 1 && brace == 1 && expect == "val") {
                    expect = "nested"
                }
                bracket++
                i++
                continue
            }
            if (c == "]") {
                bracket--
                if (bracket == 1 && brace == 1 && expect == "nested") {
                    expect = "comma"
                }
                i++
                continue
            }
            if (c == "{") {
                if (bracket == 1 && brace == 0) {
                    delete f
                    expect = "key"
                    cur_key = ""
                } else if (bracket == 1 && brace == 1 && expect == "val") {
                    expect = "nested"
                }
                brace++
                i++
                continue
            }
            if (c == "}") {
                brace--
                if (bracket == 1 && brace == 0) {
                    printf "%s\t%s\t%s\t%s\n", f["tag_name"], f["draft"], f["prerelease"], f["published_at"]
                    expect = ""
                } else if (bracket == 1 && brace == 1 && expect == "nested") {
                    expect = "comma"
                }
                i++
                continue
            }
            if (c == "\"") {
                i++
                val = ""
                while (i <= len) {
                    ch = substr(buf, i, 1)
                    if (ch == "\\") {
                        i++
                        if (i <= len) {
                            nx = substr(buf, i, 1)
                            if (nx == "\"" || nx == "\\" || nx == "/") val = val nx
                            else if (nx == "n") val = val " "
                            else if (nx == "r") val = val ""
                            else if (nx == "t") val = val " "
                            else val = val nx
                        }
                        i++
                        continue
                    }
                    if (ch == "\"") {
                        i++
                        break
                    }
                    val = val ch
                    i++
                }
                if (bracket == 1 && brace == 1) {
                    if (expect == "key") {
                        cur_key = val
                        expect = "colon"
                    } else if (expect == "val") {
                        if (cur_key == "tag_name" || cur_key == "published_at") {
                            f[cur_key] = val
                        }
                        expect = "comma"
                    }
                }
                continue
            }
            if (bracket == 1 && brace == 1) {
                if (c == ":" && expect == "colon") {
                    expect = "val"
                    i++
                    continue
                }
                if (c == "," && expect == "comma") {
                    expect = "key"
                    cur_key = ""
                    i++
                    continue
                }
                if (expect == "val") {
                    lit = ""
                    while (i <= len) {
                        ch = substr(buf, i, 1)
                        if (ch == "," || ch == "}" || ch == "]" || ch == " " || ch == "\t" || ch == "\r" || ch == "\n") {
                            break
                        }
                        lit = lit ch
                        i++
                    }
                    if (cur_key == "draft" || cur_key == "prerelease" || cur_key == "published_at") {
                        if (lit != "null") {
                            f[cur_key] = lit
                        }
                    }
                    expect = "comma"
                    continue
                }
            }
            i++
        }
    }'
}

compare_semver() {
    local a_maj="$1" a_min="$2" a_pat="$3"
    local b_maj="$4" b_min="$5" b_pat="$6"
    if (( 10#$a_maj != 10#$b_maj )); then
        (( 10#$a_maj > 10#$b_maj )) && return 0 || return 1
    fi
    if (( 10#$a_min != 10#$b_min )); then
        (( 10#$a_min > 10#$b_min )) && return 0 || return 1
    fi
    (( 10#$a_pat > 10#$b_pat ))
}

select_release_version() {
    local component="$1"
    local channel="$2"
    local prefix="${component}-v"
    local best_ver=""
    local best_maj=0 best_min=0 best_pat=0
    local best_time=""
    local tag draft prerelease published_at

    while IFS=$'\t' read -r tag draft prerelease published_at; do
        if [[ -z "$tag" || "$draft" == "true" ]]; then
            continue
        fi
        if [[ "$channel" == "stable" ]]; then
            if [[ "$prerelease" == "true" ]]; then
                continue
            fi
            if [[ "$tag" =~ ^${component}-v([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
                local maj="${BASH_REMATCH[1]}"
                local min="${BASH_REMATCH[2]}"
                local pat="${BASH_REMATCH[3]}"
                if [[ -z "$best_ver" ]] || compare_semver "$maj" "$min" "$pat" "$best_maj" "$best_min" "$best_pat"; then
                    best_maj="$maj"
                    best_min="$min"
                    best_pat="$pat"
                    best_ver="${tag#"$prefix"}"
                fi
            fi
        elif [[ "$channel" == "dev" ]]; then
            if [[ "$prerelease" != "true" ]]; then
                continue
            fi
            if [[ ! "$tag" =~ ^${component}-v([0-9]+)\.([0-9]+)\.([0-9]+)\+[0-9a-fA-F]+$ ]]; then
                continue
            fi
            local dev_maj="${BASH_REMATCH[1]}" dev_min="${BASH_REMATCH[2]}" dev_pat="${BASH_REMATCH[3]}"
            [[ -n "$published_at" ]] || continue
            if [[ -z "$best_ver" ]] || compare_semver "$dev_maj" "$dev_min" "$dev_pat" "$best_maj" "$best_min" "$best_pat" ||
                { [[ "$published_at" > "$best_time" ]] && ! compare_semver "$best_maj" "$best_min" "$best_pat" "$dev_maj" "$dev_min" "$dev_pat"; }; then
                best_maj="$dev_maj" best_min="$dev_min" best_pat="$dev_pat"
                best_time="$published_at"
                best_ver="${tag#"$prefix"}"
            fi
        fi
    done < <(parse_releases_json)

    if [[ -z "$best_ver" ]]; then
        return 1
    fi
    printf '%s' "$best_ver"
}

is_channel_update() {
    local current="$1" target="$2"
    local current_maj current_min current_pat target_maj target_min target_pat
    IFS=. read -r current_maj current_min current_pat <<< "${current%%+*}"
    IFS=. read -r target_maj target_min target_pat <<< "${target%%+*}"
    if compare_semver "$target_maj" "$target_min" "$target_pat" "$current_maj" "$current_min" "$current_pat"; then
        return 0
    fi
    [[ "$current" == *+* && "$target" != "$current" ]] &&
        ! compare_semver "$current_maj" "$current_min" "$current_pat" "$target_maj" "$target_min" "$target_pat"
}

resolve_target_version() {
    local component="$1"
    local requested_version="$2"
    local channel="$3"
    local upgrade="${4:-0}"
    local current_version="${5:-}"
    if [[ -n "$requested_version" ]]; then
        printf '%s' "$requested_version"
        return 0
    fi
    local json url="${REPO_API_URL}/releases?per_page=100"
    if ! json="$(github_curl -fsSL -H "Accept: application/vnd.github+json" -H "User-Agent: Pikalot-Script" "${url}")"; then
        die "$EXIT_FAIL" "获取 ${component} 发布列表失败"
    fi
    local page_json="$json" page=1 count
    while true; do
        count="$(parse_releases_json <<< "$page_json" | awk 'END { print NR }')" ||
            die "$EXIT_FAIL" "解析 ${component} 发布列表失败"
        (( count >= 100 )) || break
        page=$((page + 1))
        if ! page_json="$(github_curl -fsSL -H "Accept: application/vnd.github+json" -H "User-Agent: Pikalot-Script" "${url}&page=$page")"; then
            die "$EXIT_FAIL" "获取 ${component} 发布列表第 ${page} 页失败"
        fi
        json+=$'\n'"$page_json"
    done
    local ver
    if ! ver="$(select_release_version "$component" "$channel" <<< "$json")"; then
        if (( upgrade )); then return 0; fi
        die "$EXIT_FAIL" "未在渠道 ${channel} 中找到可用的 ${component} 发布版本"
    fi
    if (( upgrade )) && ! is_channel_update "$current_version" "$ver"; then
        return 0
    fi
    printf '%s' "$ver"
}

verify_sha256_literal() {
    local file="$1"
    local expected="${2,,}"
    if [[ ! -f "$file" ]]; then
        err "待校验文件不存在: ${file}"
        return 1
    fi
    local actual
    actual="$(sha256sum "$file" | awk '{print tolower($1)}')"
    if [[ "$actual" != "$expected" ]]; then
        err "SHA-256 校验失败: ${file}（期望 ${expected}，实际 ${actual}）"
        return 1
    fi
    return 0
}

verify_sha256sums() {
    local file="$1"
    local sums_file="$2"
    local asset_name="$3"
    if [[ ! -f "$file" ]]; then
        err "待校验文件不存在: ${file}"
        return 1
    fi
    if [[ ! -f "$sums_file" ]]; then
        err "校验文件不存在: ${sums_file}"
        return 1
    fi

    local expected="" line hash name
    while IFS= read -r line || [[ -n "$line" ]]; do
        line="${line%$'\r'}"
        if [[ "$line" =~ ^[[:space:]]*([0-9a-fA-F]{64})[[:space:]]+\*?(.+)$ ]]; then
            hash="${BASH_REMATCH[1],,}"
            name="$(trim_whitespace "${BASH_REMATCH[2]}")"
            if [[ "$name" == "$asset_name" ]]; then
                expected="$hash"
                break
            fi
        fi
    done < "$sums_file"

    if [[ -z "$expected" ]]; then
        err "SHA256SUMS 中未找到资产 ${asset_name} 的摘要"
        return 1
    fi

    verify_sha256_literal "$file" "$expected"
}

download_and_extract_component() {
    local component="$1"
    local version="$2"
    local arch="$3"
    local work_dir="$4"

    local asset="pikalot-${component}-linux-${arch}.tar.gz"
    local bin_name="pikalot-${component}"
    local asset_url sums_url
    asset_url="$(release_download_url "$component" "$version" "$asset")"
    sums_url="$(release_download_url "$component" "$version" "SHA256SUMS")"

    local archive_path="${work_dir}/${asset}"
    local sums_path="${work_dir}/SHA256SUMS"
    local extract_dir="${work_dir}/extract-${component}"

    if ! github_curl -fsSL -o "$archive_path" "${asset_url}"; then
        die "$EXIT_FAIL" "下载 ${asset_url} 失败"
    fi
    if ! github_curl -fsSL -o "$sums_path" "${sums_url}"; then
        die "$EXIT_FAIL" "下载 ${sums_url} 失败"
    fi
    if ! verify_sha256sums "$archive_path" "$sums_path" "$asset"; then
        die "$EXIT_VERIFY" "${component} 安装包校验失败"
    fi

    mkdir -p "$extract_dir"
    if ! tar -xzf "$archive_path" -C "$extract_dir"; then
        die "$EXIT_FAIL" "解压 ${asset} 失败"
    fi

    local bin_path="${extract_dir}/${bin_name}"
    if [[ ! -f "$bin_path" ]]; then
        die "$EXIT_FAIL" "安装包根目录中未找到程序文件: ${bin_name}"
    fi
    printf '%s' "$bin_path"
}

download_and_verify_nexttrace() {
    local arch="$1"
    local work_dir="$2"

    local asset="nexttrace_linux_${arch}"
    local url="${NEXTTRACE_URL_BASE}/${asset}"
    local expected_sha
    expected_sha="$(nexttrace_sha256_for_arch "$arch")"
    local out_path="${work_dir}/${asset}"

    if ! github_curl -fsSL -o "$out_path" "${url}"; then
        die "$EXIT_FAIL" "下载 nexttrace (${url}) 失败"
    fi
    if ! verify_sha256_literal "$out_path" "$expected_sha"; then
        die "$EXIT_VERIFY" "nexttrace SHA-256 校验失败"
    fi
    printf '%s' "$out_path"
}

install_master_update_service() {
    set_owner_mode "root:${MASTER_USER}" 0640 "$MASTER_CONFIG" || return 1
    install -d -o root -g root -m 0755 -- "$MASTER_UPDATE_DIR" || return 1
    install -d -o "$MASTER_USER" -g "$MASTER_USER" -m 0700 -- "$MASTER_UPDATE_DIR/requests" || return 1
    write_manager_launcher "$MASTER_UPDATE_DIR/manager.sh" || return 1
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        cat > "$MASTER_UPDATE_DIR/timer.sh.new" <<'EOF' || return 1
#!/bin/bash
set -eu
cd /opt/pikalot/master-update
exec 9>timer.lock
flock -x 9
mode="$1"
if [[ "$mode" == reconcile ]]; then
    mode=off
    if [[ -f automatic || -f requests/auto ]]; then mode=on; fi
fi
case "$mode" in
    on)
        if [[ ! -f automatic || ! -f last-slot ]]; then
            read -r day hour <<< "$(date '+%Y%m%d %H')"
            printf '%s-%s\n' "$day" "$((10#$hour / 6))" > last-slot.new
            mv -fT -- last-slot.new last-slot
        fi
        touch automatic
        ;;
    off) rm -f -- automatic last-slot ;;
    *) exit 1 ;;
esac
rm -f -- requests/auto
EOF
    else
    cat > "$MASTER_UPDATE_DIR/timer.sh.new" <<'EOF' || return 1
#!/bin/bash
set -eu
cd /opt/pikalot/master-update
unit=/etc/systemd/system/pikalot-master-update.timer
exec 9>timer.lock
flock -x 9

mode="$1"
if [[ "$mode" == reconcile ]]; then
    mode=off
    if [[ -f automatic || -f requests/auto ]]; then mode=on; fi
fi

case "$mode" in
    on)
        cat > "$unit" <<'UNIT'
[Unit]
Description=Pikalot Monitor Automatic Update

[Timer]
OnCalendar=*-*-* 00,06,12,18:00:00
Persistent=true
Unit=pikalot-master-update.service

[Install]
WantedBy=timers.target
UNIT
        systemctl daemon-reload
        systemctl enable --now pikalot-master-update.timer
        systemctl is-enabled --quiet pikalot-master-update.timer
        systemctl is-active --quiet pikalot-master-update.timer
        touch automatic
        ;;
    off)
        if [[ -f "$unit" ]]; then
            systemctl disable --now pikalot-master-update.timer
            rm -f -- "$unit"
            systemctl daemon-reload
        elif systemctl is-active --quiet pikalot-master-update.timer; then
            systemctl stop pikalot-master-update.timer
        fi
        rm -f -- automatic
        ;;
    *) exit 1 ;;
esac
rm -f -- requests/auto
EOF
    fi
    mv -fT -- "$MASTER_UPDATE_DIR/timer.sh.new" "$MASTER_UPDATE_DIR/timer.sh" || return 1
    cat > "$MASTER_UPDATE_DIR/run.sh.new" <<'EOF' || return 1
#!/bin/bash
# auto-request-protocol: claim-v1
set -eu
cd /opt/pikalot/master-update
finish_timer() {
    printf '%s\n' "$1" > timer-result.new
    mv -fT -- timer-result.new timer-result
    rm -f -- "$2"
}

if [[ "${1-}" == cleanup ]]; then
    for mode in on off; do
        claim="auto-$mode.claimed"
        if [[ -e "$claim" || -L "$claim" ]]; then
            finish_timer failed "$claim"
        fi
    done
    exit 0
fi

timer_result=0
handled_timer=0
for mode in on off; do
    request="requests/auto-$mode"
    claim="auto-$mode.claimed"
    if [[ ! -e "$request" && ! -L "$request" ]]; then continue; fi
    if ! mv -T -- "$request" "$claim"; then
        if [[ ! -e "$request" && ! -L "$request" ]]; then continue; fi
        exit 1
    fi
    handled_timer=1
    if /bin/bash ./timer.sh "$mode"; then
        finish_timer "$mode" "$claim"
    else
        finish_timer failed "$claim"
        timer_result=1
    fi
done
if [[ ! -e requests/update && "${1-}" != scheduled ]] && (( handled_timer == 1 )); then exit "$timer_result"; fi
if [[ ! -e requests/update && ! -f automatic ]]; then exit 0; fi
printf 'running\n' > status
rm -f -- requests/update
if /bin/bash ./manager.sh upgrade master --non-interactive; then
    printf 'succeeded\n' > status
else
    printf 'failed\n' > status
    exit 1
fi
EOF
    chmod 0755 "$MASTER_UPDATE_DIR/run.sh.new" &&
        mv -fT -- "$MASTER_UPDATE_DIR/run.sh.new" "$MASTER_UPDATE_DIR/run.sh" || return 1
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        install_openrc_master_update_worker
        return "$?"
    fi
    cat > "$MASTER_UPDATE_UNIT.service" <<EOF || return 1
[Unit]
Description=Pikalot Monitor Master Update
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/bin/bash ${MASTER_UPDATE_DIR}/run.sh
ExecStopPost=/bin/bash ${MASTER_UPDATE_DIR}/run.sh cleanup
TimeoutStartSec=30min
EOF
    cat > "$MASTER_UPDATE_UNIT.path" <<EOF || return 1
[Unit]
Description=Pikalot Monitor Master Update Requests

[Path]
PathExists=${MASTER_UPDATE_DIR}/requests/update
PathExists=${MASTER_UPDATE_DIR}/requests/auto-on
PathExists=${MASTER_UPDATE_DIR}/requests/auto-off
Unit=pikalot-master-update.service

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload &&
        /bin/bash "$MASTER_UPDATE_DIR/timer.sh" reconcile &&
        systemctl enable --now pikalot-master-update.path
}

install_openrc_master_update_worker() {
    cat > "$MASTER_UPDATE_DIR/worker.sh.new" <<'EOF' || return 1
#!/bin/bash
set -eu
cd /opt/pikalot/master-update
/bin/bash ./run.sh cleanup
if [[ -f status && $(<status) == running ]]; then printf 'failed\n' > status; fi
while :; do
    due=0
    if [[ -f automatic ]]; then
        read -r day hour <<< "$(date '+%Y%m%d %H')"
        slot="$day-$((10#$hour / 6))"
        if [[ ! -f last-slot || $(<last-slot) != "$slot" ]]; then due=1; fi
    fi
    if [[ -e requests/update || -e requests/auto-on || -e requests/auto-off ]] || (( due )); then
        args=()
        if (( due )); then
            printf '%s\n' "$slot" > last-slot.new
            mv -fT -- last-slot.new last-slot
            args+=(scheduled)
        fi
        if ! timeout --foreground --kill-after=10s 30m /bin/bash ./run.sh "${args[@]}"; then
            /bin/bash ./run.sh cleanup
            if [[ -f status && $(<status) == running ]]; then printf 'failed\n' > status; fi
        fi
    fi
    sleep 1
done
EOF
    mv -fT -- "$MASTER_UPDATE_DIR/worker.sh.new" "$MASTER_UPDATE_DIR/worker.sh" || return 1
    cat > "$OPENRC_UPDATE_UNIT" <<EOF || return 1
#!/sbin/openrc-run
description="Pikalot Monitor Master Update"
supervisor=supervise-daemon
command=/bin/bash
command_args="${MASTER_UPDATE_DIR}/worker.sh"
directory=/
pidfile=/run/pikalot-master-update.pid
respawn_delay=5
respawn_max=0
stopgroup=yes
output_log="${OPENRC_LOG_DIR}/pikalot-master-update.log"
error_log="\$output_log"

depend() {
    use net
}

start_pre() {
    checkpath -f -m 0600 -o root:root "\$output_log"
}
EOF
    chmod 0755 "$OPENRC_UPDATE_UNIT" || return 1
    /bin/bash "$MASTER_UPDATE_DIR/timer.sh" reconcile || return 1
    rc-update add pikalot-master-update default || return 1
    # 更新进程可能正由该服务启动，不得在升级中重启自身。
    service_active pikalot-master-update || service_action start pikalot-master-update
}

remove_master_update_service() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        if [[ -f "$OPENRC_UPDATE_UNIT" ]]; then
            service_disable pikalot-master-update >/dev/null 2>&1 || true
            rm -f -- "$OPENRC_UPDATE_UNIT"
        fi
        rm -rf -- "$MASTER_UPDATE_DIR"
        rm -f -- "$OPENRC_LOG_DIR/pikalot-master-update.log"
        return
    fi
    systemctl disable --now pikalot-master-update.path >/dev/null 2>&1 || true
    if [[ -f "$MASTER_UPDATE_UNIT.timer" ]]; then
        systemctl disable --now pikalot-master-update.timer >/dev/null 2>&1 || true
    fi
    systemctl stop pikalot-master-update.service >/dev/null 2>&1 || true
    rm -f -- "$MASTER_UPDATE_UNIT.service" "$MASTER_UPDATE_UNIT.path" "$MASTER_UPDATE_UNIT.timer"
    rm -rf -- "$MASTER_UPDATE_DIR"
}

write_master_config_file() {
    local file="$1"
    local data_dir="$2"
    local channel="$3"
    local tmp_file
    tmp_file="$(mktemp "$(dirname "$file")/.pikalot.XXXXXX")"
    TMP_FILES+=("$tmp_file")
    {
        printf 'data_dir = %s\n' "$(toml_quote_string "$data_dir")"
        printf 'channel = %s\n' "$(toml_quote_string "$channel")"
    } > "$tmp_file"
    mv -f -- "$tmp_file" "$file"
}

write_new_agent_config_file() {
    local file="$1"
    local server="$2"
    local tls="$3"
    local secret="$4"
    local uuid="$5"
    local channel="$6"
    local nic_allowlist="$7"
    local d_auto="$8"
    local d_cmd="$9"
    local d_force="${10}"
    local d_probe="${11}"
    local d_uninst="${12}"

    local tmp_file
    tmp_file="$(mktemp "$(dirname "$file")/.pikalot.XXXXXX")"
    TMP_FILES+=("$tmp_file")
    chmod 0600 "$tmp_file"
    {
        printf 'server = %s\n' "$(toml_quote_string "$server")"
        printf 'tls = %s\n' "$tls"
        printf 'insecure_tls = false\n'
        printf 'secret = %s\n' "$(toml_quote_string "$secret")"
        printf 'uuid = %s\n' "$(toml_quote_string "${uuid,,}")"
        printf 'channel = %s\n' "$(toml_quote_string "$channel")"
        printf 'report_interval_secs = 3\n'
        printf 'ip_report_period_secs = 1800\n'
        printf 'disk_allowlist = []\n'
        printf 'nic_allowlist = %s\n' "$nic_allowlist"
        printf 'temperature = false\n'
        printf 'skip_connection_count = false\n'
        printf 'skip_process_count = false\n'
        printf 'debug = false\n'
        printf 'use_ipv6_country_code = false\n'
        printf 'auto_update_period_mins = 0\n'
        printf 'disable_auto_update = %s\n' "$d_auto"
        printf 'disable_command_execute = %s\n' "$d_cmd"
        printf 'disable_force_update = %s\n' "$d_force"
        printf 'disable_probe = %s\n' "$d_probe"
        printf 'disable_remote_uninstall = %s\n' "$d_uninst"
    } > "$tmp_file"
    mv -f -- "$tmp_file" "$file"
    chmod 0600 "$file"
}

apply_agent_reinstall_config() {
    local file="$1"
    local server="$2"
    local secret="$3"
    local tls_explicit="$4"
    local tls="$5"
    local uuid="$6"
    local channel_explicit="$7"
    local channel="$8"
    local nic_explicit="$9"
    local nic_allowlist="${10}"
    local d_auto="${11}"
    local d_cmd="${12}"
    local d_force="${13}"
    local d_probe="${14}"
    local d_uninst="${15}"

    update_toml_key_in_file "$file" "server" "$(toml_quote_string "$server")"
    update_toml_key_in_file "$file" "secret" "$(toml_quote_string "$secret")"

    if (( tls_explicit == 1 )); then
        update_toml_key_in_file "$file" "tls" "$tls"
    fi
    if [[ -n "$uuid" ]]; then
        update_toml_key_in_file "$file" "uuid" "$(toml_quote_string "${uuid,,}")"
    else
        local existing_uuid=""
        if ! existing_uuid="$(read_toml_string_key "$file" "uuid")" || [[ -z "$existing_uuid" ]]; then
            local new_uuid
            if ! new_uuid="$(generate_uuid)"; then
                die "$EXIT_FAIL" "生成节点 UUID 失败"
            fi
            update_toml_key_in_file "$file" "uuid" "$(toml_quote_string "$new_uuid")"
        fi
    fi
    if (( channel_explicit == 1 )); then
        update_toml_key_in_file "$file" "channel" "$(toml_quote_string "$channel")"
    fi
    if (( nic_explicit == 1 )); then
        update_toml_key_in_file "$file" "nic_allowlist" "$nic_allowlist"
    fi
    if [[ "$d_auto" == "true" ]]; then
        update_toml_key_in_file "$file" "disable_auto_update" "true"
    fi
    if [[ "$d_cmd" == "true" ]]; then
        update_toml_key_in_file "$file" "disable_command_execute" "true"
    fi
    if [[ "$d_force" == "true" ]]; then
        update_toml_key_in_file "$file" "disable_force_update" "true"
    fi
    if [[ "$d_probe" == "true" ]]; then
        update_toml_key_in_file "$file" "disable_probe" "true"
    fi
    if [[ "$d_uninst" == "true" ]]; then
        update_toml_key_in_file "$file" "disable_remote_uninstall" "true"
    fi
}

render_master_unit() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        cat <<EOF
#!/sbin/openrc-run
description="Pikalot Monitor Master"
supervisor=supervise-daemon
command="${MASTER_BIN}"
command_args="serve --config ${MASTER_CONFIG}"
command_user="${MASTER_USER}:${MASTER_USER}"
capabilities="^cap_net_bind_service"
directory=/
pidfile="/run/${MASTER_SERVICE}.pid"
respawn_delay=5
respawn_max=0
output_log="${OPENRC_LOG_DIR}/${MASTER_SERVICE}.log"
error_log="\$output_log"

depend() {
    use net
}

start_pre() {
    checkpath -f -m 0600 -o "${MASTER_USER}:${MASTER_USER}" "\$output_log"
}
EOF
        return
    fi
    cat <<EOF
[Unit]
Description=Pikalot Monitor Master
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=${MASTER_USER}
Group=${MASTER_USER}
ExecStart=${MASTER_BIN} serve --config ${MASTER_CONFIG}
Restart=on-failure
RestartSec=5
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE

[Install]
WantedBy=multi-user.target
EOF
}

render_agent_unit() {
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        cat <<EOF
#!/sbin/openrc-run
description="Pikalot Monitor Agent"
supervisor=supervise-daemon
command="${AGENT_BIN}"
directory=/
pidfile="/run/${AGENT_SERVICE}.pid"
respawn_delay=5
respawn_max=0
rc_cgroup_cleanup=no
output_log="${OPENRC_LOG_DIR}/${AGENT_SERVICE}.log"
error_log="\$output_log"

depend() {
    use net
}

start_pre() {
    checkpath -f -m 0600 -o root:root "\$output_log"
}
EOF
        return
    fi
    cat <<EOF
[Unit]
Description=Pikalot Monitor Agent
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=${AGENT_BIN}
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
}

report_already_installed() {
    local component="$1"
    cmd_status "$component" 0
    die "$EXIT_FAIL" "${component} 已安装，如需更新请使用 upgrade ${component}"
}

prompt_master_install_params() {
    local input
    PROMPT_MASTER_PORT="8008"
    PROMPT_MASTER_AGENT_ADDRESS=""
    PROMPT_MASTER_AGENT_TLS="false"

    while true; do
        printf '面板服务端口 [8008]: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if [[ -z "$input" ]]; then
            PROMPT_MASTER_PORT="8008"
            break
        fi
        if validate_port "$input"; then
            PROMPT_MASTER_PORT="$((10#$input))"
            break
        fi
        err "端口无效，请输入 1–65535 的整数"
    done

    while true; do
        printf '节点对接地址（域名或 IP:端口）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if validate_endpoint "$input"; then
            PROMPT_MASTER_AGENT_ADDRESS="$input"
            break
        fi
        err "节点对接地址无效，须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
    done

    while true; do
        printf '节点是否使用 TLS？[y/N]: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        case "${input,,}" in
            ""|n|no)
                PROMPT_MASTER_AGENT_TLS="false"
                break
                ;;
            y|yes)
                PROMPT_MASTER_AGENT_TLS="true"
                break
                ;;
            *)
                err "请输入 y 或 n（默认 N）"
                ;;
        esac
    done
}

prompt_agent_install_params() {
    local input
    PROMPT_AGENT_SERVER=""
    PROMPT_AGENT_TLS="false"
    PROMPT_AGENT_SECRET=""

    while true; do
        printf '主控地址（域名或 IP:端口）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if validate_endpoint "$input"; then
            PROMPT_AGENT_SERVER="$input"
            break
        fi
        err "主控地址无效，须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
    done

    while true; do
        printf '是否使用 TLS？[y/N]: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        case "${input,,}" in
            ""|n|no)
                PROMPT_AGENT_TLS="false"
                break
                ;;
            y|yes)
                PROMPT_AGENT_TLS="true"
                break
                ;;
            *)
                err "请输入 y 或 n（默认 N）"
                ;;
        esac
    done

    while true; do
        printf '连接密钥: '
        IFS= read -r -s input || die "$EXIT_FAIL" "读取输入失败"
        printf '\n'
        input="$(trim_whitespace "$input")"
        if [[ -n "$input" ]]; then
            PROMPT_AGENT_SECRET="$input"
            break
        fi
        err "连接密钥不能为空"
    done
}

install_master_interactive() {
    prompt_master_install_params
    cmd_install_master "" "stable" 0 "$PROMPT_MASTER_PORT" "$PROMPT_MASTER_AGENT_ADDRESS" \
        "$PROMPT_MASTER_AGENT_TLS" "$MASTER_DEFAULT_DATA_DIR" "" "" ""
}

install_agent_interactive() {
    prompt_agent_install_params
    local tls_explicit=0
    if [[ "$PROMPT_AGENT_TLS" == "true" ]]; then
        tls_explicit=1
    fi
    cmd_install_agent "" "stable" 0 "$PROMPT_AGENT_SERVER" "$PROMPT_AGENT_TLS" "$tls_explicit" \
        "" "$PROMPT_AGENT_SECRET" "" "" 0 "false" "false" "false" "false" "false"
}

set_owner_mode() {
    local owner="$1"
    local mode="$2"
    local path="$3"
    chown "$owner" -- "$path" && chmod "$mode" -- "$path"
}

cmd_install_master() {
    local version="$1"
    local channel="$2"
    local channel_explicit="$3"
    local port="$4"
    local agent_address="$5"
    local agent_tls="$6"
    local data_dir="$7"
    local site_name="$8"
    local admin_user="$9"
    local admin_password_file="${10}"

    check_linux_os
    local arch
    arch="$(detect_arch)"
    check_root
    prepare_linux_install master
    check_commands curl tar sha256sum id chown chmod runuser flock timeout
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        check_commands adduser addgroup deluser delgroup
    else
        check_commands useradd userdel
    fi

    if is_component_installed master; then
        report_already_installed master
    fi

    if [[ -n "$admin_password_file" && ( ! -f "$admin_password_file" || ! -r "$admin_password_file" ) ]]; then
        die "$EXIT_ARG" "管理员密码文件不存在或不可读: ${admin_password_file}"
    fi

    local config_existed=0
    local effective_data_dir="$data_dir"
    local effective_channel="$channel"
    local existing_channel=""
    if [[ -f "$MASTER_CONFIG" ]]; then
        config_existed=1
        local existing_data_dir=""
        if existing_data_dir="$(read_toml_string_key "$MASTER_CONFIG" "data_dir")"; then
            if [[ -z "$existing_data_dir" ]]; then
                die "$EXIT_FAIL" "主控配置文件中 data_dir 不能为空: ${MASTER_CONFIG}"
            fi
            effective_data_dir="$existing_data_dir"
        else
            # api.md §12.3 规定 data_dir 缺省值为 /var/lib/pikalot/master
            effective_data_dir="$MASTER_DEFAULT_DATA_DIR"
        fi
        if existing_channel="$(read_toml_string_key "$MASTER_CONFIG" "channel")"; then
            if (( channel_explicit == 0 )) && [[ "$existing_channel" == "stable" || "$existing_channel" == "dev" ]]; then
                effective_channel="$existing_channel"
            fi
        else
            existing_channel=""
        fi
    fi

    local target_version
    target_version="$(resolve_target_version master "$version" "$effective_channel")"

    local work_dir
    work_dir="$(mktemp -d)"
    TMP_DIRS+=("$work_dir")

    printf '正在下载主控 v%s（渠道: %s）与 nexttrace %s...\n' "$target_version" "$effective_channel" "$NEXTTRACE_VERSION"
    local master_bin_src nexttrace_bin_src
    master_bin_src="$(download_and_extract_component master "$target_version" "$arch" "$work_dir")"
    nexttrace_bin_src="$(download_and_verify_nexttrace "$arch" "$work_dir")"

    local backup_dir="${effective_data_dir}/backup"
    local created_master_user=0
    local created_opt_base=0
    local created_etc_base=0
    local created_var_base=0
    local created_master_bin_dir=0
    local created_data_dir=0
    local created_backup_dir=0
    local created_master_config=0
    local modified_master_config=0
    local config_backup=""
    local created_master_unit=0
    local created_master_update=0
    local db_existed=0
    local ran_init=0
    [[ -f "${effective_data_dir}/pikalot.db" ]] && db_existed=1

    rollback_master_install() {
        if (( created_master_update == 1 )); then
            remove_master_update_service
        fi
        if (( created_master_unit == 1 )); then
            service_disable "$MASTER_SERVICE" >/dev/null 2>&1 || true
            rm -f -- "$MASTER_UNIT"
            service_reload >/dev/null 2>&1 || true
        fi
        if (( created_master_bin_dir == 1 )); then
            rm -rf -- "$MASTER_BIN_DIR"
        fi
        if (( created_master_config == 1 )); then
            rm -f -- "$MASTER_CONFIG"
        elif (( modified_master_config == 1 )) && [[ -n "$config_backup" && -f "$config_backup" ]]; then
            cp -f -- "$config_backup" "$MASTER_CONFIG" 2>/dev/null || true
            set_owner_mode "${MASTER_USER}:${MASTER_USER}" 0600 "$MASTER_CONFIG" 2>/dev/null || true
        fi
        if (( db_existed == 0 && ran_init == 1 )); then
            rm -f -- "${effective_data_dir}/pikalot.db" "${effective_data_dir}/pikalot.db-wal" "${effective_data_dir}/pikalot.db-shm"
        fi
        if (( created_backup_dir == 1 )); then
            rmdir -- "$backup_dir" 2>/dev/null || true
        fi
        if (( created_data_dir == 1 )); then
            rmdir -- "$effective_data_dir" 2>/dev/null || true
        fi
        if (( created_var_base == 1 )); then
            rmdir -- "$VAR_BASE_DIR" 2>/dev/null || true
        fi
        if (( created_etc_base == 1 )); then
            rmdir -- "$ETC_BASE_DIR" 2>/dev/null || true
        fi
        if (( created_opt_base == 1 )); then
            rmdir -- "$OPT_BASE_DIR" 2>/dev/null || true
        fi
        if (( created_master_user == 1 )); then
            delete_master_user >/dev/null 2>&1 || true
        fi
    }

    fail_master_install() {
        local step="$1"
        local msg="$2"
        rollback_master_install
        die "$EXIT_FAIL" "主控安装失败（步骤：${step}）: ${msg}"
    }

    # 创建系统用户 pikalot（已存在则沿用）
    if ! id -u "$MASTER_USER" >/dev/null 2>&1; then
        if ! create_master_user; then
            fail_master_install "创建服务用户" "无法创建系统用户 ${MASTER_USER}"
        fi
        created_master_user=1
    fi

    # 创建目录并设置属主与权限
    if [[ ! -d "$OPT_BASE_DIR" ]]; then
        if ! mkdir -p -- "$OPT_BASE_DIR"; then
            fail_master_install "创建目录" "无法创建 ${OPT_BASE_DIR}"
        fi
        created_opt_base=1
    fi
    if ! set_owner_mode root:root 0755 "$OPT_BASE_DIR"; then
        fail_master_install "设置目录权限" "${OPT_BASE_DIR}"
    fi

    if [[ ! -d "$ETC_BASE_DIR" ]]; then
        if ! mkdir -p -- "$ETC_BASE_DIR"; then
            fail_master_install "创建目录" "无法创建 ${ETC_BASE_DIR}"
        fi
        created_etc_base=1
    fi
    if ! set_owner_mode root:root 0755 "$ETC_BASE_DIR"; then
        fail_master_install "设置目录权限" "${ETC_BASE_DIR}"
    fi

    if [[ ! -d "$VAR_BASE_DIR" ]]; then
        if ! mkdir -p -- "$VAR_BASE_DIR"; then
            fail_master_install "创建目录" "无法创建 ${VAR_BASE_DIR}"
        fi
        created_var_base=1
    fi
    if ! set_owner_mode root:root 0755 "$VAR_BASE_DIR"; then
        fail_master_install "设置目录权限" "${VAR_BASE_DIR}"
    fi

    if [[ ! -d "$MASTER_BIN_DIR" ]]; then
        if ! mkdir -p -- "$MASTER_BIN_DIR"; then
            fail_master_install "创建程序目录" "无法创建 ${MASTER_BIN_DIR}"
        fi
        created_master_bin_dir=1
    fi
    if ! set_owner_mode root:root 0755 "$MASTER_BIN_DIR"; then
        fail_master_install "设置程序目录权限" "${MASTER_BIN_DIR}"
    fi

    if [[ ! -d "$effective_data_dir" ]]; then
        if ! mkdir -p -- "$effective_data_dir"; then
            fail_master_install "创建数据目录" "无法创建 ${effective_data_dir}"
        fi
        created_data_dir=1
    fi
    if ! set_owner_mode "${MASTER_USER}:${MASTER_USER}" 0700 "$effective_data_dir"; then
        fail_master_install "设置数据目录权限" "${effective_data_dir}"
    fi

    if [[ ! -d "$backup_dir" ]]; then
        if ! mkdir -p -- "$backup_dir"; then
            fail_master_install "创建备份目录" "无法创建 ${backup_dir}"
        fi
        created_backup_dir=1
    fi
    if ! set_owner_mode "${MASTER_USER}:${MASTER_USER}" 0700 "$backup_dir"; then
        fail_master_install "设置备份目录权限" "${backup_dir}"
    fi

    # 安装主控与 nexttrace 二进制
    if ! cp -f -- "$master_bin_src" "$MASTER_BIN"; then
        fail_master_install "安装程序文件" "复制 ${MASTER_BIN} 失败"
    fi
    if ! set_owner_mode root:root 0755 "$MASTER_BIN"; then
        fail_master_install "设置程序权限" "${MASTER_BIN}"
    fi

    if ! cp -f -- "$nexttrace_bin_src" "$NEXTTRACE_BIN"; then
        fail_master_install "安装 nexttrace" "复制 ${NEXTTRACE_BIN} 失败"
    fi
    if ! set_owner_mode root:root 0755 "$NEXTTRACE_BIN"; then
        fail_master_install "设置 nexttrace 权限" "${NEXTTRACE_BIN}"
    fi

    # 写入配置并执行 init 或 migrate
    if (( config_existed == 1 )); then
        if (( channel_explicit == 1 )) && [[ "$effective_channel" != "$existing_channel" ]]; then
            config_backup="${work_dir}/master.toml.bak"
            if ! cp -p -- "$MASTER_CONFIG" "$config_backup"; then
                fail_master_install "备份配置文件" "备份 ${MASTER_CONFIG} 失败"
            fi
            modified_master_config=1
            if ! update_toml_key_in_file "$MASTER_CONFIG" "channel" "$(toml_quote_string "$effective_channel")"; then
                fail_master_install "更新渠道配置" "更新 ${MASTER_CONFIG} 的 channel 失败"
            fi
            if ! set_owner_mode "root:${MASTER_USER}" 0640 "$MASTER_CONFIG"; then
                fail_master_install "设置配置文件权限" "${MASTER_CONFIG}"
            fi
        fi
        if ! run_as_master_user "$MASTER_BIN" migrate --config "$MASTER_CONFIG"; then
            fail_master_install "执行数据库迁移" "pikalot-master migrate 失败"
        fi
    else
        if ! write_master_config_file "$MASTER_CONFIG" "$effective_data_dir" "$effective_channel"; then
            fail_master_install "写入配置文件" "写入 ${MASTER_CONFIG} 失败"
        fi
        created_master_config=1
        if ! set_owner_mode "root:${MASTER_USER}" 0640 "$MASTER_CONFIG"; then
            fail_master_install "设置配置文件权限" "${MASTER_CONFIG}"
        fi

        local tmp_pw=""
        local -a init_args=("$MASTER_BIN" init --config "$MASTER_CONFIG" --port "$port" --agent-address "$agent_address")
        if [[ "$agent_tls" == "true" ]]; then
            init_args+=(--agent-tls)
        fi
        if [[ -n "$site_name" ]]; then
            init_args+=(--site-name "$site_name")
        fi
        if [[ -n "$admin_user" ]]; then
            init_args+=(--admin-user "$admin_user")
        fi
        if [[ -n "$admin_password_file" ]]; then
            if ! tmp_pw="$(mktemp "${effective_data_dir}/.admin-pw.XXXXXX")"; then
                fail_master_install "准备管理员密码" "无法创建临时密码文件"
            fi
            TMP_FILES+=("$tmp_pw")
            if ! cat -- "$admin_password_file" > "$tmp_pw"; then
                rm -f -- "$tmp_pw"
                fail_master_install "准备管理员密码" "读取密码文件失败"
            fi
            if ! set_owner_mode "${MASTER_USER}:${MASTER_USER}" 0600 "$tmp_pw"; then
                rm -f -- "$tmp_pw"
                fail_master_install "准备管理员密码" "设置临时密码文件权限失败"
            fi
            init_args+=(--admin-password-file "$tmp_pw")
        fi

        ran_init=1
        local init_rc=0
        run_as_master_user "${init_args[@]}" || init_rc=$?
        if [[ -n "$tmp_pw" ]]; then
            rm -f -- "$tmp_pw"
        fi
        if (( init_rc != 0 )); then
            fail_master_install "初始化主控" "pikalot-master init 失败"
        fi
    fi

    # 注册并启动服务
    if ! render_master_unit > "$MASTER_UNIT"; then
        fail_master_install "写入服务单元" "写入 ${MASTER_UNIT} 失败"
    fi
    created_master_unit=1
    if ! set_owner_mode root:root "$(service_unit_mode)" "$MASTER_UNIT"; then
        fail_master_install "设置服务单元权限" "${MASTER_UNIT}"
    fi

    if ! service_reload; then
        fail_master_install "重载服务配置" "重载失败"
    fi
    if ! service_enable "$MASTER_SERVICE"; then
        fail_master_install "启动服务" "启动 ${MASTER_SERVICE} 失败"
    fi
    if [[ ! -e "$MASTER_UPDATE_DIR" && ! -e "$MASTER_UPDATE_UNIT.service" &&
          ! -e "$MASTER_UPDATE_UNIT.path" && ! -e "$MASTER_UPDATE_UNIT.timer" ]]; then
        created_master_update=1
    fi
    install_master_update_service ||
        fail_master_install "安装主控升级服务" "无法设置更新请求入口"
    sync_manager_entry || fail_master_install "安装管理入口" "无法设置 pika 命令"

    printf '\n主控 v%s 安装完成并已启动。\n' "$target_version"
    if (( config_existed == 1 )); then
        printf '已沿用原有配置文件与数据（%s）。\n' "$MASTER_CONFIG"
    else
        printf '面板服务端口: %s\n' "$port"
        printf '节点对接地址: %s\n' "$agent_address"
        printf '节点 TLS: %s\n' "$( [[ "$agent_tls" == "true" ]] && printf '开启' || printf '关闭' )"
    fi
    printf '反向代理要点：/data/ 可缓存；/api/ 与节点接入路径（/agent/）不缓存且需支持 WebSocket。\n'
}

cmd_install_agent() {
    local version="$1"
    local channel="$2"
    local channel_explicit="$3"
    local server="$4"
    local tls="$5"
    local tls_explicit="$6"
    local secret_file="$7"
    local secret_override="$8"
    local uuid="$9"
    local nic="${10}"
    local nic_explicit="${11}"
    local d_cmd="${12}"
    local d_force="${13}"
    local d_auto="${14}"
    local d_probe="${15}"
    local d_uninst="${16}"

    check_linux_os
    local arch
    arch="$(detect_arch)"
    check_root
    prepare_linux_install agent
    check_commands curl tar sha256sum chown chmod

    if is_component_installed agent; then
        report_already_installed agent
    fi

    local secret="$secret_override"
    if [[ -z "$secret" ]]; then
        if [[ -n "$secret_file" ]]; then
            secret="$(read_secret_from_file "$secret_file")"
        else
            secret="$(trim_whitespace "${PIKALOT_AGENT_SECRET:-}")"
            if [[ -z "$secret" ]]; then
                die "$EXIT_ARG" "缺少连接密钥，请提供 --secret-file 或设置环境变量 PIKALOT_AGENT_SECRET"
            fi
        fi
    fi

    local config_existed=0
    local effective_channel="$channel"
    if [[ -f "$AGENT_CONFIG" ]]; then
        config_existed=1
        if (( channel_explicit == 0 )); then
            local existing_channel=""
            if existing_channel="$(read_toml_string_key "$AGENT_CONFIG" "channel")" && [[ "$existing_channel" == "stable" || "$existing_channel" == "dev" ]]; then
                effective_channel="$existing_channel"
            fi
        fi
    fi

    local nic_allowlist="{}"
    if (( nic_explicit == 1 )); then
        nic_allowlist="$(format_nic_allowlist "$nic")"
    fi

    local target_version
    target_version="$(resolve_target_version agent "$version" "$effective_channel")"

    local work_dir
    work_dir="$(mktemp -d)"
    TMP_DIRS+=("$work_dir")

    printf '正在下载节点端 v%s（渠道: %s）...\n' "$target_version" "$effective_channel"
    local agent_bin_src
    agent_bin_src="$(download_and_extract_component agent "$target_version" "$arch" "$work_dir")"

    local config_backup=""
    if (( config_existed == 1 )); then
        config_backup="${work_dir}/agent.toml.bak"
        cp -p -- "$AGENT_CONFIG" "$config_backup"
    fi

    local created_opt_base=0
    local created_etc_base=0
    local created_agent_bin_dir=0
    local created_agent_config=0
    local modified_agent_config=0
    local created_agent_unit=0

    rollback_agent_install() {
        if (( created_agent_unit == 1 )); then
            service_disable "$AGENT_SERVICE" >/dev/null 2>&1 || true
            rm -f -- "$AGENT_UNIT"
            service_reload >/dev/null 2>&1 || true
        fi
        if (( created_agent_bin_dir == 1 )); then
            rm -rf -- "$AGENT_BIN_DIR"
        fi
        if (( created_agent_config == 1 )); then
            rm -f -- "$AGENT_CONFIG"
        elif (( modified_agent_config == 1 )) && [[ -n "$config_backup" && -f "$config_backup" ]]; then
            cp -f -- "$config_backup" "$AGENT_CONFIG" 2>/dev/null || true
            chmod 0600 -- "$AGENT_CONFIG" 2>/dev/null || true
        fi
        if (( created_etc_base == 1 )); then
            rmdir -- "$ETC_BASE_DIR" 2>/dev/null || true
        fi
        if (( created_opt_base == 1 )); then
            rmdir -- "$OPT_BASE_DIR" 2>/dev/null || true
        fi
    }

    fail_agent_install() {
        local step="$1"
        local msg="$2"
        rollback_agent_install
        die "$EXIT_FAIL" "节点端安装失败（步骤：${step}）: ${msg}"
    }

    if [[ ! -d "$OPT_BASE_DIR" ]]; then
        if ! mkdir -p -- "$OPT_BASE_DIR"; then
            fail_agent_install "创建目录" "无法创建 ${OPT_BASE_DIR}"
        fi
        created_opt_base=1
    fi
    if ! set_owner_mode root:root 0755 "$OPT_BASE_DIR"; then
        fail_agent_install "设置目录权限" "${OPT_BASE_DIR}"
    fi

    if [[ ! -d "$AGENT_BIN_DIR" ]]; then
        if ! mkdir -p -- "$AGENT_BIN_DIR"; then
            fail_agent_install "创建程序目录" "无法创建 ${AGENT_BIN_DIR}"
        fi
        created_agent_bin_dir=1
    fi
    if ! set_owner_mode root:root 0755 "$AGENT_BIN_DIR"; then
        fail_agent_install "设置程序目录权限" "${AGENT_BIN_DIR}"
    fi

    if ! cp -f -- "$agent_bin_src" "$AGENT_BIN"; then
        fail_agent_install "安装程序文件" "复制 ${AGENT_BIN} 失败"
    fi
    if ! set_owner_mode root:root 0755 "$AGENT_BIN"; then
        fail_agent_install "设置程序权限" "${AGENT_BIN}"
    fi

    if [[ ! -d "$ETC_BASE_DIR" ]]; then
        if ! mkdir -p -- "$ETC_BASE_DIR"; then
            fail_agent_install "创建配置目录" "无法创建 ${ETC_BASE_DIR}"
        fi
        created_etc_base=1
    fi
    if ! set_owner_mode root:root 0755 "$ETC_BASE_DIR"; then
        fail_agent_install "设置配置目录权限" "${ETC_BASE_DIR}"
    fi

    if (( config_existed == 1 )); then
        modified_agent_config=1
        if ! apply_agent_reinstall_config "$AGENT_CONFIG" "$server" "$secret" \
            "$tls_explicit" "$tls" "$uuid" "$channel_explicit" "$effective_channel" \
            "$nic_explicit" "$nic_allowlist" \
            "$d_auto" "$d_cmd" "$d_force" "$d_probe" "$d_uninst"; then
            fail_agent_install "更新配置文件" "更新 ${AGENT_CONFIG} 失败"
        fi
    else
        local final_uuid="${uuid,,}"
        if [[ -z "$final_uuid" ]]; then
            if ! final_uuid="$(generate_uuid)"; then
                fail_agent_install "生成节点 UUID" "无法生成标准 UUID"
            fi
        fi
        if ! write_new_agent_config_file "$AGENT_CONFIG" "$server" "$tls" "$secret" "$final_uuid" \
            "$effective_channel" "$nic_allowlist" \
            "$d_auto" "$d_cmd" "$d_force" "$d_probe" "$d_uninst"; then
            fail_agent_install "写入配置文件" "写入 ${AGENT_CONFIG} 失败"
        fi
        created_agent_config=1
    fi
    if ! set_owner_mode root:root 0600 "$AGENT_CONFIG"; then
        fail_agent_install "设置配置文件权限" "${AGENT_CONFIG}"
    fi

    if ! render_agent_unit > "$AGENT_UNIT"; then
        fail_agent_install "写入服务单元" "写入 ${AGENT_UNIT} 失败"
    fi
    created_agent_unit=1
    if ! set_owner_mode root:root "$(service_unit_mode)" "$AGENT_UNIT"; then
        fail_agent_install "设置服务单元权限" "${AGENT_UNIT}"
    fi

    if ! service_reload; then
        fail_agent_install "重载服务配置" "重载失败"
    fi
    if ! service_enable "$AGENT_SERVICE"; then
        fail_agent_install "启动服务" "启动 ${AGENT_SERVICE} 失败"
    fi

    sync_manager_entry || fail_agent_install "安装管理入口" "无法设置 pika 命令"

    if (( config_existed == 1 && tls_explicit == 0 )); then
        printf '节点端 v%s 安装完成并已启动（主控: %s，其余未指定配置项已沿用原值）。\n' \
            "$target_version" \
            "$server"
    else
        printf '节点端 v%s 安装完成并已启动（主控: %s，TLS: %s）。\n' \
            "$target_version" \
            "$server" \
            "$( [[ "$tls" == "true" ]] && printf '开启' || printf '关闭' )"
    fi
}

prepare_upgrade_channel() {
    local config="$1" output="$2" channel="$3" owner="$4"
    local mode=0600
    if [[ "$owner" == "root:${MASTER_USER}" ]]; then mode=0640; fi
    awk -v channel="$channel" '
        function write_channel() { print "channel = \"" channel "\""; written = 1 }
        !section && /^[[:space:]]*\[/ {
            if (!written) write_channel()
            section = 1
        }
        !section && /^[[:space:]]*channel[[:space:]]*=/ {
            if (!written) write_channel()
            next
        }
        { print }
        END { if (!written) write_channel() }
    ' "$config" > "$output" && set_owner_mode "$owner" "$mode" "$output"
}

backup_upgrade_databases() {
    local destination="$1" data_dir="$2" previous="$3" target="$4"
    shift 4
    local database suffix file size available total=0 index=0
    for database in "$@"; do
        for suffix in "" -wal -shm; do
            file="${database}${suffix}"
            if [[ -f "$file" ]]; then
                size="$(stat -c '%s' -- "$file")" || return 1
                total=$((total + size))
            fi
        done
    done
    available="$(df -B1 --output=avail -- "$data_dir" | awk 'NR == 2 {print $1}')" || return 1
    if ! validate_uint "$available" || (( available < total )); then
        err "数据库备份空间不足（需要 ${total} 字节，可用 ${available:-未知} 字节）"
        return 1
    fi

    run_as_master_user install -d -m 0700 -- "$destination" || return 1
    (umask 077; printf 'previous_version=%s\ntarget_version=%s\n' "$previous" "$target" |
        run_as_master_user tee "$destination/versions" >/dev/null) || return 1
    for database in "$@"; do
        index=$((index + 1))
        printf 'database_%s=%s\n' "$index" "$database" |
            run_as_master_user tee -a "$destination/versions" >/dev/null || return 1
        run_as_master_user install -d -m 0700 -- "$destination/$index" || return 1
        for suffix in "" -wal -shm; do
            file="${database}${suffix}"
            if [[ -f "$file" ]]; then
                run_as_master_user install -m 0600 -- "$file" "$destination/$index/${file##*/}" || return 1
            fi
        done
    done
    run_as_master_user chmod 0600 -- "$destination/versions"
}

restore_upgrade_databases() {
    local source="$1"
    shift
    local database suffix file saved index=0
    for database in "$@"; do
        index=$((index + 1))
        run_as_master_user rm -f -- "$database" "$database-wal" "$database-shm" || return 1
        for suffix in "" -wal -shm; do
            file="${database}${suffix}"
            saved="$source/$index/${file##*/}"
            if [[ -f "$saved" ]]; then
                run_as_master_user install -m 0600 -- "$saved" "$file" || return 1
            fi
        done
    done
}

wait_for_master_upgrade_health() {
    local service="$1" deadline="$2" binary="$3" config="$4"
    local port="" state http_status remaining
    while (( SECONDS < deadline )); do
        remaining=$((deadline - SECONDS))
        if [[ "$INIT_SYSTEM" == openrc ]]; then
            state=inactive
            if timeout "$remaining" rc-service "$service" status >/dev/null 2>&1; then state=active; fi
        else
            state="$(timeout "$remaining" systemctl show --property=ActiveState --value "$service")" || return 1
        fi
        if [[ "$state" == active ]]; then
            remaining=$((deadline - SECONDS))
            (( remaining > 0 )) || return 1
            if [[ -z "$port" ]]; then
                port="$(cd / && timeout "$remaining" runuser -u "$MASTER_USER" -- \
                    "$binary" panel-port --config "$config")" || return 1
                if ! validate_port "$port"; then
                    err "新版本程序返回的面板端口无效"
                    return 1
                fi
            fi
            remaining=$((deadline - SECONDS))
            (( remaining > 0 )) || return 1
            (( remaining <= 2 )) || remaining=2
            if http_status="$(curl --silent --noproxy '*' --max-time "$remaining" -o /dev/null -w '%{http_code}' \
                "http://127.0.0.1:$port/api/v1/health")" && [[ "$http_status" == 200 ]] &&
                (( SECONDS < deadline )) && service_active "$service"; then
                return 0
            fi
        fi
        (( SECONDS < deadline )) && sleep 1
    done
    return 1
}

agent_upgrade_service_state() {
    local service="$1" properties
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        local supervisor child
        service_active "$service" || return 1
        supervisor="$(cat "/run/$service.pid")" || return 1
        [[ "$supervisor" =~ ^[1-9][0-9]*$ ]] || return 1
        child="$(cat "/proc/$supervisor/task/$supervisor/children")" || return 1
        [[ "$child" =~ ^([1-9][0-9]*)[[:space:]]*$ ]] || return 1
        kill -0 "${BASH_REMATCH[1]}" || return 1
        printf '%s' "${BASH_REMATCH[1]}"
        return
    fi
    properties="$(systemctl show --property=ActiveState,MainPID,NRestarts "$service")" || return 1
    [[ "$properties" =~ (^|$'\n')ActiveState=active($'\n'|$) ]] || return 1
    [[ "$properties" =~ (^|$'\n')MainPID=[1-9][0-9]*($'\n'|$) ]] || return 1
    [[ "$properties" =~ (^|$'\n')NRestarts=[0-9]+($'\n'|$) ]] || return 1
    printf '%s' "$properties"
}

wait_for_agent_upgrade_health() {
    local service="$1" initial current second
    if [[ "$INIT_SYSTEM" == openrc ]]; then
        local deadline=$((SECONDS + 3))
        until initial="$(agent_upgrade_service_state "$service" 2>/dev/null)"; do
            (( SECONDS < deadline )) || return 1
            sleep 0.1
        done
    else
        initial="$(agent_upgrade_service_state "$service")" || return 1
    fi
    for (( second = 0; second < 30; second++ )); do
        sleep 1 || return 1
        current="$(agent_upgrade_service_state "$service")" || return 1
        [[ "$current" == "$initial" ]] || return 1
    done
}

finish_upgrade() {
    local result="$1"
    trap '' HUP INT TERM
    local preserve_work=0
    if [[ -n "$backup_work" && -d "$backup_work/previous" && -d "$backup_work/new" ]]; then
        if ! run_as_master_user mv -T -- "$backup_work/previous" "$backup_dir"; then
            err "还原原备份目录失败，备份保留在 $backup_work"
            preserve_work=1
        fi
    fi
    if (( service_stopping )); then
        local rolled_back=1
        if [[ -d "$work_dir/old" ]]; then
            if (( service_starting )) && ! service_action stop "$service"; then
                rolled_back=0
            elif ! rm -rf -- "$bin_dir" || ! mv -T -- "$work_dir/old" "$bin_dir"; then
                rolled_back=0
            elif [[ -n "${databases[0]-}" ]] && ! restore_upgrade_databases "$backup_dir" "${databases[@]}"; then
                rolled_back=0
            fi
        fi
        if (( rolled_back == 0 )); then
            err "回滚失败。程序工作目录：$work_dir；数据库备份目录：${backup_dir:--}"
            service_log_hint "$service" >&2
            exit "$EXIT_FAIL"
        fi
        if service_action start "$service"; then
            err "已恢复并启动 $component v$current_version"
        else
            err "已恢复 $component v$current_version，启动旧版本失败"
        fi
        service_log_hint "$service" >&2
    fi
    if (( preserve_work == 0 )); then
        if [[ -n "$backup_work" ]]; then
            run_as_master_user rm -rf -- "$backup_work" || true
        fi
        cleanup
    fi
    exit "$result"
}

cmd_upgrade() {
    local component="$1" requested_version="$2" channel="$3" channel_explicit="$4"
    check_linux_os
    check_root
    check_service_commands
    check_commands curl tar sha256sum flock install
    if [[ "$component" == master ]]; then
        check_commands runuser timeout df stat
    fi
    local arch service bin_dir bin_name config config_owner
    arch="$(detect_arch)"
    service="$(component_service_name "$component")"
    bin_dir="$(component_bin_dir "$component")"
    bin_name="pikalot-$component"
    config="$AGENT_CONFIG"
    config_owner=root:root
    if [[ "$component" == master ]]; then
        config="$MASTER_CONFIG"
        config_owner="root:${MASTER_USER}"
    fi
    [[ -d "$OPT_BASE_DIR" ]] || die "$EXIT_FAIL" "$component 未安装"
    # 锁定安装根目录，替换程序目录时锁仍然有效。
    exec 9< "$OPT_BASE_DIR" || die "$EXIT_FAIL" "无法打开升级锁"
    flock -n 9 || die "$EXIT_FAIL" "已有升级正在执行"
    if [[ ! -x "$bin_dir/$bin_name" ]] || ! service_registered "$service"; then
        die "$EXIT_FAIL" "$component 未安装或安装不完整"
    fi

    local existing_channel="" target_version current_version version_output
    [[ -f "$config" ]] || die "$EXIT_FAIL" "配置文件不存在：$config"
    if existing_channel="$(read_toml_string_key "$config" channel)" &&
        (( channel_explicit == 0 )) && [[ "$existing_channel" == stable || "$existing_channel" == dev ]]; then
        channel="$existing_channel"
    fi
    if (( channel_explicit == 0 )); then
        if [[ "$component" == master ]]; then
            local configured_channel
            if configured_channel="$(run_as_master_user "$bin_dir/$bin_name" update-channel --config "$config" 2>/dev/null)" &&
                [[ "$configured_channel" == stable || "$configured_channel" == dev ]]; then
                channel="$configured_channel"
            fi
        elif [[ -f "${config%/*}/update-policy" ]]; then
            IFS= read -r channel < "${config%/*}/update-policy"
        fi
    fi
    version_output="$("$bin_dir/$bin_name" --version)" || die "$EXIT_FAIL" "无法读取已安装版本"
    if [[ "$component" == master ]]; then
        current_version="$(awk '/^主控版本: / { print $2; exit }' <<< "$version_output")"
    else
        version_output="${version_output%%$'\n'*}"
        current_version="${version_output#pikalot-agent }"
    fi
    [[ "$current_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(\+[0-9a-fA-F]+)?$ ]] || die "$EXIT_FAIL" "无法读取已安装版本"
    target_version="$(resolve_target_version "$component" "$requested_version" "$channel" 1 "$current_version")" || exit "$?"

    local staged_config="" config_work
    if [[ "$existing_channel" != "$channel" ]]; then
        config_work="$(mktemp -d "${config%/*}/.upgrade-$component.XXXXXX")" ||
            die "$EXIT_FAIL" "创建临时配置目录失败"
        TMP_DIRS+=("$config_work")
        staged_config="$config_work/channel.toml"
        prepare_upgrade_channel "$config" "$staged_config" "$channel" "$config_owner" ||
            die "$EXIT_FAIL" "准备渠道配置失败"
    fi
    if [[ -z "$target_version" ]]; then
        if [[ -n "$staged_config" ]]; then
            mv -fT -- "$staged_config" "$config" || die "$EXIT_FAIL" "写入升级渠道失败"
        fi
        if [[ "$component" == master ]] && (( channel_explicit == 1 )) &&
            run_as_master_user "$bin_dir/$bin_name" update-channel --config "$config" >/dev/null 2>&1; then
            run_as_master_user "$bin_dir/$bin_name" update-channel --config "$config" --channel "$channel" >/dev/null ||
                die "$EXIT_FAIL" "写入主控更新通道失败"
        fi
        if [[ "$component" == master ]]; then
            if ! install_master_update_service; then
                die "$EXIT_FAIL" "安装主控升级服务失败"
            fi
        fi
        sync_manager_entry || die "$EXIT_FAIL" "安装管理入口失败"
        printf '%s 已是最新版本（当前 v%s）。\n' "$component" "$current_version"
        return "$EXIT_OK"
    fi

    local work_dir="" backup_work="" backup_dir=""
    local service_stopping=0 service_starting=0
    local -a databases=()
    trap 'finish_upgrade "$?"' EXIT
    trap 'die "$EXIT_FAIL" "升级中断"' HUP INT TERM
    work_dir="$(mktemp -d "$OPT_BASE_DIR/.upgrade-$component.XXXXXX")" || die "$EXIT_FAIL" "创建升级目录失败"
    TMP_DIRS+=("$work_dir")
    chmod 0755 -- "$work_dir" || die "$EXIT_FAIL" "设置升级目录权限失败"
    printf '正在下载 %s v%s（渠道：%s）…\n' "$component" "$target_version" "$channel"
    local binary nexttrace
    binary="$(download_and_extract_component "$component" "$target_version" "$arch" "$work_dir")" || exit "$?"
    if ! install -d -o root -g root -m 0755 -- "$work_dir/new" ||
        ! install -o root -g root -m 0755 -- "$binary" "$work_dir/new/$bin_name"; then
        die "$EXIT_FAIL" "准备新程序失败"
    fi
    if [[ "$component" == master ]]; then
        nexttrace="$(download_and_verify_nexttrace "$arch" "$work_dir")" || exit "$?"
        install -o root -g root -m 0755 -- "$nexttrace" "$work_dir/new/nexttrace" ||
            die "$EXIT_FAIL" "准备 nexttrace 失败"
    fi

    service_stopping=1
    service_action stop "$service" || die "$EXIT_FAIL" "停止 $service 失败"
    if [[ "$component" == master ]]; then
        local pending data_dir history_db database
        pending="$(cd / && run_as_master_user "$work_dir/new/$bin_name" migrate --check --config "$config")" ||
            die "$EXIT_FAIL" "检查数据库迁移失败"
        if [[ -n "$pending" ]]; then
            data_dir="$(read_toml_string_key "$config" data_dir)" || data_dir="$MASTER_DEFAULT_DATA_DIR"
            history_db="$(read_toml_string_key "$config" history_db_path)" || history_db=""
            [[ "$data_dir" == /* ]] || data_dir="/$data_dir"
            if [[ -z "$history_db" ]]; then history_db="${data_dir%/}/history.db"; fi
            if [[ -n "$history_db" && "$history_db" != /* ]]; then
                history_db="/$history_db"
            fi
            while IFS= read -r database; do
                [[ "$database" == /* ]] || database="/$database"
                if [[ "$database" != "${data_dir%/}/pikalot.db" && "$database" != "$history_db" ]]; then
                    die "$EXIT_FAIL" "迁移检查返回了未知数据库：$database"
                fi
                databases+=("$database")
            done <<< "$pending"
            backup_dir="${data_dir%/}/backup"
            backup_work="$(run_as_master_user mktemp -d "${data_dir%/}/.upgrade-backup.XXXXXX")" ||
                die "$EXIT_FAIL" "创建临时备份目录失败"
            backup_upgrade_databases "$backup_work/new" "$data_dir" "$current_version" "$target_version" "${databases[@]}" ||
                die "$EXIT_FAIL" "备份数据库失败"
            if [[ -d "$backup_dir" ]]; then
                run_as_master_user mv -T -- "$backup_dir" "$backup_work/previous" || die "$EXIT_FAIL" "保留上次备份失败"
            fi
            run_as_master_user mv -T -- "$backup_work/new" "$backup_dir" || die "$EXIT_FAIL" "保存本次备份失败"
        fi
    fi

    if ! mv -T -- "$bin_dir" "$work_dir/old" || ! mv -T -- "$work_dir/new" "$bin_dir"; then
        die "$EXIT_FAIL" "替换 $component 程序失败"
    fi
    if [[ -n "${databases[0]-}" ]] && ! (cd / && run_as_master_user "$bin_dir/$bin_name" migrate --config "$config"); then
        die "$EXIT_FAIL" "执行数据库迁移失败"
    fi
    service_starting=1
    if [[ "$component" == master ]]; then
        local deadline=$((SECONDS + 30))
        if [[ "$INIT_SYSTEM" == openrc ]]; then
            timeout 30 rc-service "$service" start || die "$EXIT_FAIL" "启动新版本失败"
        else
            timeout 30 systemctl start --no-block "$service" || die "$EXIT_FAIL" "启动新版本失败"
        fi
        wait_for_master_upgrade_health "$service" "$deadline" "$bin_dir/$bin_name" "$config" ||
            die "$EXIT_FAIL" "主控健康检查失败"
    else
        service_action start "$service" || die "$EXIT_FAIL" "启动新版本失败"
        wait_for_agent_upgrade_health "$service" || die "$EXIT_FAIL" "节点端在 30 秒观察期内退出"
    fi

    trap '' HUP INT TERM
    if [[ -n "$staged_config" ]]; then
        mv -fT -- "$staged_config" "$config" || die "$EXIT_FAIL" "写入升级渠道失败"
    fi
    if [[ "$component" == master ]] && (( channel_explicit == 1 )) &&
        run_as_master_user "$bin_dir/$bin_name" update-channel --config "$config" >/dev/null 2>&1; then
        run_as_master_user "$bin_dir/$bin_name" update-channel --config "$config" --channel "$channel" >/dev/null ||
            die "$EXIT_FAIL" "写入主控更新通道失败"
    fi
    service_stopping=0
    if [[ "$component" == master ]]; then
        install_master_update_service ||
            die "$EXIT_FAIL" "安装主控升级服务失败"
    fi
    sync_manager_entry || die "$EXIT_FAIL" "安装管理入口失败"
    printf '%s 已从 v%s 升级到 v%s。\n' "$component" "$current_version" "$target_version"
    exit "$EXIT_OK"
}

parse_and_run_upgrade() {
    local component="$1" version="" channel=stable channel_explicit=0
    shift
    while (( $# > 0 )); do
        case "$1" in
            --version)
                if (( $# < 2 )) || [[ ! "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+(\+[0-9a-fA-F]+)?$ ]]; then
                    die "$EXIT_ARG" "参数 --version 须为 X.Y.Z 或 X.Y.Z+提交哈希"
                fi
                version="$2"
                shift 2
                ;;
            --channel)
                if (( $# < 2 )) || [[ "$2" != stable && "$2" != dev ]]; then
                    die "$EXIT_ARG" "参数 --channel 须为 stable 或 dev"
                fi
                channel="$2"
                channel_explicit=1
                shift 2
                ;;
            --yes|--non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done
    cmd_upgrade "$component" "$version" "$channel" "$channel_explicit"
}

cmd_uninstall() {
    local component="$1"
    local purge="$2"

    check_linux_os
    check_root
    check_service_commands

    local service_name bin_dir unit_path
    service_name="$(component_service_name "$component")"
    bin_dir="$(component_bin_dir "$component")"
    unit_path="$(component_unit_path "$component")"

    local installed=0
    if is_component_installed "$component"; then
        installed=1
    fi

    if (( installed == 0 && purge == 0 )); then
        die "$EXIT_FAIL" "${component} 未安装"
    fi

    if (( installed == 1 )); then
        if [[ "$component" == master ]]; then
            remove_master_update_service
        fi
        service_disable "$service_name" >/dev/null 2>&1 || true
        rm -f -- "$unit_path"
        service_reload
        if [[ "$INIT_SYSTEM" == openrc ]]; then
            rm -f -- "$OPENRC_LOG_DIR/$service_name.log"
        fi
        rm -rf -- "$bin_dir"
        rmdir -- "$OPT_BASE_DIR" 2>/dev/null || true
    fi

    if (( purge == 1 )); then
        if [[ "$component" == "agent" ]]; then
            rm -f -- "$AGENT_CONFIG"
            rmdir -- "$ETC_BASE_DIR" 2>/dev/null || true
        else
            local data_dir="$MASTER_DEFAULT_DATA_DIR"
            if [[ -f "$MASTER_CONFIG" ]]; then
                local cfg_data_dir=""
                if cfg_data_dir="$(read_toml_string_key "$MASTER_CONFIG" "data_dir")" && [[ -n "$cfg_data_dir" ]]; then
                    data_dir="$cfg_data_dir"
                fi
            fi
            rm -f -- "$MASTER_CONFIG"
            if [[ -n "$data_dir" && "$data_dir" != "/" && -d "$data_dir" ]]; then
                rm -rf -- "$data_dir"
            fi
            rmdir -- "$VAR_BASE_DIR" 2>/dev/null || true
            rmdir -- "$ETC_BASE_DIR" 2>/dev/null || true
            if id -u "$MASTER_USER" >/dev/null 2>&1; then
                delete_master_user
            fi
        fi
    fi

    sync_manager_entry || die "$EXIT_FAIL" "清理管理入口失败"
    rmdir -- "$OPT_BASE_DIR" 2>/dev/null || true
    if (( purge == 1 )); then
        printf '%s 已卸载并清除配置与数据。\n' "$component"
    else
        printf '%s 已卸载（已保留配置与数据）。\n' "$component"
    fi
}

parse_and_run_install_master() {
    local version=""
    local channel="stable"
    local channel_explicit=0
    local port="8008"
    local agent_address=""
    local agent_tls="false"
    local agent_tls_explicit=""
    local data_dir="$MASTER_DEFAULT_DATA_DIR"
    local site_name=""
    local admin_user=""
    local admin_password_file=""

    while (( $# > 0 )); do
        case "$1" in
            --version)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --version 缺少值"
                fi
                version="$2"
                shift 2
                ;;
            --channel)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --channel 缺少值"
                fi
                if [[ "$2" != "stable" && "$2" != "dev" ]]; then
                    die "$EXIT_ARG" "参数 --channel 须为 stable 或 dev"
                fi
                channel="$2"
                channel_explicit=1
                shift 2
                ;;
            --port)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --port 缺少值"
                fi
                if ! validate_port "$2"; then
                    die "$EXIT_ARG" "参数 --port 须为 1–65535 的整数"
                fi
                port="$((10#$2))"
                shift 2
                ;;
            --agent-address)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --agent-address 缺少值"
                fi
                if ! validate_endpoint "$2"; then
                    die "$EXIT_ARG" "参数 --agent-address 须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
                fi
                agent_address="$2"
                shift 2
                ;;
            --agent-tls)
                if [[ "$agent_tls_explicit" == "false" ]]; then
                    die "$EXIT_ARG" "--agent-tls 与 --no-agent-tls 不能同时指定"
                fi
                agent_tls="true"
                agent_tls_explicit="true"
                shift
                ;;
            --no-agent-tls)
                if [[ "$agent_tls_explicit" == "true" ]]; then
                    die "$EXIT_ARG" "--agent-tls 与 --no-agent-tls 不能同时指定"
                fi
                agent_tls="false"
                agent_tls_explicit="false"
                shift
                ;;
            --data-dir)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --data-dir 缺少值"
                fi
                data_dir="$2"
                shift 2
                ;;
            --site-name)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --site-name 缺少值"
                fi
                site_name="$2"
                shift 2
                ;;
            --admin-user)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --admin-user 缺少值"
                fi
                admin_user="$2"
                shift 2
                ;;
            --admin-password-file)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --admin-password-file 缺少值"
                fi
                admin_password_file="$2"
                shift 2
                ;;
            --yes|--non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    if [[ -z "$agent_address" ]]; then
        die "$EXIT_ARG" "缺少必填参数: --agent-address"
    fi

    cmd_install_master "$version" "$channel" "$channel_explicit" "$port" "$agent_address" \
        "$agent_tls" "$data_dir" "$site_name" "$admin_user" "$admin_password_file"
}

parse_and_run_install_agent() {
    local version=""
    local channel="stable"
    local channel_explicit=0
    local server=""
    local tls="false"
    local tls_explicit=0
    local secret_file=""
    local uuid=""
    local nic=""
    local nic_explicit=0
    local d_cmd="false"
    local d_force="false"
    local d_auto="false"
    local d_probe="false"
    local d_uninst="false"

    while (( $# > 0 )); do
        case "$1" in
            --version)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --version 缺少值"
                fi
                version="$2"
                shift 2
                ;;
            --channel)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --channel 缺少值"
                fi
                if [[ "$2" != "stable" && "$2" != "dev" ]]; then
                    die "$EXIT_ARG" "参数 --channel 须为 stable 或 dev"
                fi
                channel="$2"
                channel_explicit=1
                shift 2
                ;;
            --server)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --server 缺少值"
                fi
                if ! validate_endpoint "$2"; then
                    die "$EXIT_ARG" "参数 --server 须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
                fi
                server="$2"
                shift 2
                ;;
            --tls)
                tls="true"
                tls_explicit=1
                shift
                ;;
            --secret-file)
                if (( $# < 2 )) || [[ "$2" == --* ]] || [[ -z "$2" ]]; then
                    die "$EXIT_ARG" "参数 --secret-file 缺少值"
                fi
                secret_file="$2"
                shift 2
                ;;
            --uuid)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --uuid 缺少值"
                fi
                if ! validate_uuid "$2"; then
                    die "$EXIT_ARG" "参数 --uuid 须为标准 UUID 字符串"
                fi
                uuid="$2"
                shift 2
                ;;
            --nic)
                if (( $# < 2 )) || [[ "$2" == --* ]]; then
                    die "$EXIT_ARG" "参数 --nic 缺少值"
                fi
                nic="$2"
                nic_explicit=1
                shift 2
                ;;
            --disable-command-execute)
                d_cmd="true"
                shift
                ;;
            --disable-force-update)
                d_force="true"
                shift
                ;;
            --disable-auto-update)
                d_auto="true"
                shift
                ;;
            --disable-probe)
                d_probe="true"
                shift
                ;;
            --disable-remote-uninstall)
                d_uninst="true"
                shift
                ;;
            --yes|--non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    if [[ -z "$server" ]]; then
        die "$EXIT_ARG" "缺少必填参数: --server"
    fi
    if [[ -z "$secret_file" && -z "${PIKALOT_AGENT_SECRET:-}" ]]; then
        die "$EXIT_ARG" "缺少连接密钥，请提供 --secret-file 或设置环境变量 PIKALOT_AGENT_SECRET"
    fi

    cmd_install_agent "$version" "$channel" "$channel_explicit" "$server" "$tls" "$tls_explicit" \
        "$secret_file" "" "$uuid" "$nic" "$nic_explicit" \
        "$d_cmd" "$d_force" "$d_auto" "$d_probe" "$d_uninst"
}

parse_and_run_install() {
    local component="$1"
    shift
    case "$component" in
        master) parse_and_run_install_master "$@" ;;
        agent)  parse_and_run_install_agent "$@" ;;
    esac
}

parse_and_run_uninstall() {
    local component="$1"
    shift
    local yes=0
    local purge=0

    while (( $# > 0 )); do
        case "$1" in
            --yes)
                yes=1
                shift
                ;;
            --purge)
                purge=1
                shift
                ;;
            --non-interactive)
                shift
                ;;
            *)
                die "$EXIT_ARG" "未知参数: $1"
                ;;
        esac
    done

    if (( yes == 0 )); then
        die "$EXIT_ARG" "无头模式卸载必须指定 --yes"
    fi

    cmd_uninstall "$component" "$purge"
}

prompt_yes_no_default_no() {
    local prompt="$1"
    local input=""
    while true; do
        printf '%s [y/N]: ' "$prompt"
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        case "${input,,}" in
            ""|n|no) return 1 ;;
            y|yes)   return 0 ;;
            *)       err "请输入 y 或 n（默认 N）" ;;
        esac
    done
}

logs_interactive() {
    local component="$1"
    local lines=""
    local input=""
    while true; do
        printf '显示行数（留空使用默认）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if [[ -z "$input" ]]; then
            lines=""
            break
        fi
        if validate_uint "$input" && (( 10#$input >= 1 )); then
            lines="$((10#$input))"
            break
        fi
        err "行数须为正整数"
    done

    local follow=0
    if prompt_yes_no_default_no "是否持续跟踪（--follow）？"; then
        follow=1
    fi
    cmd_logs "$component" "$lines" "$follow"
}

config_master_interactive() {
    cmd_config_master_show
    if ! prompt_yes_no_default_no "是否修改连接设置（端口、节点对接地址、TLS）？"; then
        return "$EXIT_OK"
    fi

    local port="" agent_address="" agent_tls="" input=""
    while true; do
        printf '面板服务端口（留空不修改）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if [[ -z "$input" ]]; then
            break
        fi
        if validate_port "$input"; then
            port="$((10#$input))"
            break
        fi
        err "端口无效，请输入 1–65535 的整数"
    done

    while true; do
        printf '节点对接地址（域名或 IP:端口，留空不修改）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        if [[ -z "$input" ]]; then
            break
        fi
        if validate_endpoint "$input"; then
            agent_address="$input"
            break
        fi
        err "节点对接地址无效，须为 域名/IPv4/[IPv6]:端口（端口 1–65535）"
    done

    while true; do
        printf '节点是否使用 TLS（y/n，留空不修改）: '
        IFS= read -r input || die "$EXIT_FAIL" "读取输入失败"
        input="$(trim_whitespace "$input")"
        case "${input,,}" in
            "")
                break
                ;;
            y|yes)
                agent_tls="true"
                break
                ;;
            n|no)
                agent_tls="false"
                break
                ;;
            *)
                err "请输入 y、n 或留空"
                ;;
        esac
    done

    if [[ -z "$port" && -z "$agent_address" && -z "$agent_tls" ]]; then
        printf '未修改任何配置项。\n'
        return "$EXIT_OK"
    fi

    cmd_config_master_set "$port" "$agent_address" "$agent_tls"
}

config_agent_interactive() {
    cmd_config_agent_show
    local key="" val=""
    printf '输入要修改的配置项名（直接回车返回）: '
    IFS= read -r key || die "$EXIT_FAIL" "读取输入失败"
    key="$(trim_whitespace "$key")"
    if [[ -z "$key" ]]; then
        return "$EXIT_OK"
    fi

    if [[ "$key" == "secret" ]]; then
        printf '新连接密钥: '
        IFS= read -r -s val || die "$EXIT_FAIL" "读取输入失败"
        printf '\n'
    else
        printf '请输入 %s 的新值: ' "$key"
        IFS= read -r val || die "$EXIT_FAIL" "读取输入失败"
    fi

    cmd_config_agent_set "${key}=${val}"
}

main() {
    check_bash_version

    local proxy=''
    local -a args=()
    while (( $# )); do
        if [[ "$1" == --proxy ]]; then
            if [[ -n "$proxy" || $# -lt 2 || ! "$2" =~ ^(https://)?[a-zA-Z0-9][a-zA-Z0-9.-]*(:[0-9]+)?(/[a-zA-Z0-9._~/-]*)?$ ]]; then
                printf '%s\n' '--proxy 需要一个 HTTPS 镜像域名或 URL，且只能指定一次。' >&2
                return "$EXIT_ARG"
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
        return "$EXIT_ARG"
    fi
    if [[ -n "$proxy" ]]; then
        GITHUB_PROXY_PREFIX="https://${proxy#https://}"
        GITHUB_PROXY_PREFIX="${GITHUB_PROXY_PREFIX%/}/"
        GITHUB_PROXY_PREFIXES=("$GITHUB_PROXY_PREFIX")
        GITHUB_PROXY_READY=1
    fi
    if (( $# == 0 )); then
        die "$EXIT_ARG" "请指定 install、upgrade 或 uninstall 及组件；已安装时输入 pika 打开菜单"
    fi
    case "$1" in
        install|upgrade|--interactive-install)
            if (( GITHUB_PROXY_READY == 0 )); then
                configure_github_proxy "${2:-}"
            elif [[ -n "$GITHUB_PROXY_PREFIX" && -z "${GITHUB_PROXY_PREFIXES[0]}" ]]; then
                GITHUB_PROXY_PREFIXES=("$GITHUB_PROXY_PREFIX")
            fi ;;
    esac
    if [[ "$1" == --interactive-* && $# == 2 && -t 0 && -t 1 ]]; then
        case "$1:$2" in
            --interactive-install:master) install_master_interactive; return ;;
            --interactive-install:agent) install_agent_interactive; return ;;
            --interactive-logs:master|--interactive-logs:agent) logs_interactive "$2"; return ;;
            --interactive-config:master) config_master_interactive; return ;;
            --interactive-config:agent) config_agent_interactive; return ;;
        esac
    fi

    local cmd="$1"
    shift

    case "$cmd" in
        start|stop|restart|status|logs|config|install|upgrade|uninstall)
            ;;
        --non-interactive)
            die "$EXIT_ARG" "非交互模式必须指定命令与组件"
            ;;
        *)
            die "$EXIT_ARG" "未知命令: ${cmd}"
            ;;
    esac

    if (( $# == 0 )); then
        die "$EXIT_ARG" "缺少组件，请指定 master 或 agent"
    fi

    local component="$1"
    shift

    case "$component" in
        master|agent)
            ;;
        *)
            die "$EXIT_ARG" "未知组件: ${component}（仅支持 master 或 agent）"
            ;;
    esac

    case "$cmd" in
        start|stop|restart)
            parse_and_run_service_action "$cmd" "$component" "$@"
            ;;
        status)
            parse_and_run_status "$component" "$@"
            ;;
        logs)
            parse_and_run_logs "$component" "$@"
            ;;
        config)
            parse_and_run_config "$component" "$@"
            ;;
        install)
            parse_and_run_install "$component" "$@"
            ;;
        uninstall)
            parse_and_run_uninstall "$component" "$@"
            ;;
        upgrade)
            parse_and_run_upgrade "$component" "$@"
            ;;
    esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    main "$@"
fi
