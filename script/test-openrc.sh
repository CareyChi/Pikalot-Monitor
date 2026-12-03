#!/usr/bin/env bash
set -euo pipefail

# 本测试仅在 CI 的一次性 Alpine 容器内执行。
[[ -f /.dockerenv && -f /etc/alpine-release ]]
component="$1"
binary="$2"
[[ "$component" == master || "$component" == agent ]]
script_dir="$(cd -- "$(dirname -- "$0")" && pwd -P)"
fixture="$(mktemp -d)"
trap 'rm -rf -- "$fixture"' EXIT
export fixture
mkdir -p /run/openrc
printf 'default\n' > /run/openrc/softlevel
printf '\nrc_sys="docker"\nrc_cgroup_mode="none"\n' >> /etc/rc.conf

cp -- "$binary" "$fixture/pikalot-$component"
chmod 0755 "$fixture/pikalot-$component"
asset="pikalot-$component-linux-amd64.tar.gz"
tar -czf "$fixture/$asset" -C "$fixture" "pikalot-$component"
cp -- "$script_dir/pikalot.sh" "$fixture/pikalot.sh"
if [[ "$component" == master ]]; then
    printf '#!/bin/sh\nexit 0\n' > "$fixture/nexttrace_linux_amd64"
    nexttrace_sha="$(sha256sum "$fixture/nexttrace_linux_amd64")"
    sed -i "s|^readonly NEXTTRACE_SHA256_AMD64=.*|readonly NEXTTRACE_SHA256_AMD64=\"${nexttrace_sha%% *}\"|" "$fixture/pikalot.sh"
fi
(cd "$fixture" && sha256sum "$asset" > SHA256SUMS)

curl() {
    local url="${!#}"
    case "$url" in
        https://blog.cloudflare.com/cdn-cgi/trace) printf 'ip=192.0.2.1\nloc=JP\n' ;;
        */pikalot.sh) cat -- "$fixture/pikalot.sh" ;;
        */pikalot-*-linux-amd64.tar.gz|*/SHA256SUMS|*/nexttrace_linux_amd64)
            cp -- "$fixture/${url##*/}" "$3"
            ;;
        http://127.0.0.1:8008/*) command curl "$@" ;;
        *) return 1 ;;
    esac
}
export -f curl

manager() { bash "$script_dir/online.sh" "$@"; }

wait_file() {
    local file="$1" expected="$2" i
    for ((i = 0; i < 80; i++)); do
        if [[ -f "$file" && $(<"$file") == "$expected" ]]; then return 0; fi
        sleep 0.25
    done
    return 1
}

if [[ "$component" == master ]]; then
    manager install master --version 1.0.0 --port 8008 --agent-address 127.0.0.1:8008 --non-interactive
    command curl --retry 10 --retry-connrefused --retry-delay 1 -fsS http://127.0.0.1:8008/api/v1/health
    rc-service pikalot-master-update status
    runuser -u pikalot -- rc-service pikalot-master-update status
    update=/opt/pikalot/master-update
    runuser -u pikalot -- touch "$update/requests/auto-on"
    wait_file "$update/timer-result" on
    [[ -f "$update/automatic" ]]
    runuser -u pikalot -- touch "$update/requests/auto-off"
    wait_file "$update/timer-result" off
    [[ ! -e "$update/automatic" ]]
else
    PIKALOT_AGENT_SECRET=alpine-fixture-secret manager install agent --version 1.0.0 \
        --server 127.0.0.1:8008 --non-interactive
fi

service="pikalot-$component"
[[ -L "/etc/runlevels/default/$service" && -x "/etc/init.d/$service" ]]
[[ -x /usr/local/bin/pika && ! -e /opt/pikalot/manager/pikalot.sh ]]
grep -Fq ' manage "$@"' /usr/local/bin/pika
manager() { /usr/local/bin/pika "$@"; }
manager status "$component" --json | grep -q '"service":"running"'
manager logs "$component" --lines 5
manager stop "$component"
manager status "$component" --json | grep -q '"service":"stopped"'
manager start "$component"
manager restart "$component"
manager status "$component" --json | grep -q '"service":"running"'

manager upgrade "$component" --version 1.0.0 --non-interactive
manager status "$component" --json | grep -q '"service":"running"'
manager uninstall "$component" --purge --yes
[[ ! -e "/opt/pikalot/$component" && ! -e "/etc/pikalot/$component.toml" ]]
[[ ! -e "/etc/init.d/$service" && ! -L "/etc/runlevels/default/$service" ]]
[[ ! -e /usr/local/bin/pika && ! -e /opt/pikalot/manager/pikalot.sh ]]
printf 'PASS: Alpine %s OpenRC %s\n' "$(cat /etc/alpine-release)" "$component"
