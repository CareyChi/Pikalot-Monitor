#!/usr/bin/env bash
set -euo pipefail

export LC_ALL=C.UTF-8
test_dir="$(mktemp -d)"
test_dir="$(cd -- "$test_dir" && pwd -P)"
trap 'rm -rf -- "$test_dir"' EXIT
trap 'printf "FAIL %s（断言行 %s）\n" "${scenario:-准备}" "$LINENO" >&2' ERR

real_install="$(command -v install)"
real_chmod="$(command -v chmod)"
export real_install real_chmod

fake_command() {
    local command_name="$1"
    shift
    local service url count
    local -a args
    case "$command_name" in
    uname)
        case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; esac
        ;;
    id)
        [[ "$1" == -u ]]
        echo 0
        ;;
    flock)
        [[ "$2" == 9 ]] && { [[ "$1" == -x ]] || [[ "$1" == -n && "$scenario" != locked ]]; }
        ;;
    install)
        printf 'install %s\n' "$*" >> "$events"
        args=()
        while (( $# )); do
            case "$1" in
                -o|-g) shift 2 ;;
                *) args+=("$1"); shift ;;
            esac
        done
        if [[ "$OSTYPE" == msys && "${args[0]}" == -d ]]; then
            local dir
            for dir in "${args[@]:${#args[@]}-2}"; do
                [[ "$dir" == -- ]] || mkdir -p -- "$dir"
            done
        else
            "$real_install" "${args[@]}"
        fi
        ;;
    chown)
        printf 'chown %s\n' "$*" >> "$events"
        ;;
    chmod)
        printf 'chmod %s\n' "$*" >> "$events"
        if [[ "$OSTYPE" != msys || "$1" != 0600 ]]; then
            "$real_chmod" "$@"
        fi
        ;;
    df)
        echo 'Avail'
        if [[ "$scenario" == disk-full ]]; then echo 0; else echo 1048576; fi
        ;;
    curl)
        url="${!#}"
        printf 'curl %s\n' "$url" >> "$events"
        case "$url" in
            https://blog.cloudflare.com/cdn-cgi/trace)
                printf 'ip=192.0.2.1\nloc=%s\n' "${test_region:-JP}"
                ;;
            */releases\?*)
                if [[ "$scenario" == switch-channel || "$scenario" == config-channel ]]; then
                    printf '%s\n' '[{"tag_name":"agent-v1.0.0+abcdef12","draft":false,"prerelease":true,"published_at":"2026-11-30T00:00:00Z"}]'
                elif [[ "$url" == *'&page=2' ]]; then
                    printf '%s\n' '[{"tag_name":"agent-v1.0.0","draft":false,"prerelease":false,"published_at":"2026-11-30"}]'
                else
                    printf '[%s' '{"tag_name":"agent-v0.9.0","draft":false,"prerelease":false}'
                    printf ',{"tag_name":"master-v9.9.9","draft":false,"prerelease":false,"unused":%s}' {1..99}
                    printf ']\n'
                fi
                ;;
            */pikalot-*-linux-amd64.tar.gz)
                [[ "$scenario" != download-failure ]] || return 22
                cp -- "$fixture/${url##*/}" "$3"
                ;;
            */SHA256SUMS)
                if [[ "$scenario" == checksum-failure ]]; then
                    printf '%064d  pikalot-%s-linux-amd64.tar.gz\n' 0 "$component" > "$3"
                else
                    cp -- "$fixture/SHA256SUMS" "$3"
                fi
                ;;
            */nexttrace_linux_amd64) cp -- "$fixture/nexttrace" "$3" ;;
            *https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh)
                case "$scenario" in
                    script-download-failure) return 22 ;;
                    script-invalid) printf '<html>invalid</html>\n' ;;
                    *) cat -- "$fixture/raw-manager.sh" ;;
                esac
                ;;
            http://127.0.0.1:9012/api/v1/health)
                if [[ "$scenario" == health-failure ]]; then printf '503'; else printf '200'; fi
                ;;
            *) return 99 ;;
        esac
        ;;
    runuser)
        [[ "$1 $2 $3" == '-u pikalot --' ]]
        printf 'runuser %s\n' "$*" >> "$events"
        shift 3
        "$@"
        ;;
    systemctl)
        service="${!#}"
        printf 'systemctl %s\n' "$*" >> "$events"
        if [[ "$service" == pikalot-master-update.timer || "$service" == pikalot-master-update.path ]]; then
            case "$1" in
                enable) touch "$fixture/$service.enabled" "$fixture/$service.active" ;;
                disable) rm -f -- "$fixture/$service.enabled" "$fixture/$service.active" ;;
                stop) rm -f -- "$fixture/$service.active" ;;
                is-active) [[ -f "$fixture/$service.active" ]] ;;
                is-enabled) [[ -f "$fixture/$service.enabled" ]] ;;
                *) return 1 ;;
            esac
            return
        fi
        case "$1" in
            cat) [[ "$service" == "pikalot-$component.service" ]] ;;
            stop)
                echo stopped > "$fixture/state"
                if [[ "$scenario" == interrupted ]]; then kill -TERM "$BASHPID"; fi
                ;;
            start)
                if [[ "$("$fixture/opt/$component/$service" --version)" == *1.0.0* ]]; then
                    echo old > "$fixture/state"
                else
                    echo new > "$fixture/state"
                fi
                ;;
            is-active) [[ "$(cat "$fixture/state")" != stopped ]] ;;
            show)
                [[ "$(cat "$fixture/state")" == new ]]
                case "$2" in
                    --property=ActiveState) echo active ;;
                    --property=InvocationID) echo fake-invocation ;;
                    --property=ActiveState,MainPID,NRestarts)
                        count="$(cat "$fixture/agent-checks")"
                        echo "$((count + 1))" > "$fixture/agent-checks"
                        if [[ "$scenario" == agent-restarted-failure && "$count" == 1 ]]; then
                            printf 'MainPID=123\nNRestarts=3\nActiveState=active\n'
                        elif [[ "$scenario" == agent-restarted-success || "$scenario" == agent-restarted-failure ]]; then
                            printf 'MainPID=123\nNRestarts=2\nActiveState=active\n'
                        elif [[ "$scenario" == agent-failure && "$count" == 1 ]]; then
                            printf 'MainPID=234\nNRestarts=1\nActiveState=active\n'
                        else
                            printf 'MainPID=123\nNRestarts=0\nActiveState=active\n'
                        fi
                        ;;
                esac
                ;;
        esac
        ;;
    esac
}

uname() { fake_command uname "$@"; }
id() { fake_command id "$@"; }
flock() { fake_command flock "$@"; }
install() { fake_command install "$@"; }
chown() { fake_command chown "$@"; }
chmod() { fake_command chmod "$@"; }
df() { fake_command df "$@"; }
curl() { fake_command curl "$@"; }
runuser() { fake_command runuser "$@"; }
systemctl() { fake_command systemctl "$@"; }
timeout() { shift; "$@"; }
export -f fake_command uname id flock install chown chmod df curl runuser systemctl timeout

# 推进 Bash 的观察计时，无需实际等待 30 秒。
sleep() { SECONDS=$((SECONDS + $1)); }
export -f sleep

script_dir="$(cd -- "$(dirname -- "$0")" && pwd -P)"
cat > "$test_dir/releases.json" <<'EOF'
[
 {"tag_name":"agent-v2.0.0","draft":false,"prerelease":false,"published_at":"2026-01-01T00:00:00Z"},
 {"tag_name":"agent-v3.0.0+abcdef1","draft":false,"prerelease":true,"published_at":"2026-01-01T00:00:00Z"},
 {"tag_name":"agent-v3.0.0+abcdef12","draft":false,"prerelease":true,"published_at":"2026-01-02T00:00:00Z"},
 {"tag_name":"agent-v2.9.0+abcdef13","draft":false,"prerelease":true,"published_at":"2026-01-03T00:00:00Z"},
 {"tag_name":"agent-v9.0.0+abcdef14","draft":true,"prerelease":true,"published_at":"2026-01-04T00:00:00Z"},
 {"tag_name":"master-v9.0.0","draft":false,"prerelease":false,"published_at":"2026-01-05T00:00:00Z"}
]
EOF
cat > "$test_dir/versions.txt" <<'EOF'
same-base-stable stable 2.0.0+abcdef1 - 2.0.0
lower-stable stable 3.0.0+abcdef1 - -
higher-dev dev 2.0.0 - 3.0.0+abcdef12
same-base-dev dev 3.0.0 - -
newer-publication dev 3.0.0+abcdef1 - 3.0.0+abcdef12
latest-dev dev 3.0.0+abcdef12 - -
latest-stable stable 2.0.0 - -
explicit-downgrade stable 3.0.0 1.0.0+abcdef15 1.0.0+abcdef15
install-dev dev - - 3.0.0+abcdef12
EOF

test_channel_versions() (
    # shellcheck disable=SC1091
    source "$script_dir/pikalot.sh"
    # curl 由加载的版本解析函数调用。
    # shellcheck disable=SC2317,SC2329
    curl() { cat "$test_dir/releases.json"; }
    local name channel current requested expected actual upgrade
    while read -r name channel current requested expected; do
        upgrade=1
        if [[ "$current" == - ]]; then current=""; upgrade=0; fi
        if [[ "$requested" == - ]]; then requested=""; fi
        if [[ "$expected" == - ]]; then expected=""; fi
        actual="$(resolve_target_version agent "$requested" "$channel" "$upgrade" "$current")"
        if [[ "$actual" != "$expected" ]]; then
            printf 'FAIL Bash %s（预期 %s，实际 %s）\n' "$name" "$expected" "$actual" >&2
            return 1
        fi
        printf 'PASS Bash %s\n' "$name"
    done < "$test_dir/versions.txt"
)
test_channel_versions

test_github_proxy() (
    # shellcheck disable=SC1091
    source "$script_dir/pikalot.sh"
    # shellcheck disable=SC2317,SC2329
    curl() { printf 'ip=192.0.2.1\nloc=%s\n' "$region"; }
    for region in CN JP HK MO TW; do
        configure_github_proxy
        if [[ "$region" == CN ]]; then
            [[ "$GITHUB_PROXY_PREFIX" == https://gh-proxy.org/ ]]
        else
            [[ -z "$GITHUB_PROXY_PREFIX" ]]
        fi
    done
)
test_github_proxy

test_agent_config_display() (
    mkdir -p "$test_dir/config"
    # 命令桩在独立子 shell 内把调用记录写入此测试日志。
    # shellcheck disable=SC2030
    local events="$test_dir/config/events"
    sed -e "s|^readonly ETC_BASE_DIR=.*|readonly ETC_BASE_DIR=\"$test_dir/config\"|" \
        -e "s|/etc/pikalot/agent.toml|$test_dir/config/agent.toml|g" \
        "$script_dir/pikalot.sh" > "$test_dir/config/pikalot.sh"
    # shellcheck disable=SC1091
    source "$test_dir/config/pikalot.sh"
    # shellcheck disable=SC2317,SC2329
    check_root() { :; }
    printf 'server = "example.com:443"\nsecret = "example-secret"\nchannel = "dev"\ndb_password = "example-password"\nauthToken = "example-token"\n' > "$AGENT_CONFIG"
    printf 'github_mirrors = ["https://mirror.example.com/"]\n' >> "$AGENT_CONFIG"
    local output
    unset PIKALOT_GITHUB_MIRRORS
    [[ "$(configured_github_mirrors agent)" == 'https://mirror.example.com/' ]]
    output="$(cmd_config_agent_show)"
    printf '%s\n' "$output"
    [[ "$output" == $'server = "example.com:443"\nsecret = "******"\nchannel = "dev"\ndb_password = "******"\nauthToken = "******"\ngithub_mirrors = ["https://mirror.example.com/"]' ]]
    apply_agent_reinstall_config "$AGENT_CONFIG" 'example.com:443' 'example-secret' 0 false '00000000-0000-0000-0000-000000000001' 1 stable 0 '' false false false false false
    grep -Fxq 'github_mirrors = ["https://mirror.example.com/"]' "$AGENT_CONFIG"
    # 由配置命令间接调用，ShellCheck 无法静态识别调用关系。
    # shellcheck disable=SC2317,SC2329
    check_service_commands() { :; }
    # 由配置命令间接调用，ShellCheck 无法静态识别调用关系。
    # shellcheck disable=SC2317,SC2329
    service_action() { :; }
    cmd_config_agent_set 'channel=dev'
    grep -Fxq 'github_mirrors = ["https://mirror.example.com/"]' "$AGENT_CONFIG"
    prepare_upgrade_channel "$AGENT_CONFIG" "$test_dir/config/staged.toml" stable root:root
    grep -Fxq 'github_mirrors = ["https://mirror.example.com/"]' "$test_dir/config/staged.toml"
    printf 'github_mirrors = []\n' > "$AGENT_CONFIG"
    [[ -z "$(configured_github_mirrors agent)" ]]
    printf 'channel = "dev"\n' > "$AGENT_CONFIG"
    [[ "$(configured_github_mirrors agent)" == 'https://gh-proxy.org/' ]]
    rm -- "$AGENT_CONFIG"
    [[ "$(configured_github_mirrors agent)" == 'https://gh-proxy.org/' ]]
    local missing_rc
    if output="$(cmd_config_agent_show 2>&1)"; then
        return 1
    else
        missing_rc=$?
    fi
    [[ "$missing_rc" -eq "$EXIT_FAIL" && "$output" == *'节点端配置文件不存在'* ]]
    printf 'PASS Bash agent config display\n'
)
test_agent_config_display

if command -v pwsh >/dev/null; then
    cat > "$test_dir/test-channel.ps1" <<'EOF'
param([string]$ScriptDir)
$ErrorActionPreference = 'Stop'
if (-not $env:ProgramFiles) { $env:ProgramFiles = $PSScriptRoot }
if (-not $env:ProgramData) { $env:ProgramData = $PSScriptRoot }
$source = [IO.File]::ReadAllText((Join-Path $ScriptDir 'pikalot.ps1'))
$env:ProgramData = $PSScriptRoot
. ([scriptblock]::Create($source))
$configDir = Join-Path $PSScriptRoot 'Pikalot Agent'
New-Item -ItemType Directory -Path $configDir | Out-Null
$mirrorConfig = Join-Path $configDir 'agent.toml'
Remove-Item Env:PIKALOT_GITHUB_MIRRORS -ErrorAction SilentlyContinue
[IO.File]::WriteAllText($mirrorConfig, 'github_mirrors = ["https://mirror.example.com/"]')
if ((@(Get-ConfiguredGitHubMirrors) -join ',') -cne 'https://mirror.example.com/') { throw 'FAIL PowerShell configured mirrors' }
[IO.File]::WriteAllText($mirrorConfig, 'github_mirrors = []')
if (@(Get-ConfiguredGitHubMirrors).Count -ne 0) { throw 'FAIL PowerShell empty mirrors' }
[IO.File]::WriteAllText($mirrorConfig, 'channel = "dev"')
if ((@(Get-ConfiguredGitHubMirrors) -join ',') -cne 'https://gh-proxy.org/') { throw 'FAIL PowerShell missing mirrors key' }
Remove-Item $mirrorConfig
if ((@(Get-ConfiguredGitHubMirrors) -join ',') -cne 'https://gh-proxy.org/') { throw 'FAIL PowerShell missing config mirrors' }
Write-Output 'PASS PowerShell configured mirrors'
$fixtureReleases = Get-Content -Raw (Join-Path $PSScriptRoot 'releases.json') | ConvertFrom-Json
function Invoke-RestMethod { $fixtureReleases }
foreach ($line in Get-Content (Join-Path $PSScriptRoot 'versions.txt')) {
    $name, $channel, $current, $requested, $expected = $line.Split(' ')
    if ($current -eq '-') { $current = '' }
    if ($requested -eq '-') { $requested = '' }
    if ($expected -eq '-') { $expected = '' }
    $actual = Resolve-TargetAgentVersion -RequestedVersion $requested -Channel $channel -CurrentVersion $current
    if ([string]$actual -cne $expected) {
        throw "FAIL PowerShell $name (expected '$expected', got '$actual')"
    }
    Write-Output "PASS PowerShell $name"
}

$configPath = Join-Path $PSScriptRoot 'agent.toml'
$exePath = Join-Path $PSScriptRoot 'pikalot-agent.exe'
New-Item -ItemType File -Path $exePath | Out-Null
Write-Utf8NoBomFile -Path $configPath -Content 'channel = "stable"'
function Get-PikalotPaths { @{ ExePath = $exePath; ConfigFile = $configPath } }
$script:displayLines = [System.Collections.Generic.List[string]]::new()
function Write-PikalotInfo { param([string]$Message) $script:displayLines.Add($Message) }
Write-Utf8NoBomFile -Path $configPath -Content "server = 'example.com:443'`nsecret = 'example-secret'`nchannel = 'dev'`ndb_password = 'example-password'`nauthToken = 'example-token'`nlegacy_key = true`n"
$script:displayLines.Clear()
if ((Invoke-AgentConfig -Options @{ ConfigArgs = @() } -ConfigFileOverride $configPath) -ne 0) { throw 'FAIL PowerShell config display' }
$display = $script:displayLines -join "`n"
if ($display -cne (@(
    "server = 'example.com:443'"
    'secret = "******"'
    "channel = 'dev'"
    'db_password = "******"'
    'authToken = "******"'
    'legacy_key = true'
) -join "`n")) {
    throw 'FAIL PowerShell config display output'
}
if ((Invoke-AgentConfig -Options @{ ConfigArgs = @() } -ConfigFileOverride (Join-Path $PSScriptRoot 'missing-agent.toml')) -ne 1) {
    throw 'FAIL PowerShell missing config'
}
Write-Output 'PASS PowerShell agent config display'
Write-Utf8NoBomFile -Path $configPath -Content "channel = `"stable`"`ngithub_mirrors = [`"https://mirror.example.com/`"]`n"
function Get-AgentServiceObject { @{} }
function Set-RestrictedAcl { param([string]$Path) }
function Get-AgentBinaryVersion { '3.0.0' }
function Invoke-DownloadAndVerifyAgent { throw 'Unexpected download in a no-update case' }
function Install-PikalotManagerEntry { }
$options = @{ Channel = 'dev'; ChannelExplicit = $true; Version = '' }
if ((Invoke-AgentUpgrade -Options $options) -ne 0 -or (Get-Content -Raw $configPath) -notmatch 'channel = "dev"') {
    throw 'FAIL PowerShell switch-channel'
}
if ((Get-Content -Raw $configPath) -notmatch '(?m)^github_mirrors = \["https://mirror.example.com/"\]') { throw 'FAIL PowerShell upgrade preserves mirrors' }
$config = ConvertFrom-AgentToml -Text (Get-Content -Raw $configPath)
$mergeOptions = @{ Server = 'example.com:443'; ChannelExplicit = $false; Channel = 'stable'; TlsExplicit = $false; Tls = $false; Uuid = ''; NicExplicit = $false; Nic = ''; DisableCommandExecute = $false; DisableForceUpdate = $false; DisableAutoUpdate = $false; DisableProbe = $false; DisableRemoteUninstall = $false }
$merged = Merge-AgentInstallConfig -ExistingConfig $config -Options $mergeOptions -Secret 'example-secret'
if ((ConvertTo-AgentToml -Config $merged) -notmatch '(?m)^github_mirrors = \["https://mirror.example.com/"\]') { throw 'FAIL PowerShell install preserves mirrors' }
function Invoke-AgentServiceAction { param([string]$Action) return 0 }
if ((Invoke-AgentConfig -Options @{ ConfigArgs = @('channel=stable') } -ConfigFileOverride $configPath) -ne 0 -or (Get-Content -Raw $configPath) -notmatch '(?m)^github_mirrors = \["https://mirror.example.com/"\]') { throw 'FAIL PowerShell config preserves mirrors' }
Write-Utf8NoBomFile -Path $configPath -Content "channel = `"dev`"`ngithub_mirrors = []`n"
$script:resolvedChannel = ''
function Resolve-TargetAgentVersion { param($RequestedVersion, $Channel, $CurrentVersion) $script:resolvedChannel = $Channel; return '' }
$options = @{ Channel = 'stable'; ChannelExplicit = $false; Version = '' }
if ((Invoke-AgentUpgrade -Options $options) -ne 0 -or $script:resolvedChannel -ne 'dev') { throw 'FAIL PowerShell configured channel' }
$options['ChannelExplicit'] = $true
if ((Invoke-AgentUpgrade -Options $options) -ne 0 -or (Get-Content -Raw $configPath) -notmatch '(?m)^channel = "stable"' -or (Get-Content -Raw $configPath) -notmatch '(?m)^github_mirrors = \[\]') { throw 'FAIL PowerShell empty mirrors preservation' }
Write-Output 'PASS PowerShell switch-channel and mirror preservation'
function Get-AgentBinaryVersion { 'invalid' }
function Invoke-RestMethod { throw 'Unexpected release lookup with an invalid installed version' }
if ((Invoke-AgentUpgrade -Options $options) -ne 1) {
    throw 'FAIL PowerShell invalid-version'
}
Write-Output 'PASS PowerShell invalid-version'
EOF
    pwsh -NoProfile -File "$test_dir/test-channel.ps1" "$script_dir"
fi

run_case() {
    export scenario="$1" component="$2"
    local expected="$3" requested_version="${4:-2.0.0}"
    export test_region="${5:-JP}"
    local prefix="" override="${6:-}"
    if [[ -n "$override" ]]; then prefix="https://$override/"; elif [[ "$test_region" == CN ]]; then prefix="https://gh-proxy.org/"; fi
    export fixture="$test_dir/$scenario${override:+-proxy}"
    # 每个升级场景都将调用记录写入自己的 fixture 日志。
    # shellcheck disable=SC2031
    export events="$fixture/events"
    local data_dir="$fixture/data dir" db="$fixture/data dir/pikalot.db" history="$fixture/history/pikalot.db"
    local binary="$fixture/opt/$component/pikalot-$component"
    mkdir -p "$fixture/opt/$component" "$fixture/etc" "$data_dir/backup" "$fixture/history"
    : > "$events"
    printf 'old\n' > "$fixture/state"
    printf '0\n' > "$fixture/agent-checks"
    printf 'previous backup\n' > "$data_dir/backup/marker"
    printf 'old nexttrace\n' > "$fixture/opt/$component/nexttrace"
    printf 'new nexttrace\n' > "$fixture/nexttrace"
    printf 'channel = "stable"\n' > "$fixture/etc/$component.toml"
    if [[ "$scenario" == config-channel ]]; then printf 'channel = "dev"\ngithub_mirrors = []\n' > "$fixture/etc/$component.toml"; fi
    if [[ "$component" == master ]]; then
        printf 'data_dir = "%s"\nhistory_db_path = "%s"\n' "$data_dir" "$history" >> "$fixture/etc/master.toml"
    fi
    cp -- "$fixture/etc/$component.toml" "$fixture/original-config"

    cat > "$binary" <<'EOF'
#!/usr/bin/env bash
if [[ "$scenario" == invalid-version && "$1" == --version ]]; then
    printf 'invalid\n'
    exit 0
fi
case "${0##*/}" in
    pikalot-master) printf '主控版本: 1.0.0\n' ;;
    pikalot-agent) printf 'pikalot-agent 1.0.0\n' ;;
esac
EOF
    chmod +x "$binary"
    chmod 0755 "$fixture/opt/$component/nexttrace"
    local database
    for database in "$db" "$history"; do
        printf 'original DB\n' > "$database"
        printf 'original WAL\n' > "$database-wal"
        if [[ "$database" == "$db" ]]; then printf 'original SHM\n' > "$database-shm"; fi
    done
    cat > "$fixture/pikalot-$component" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$1" in
    --version)
        case "${0##*/}" in
            pikalot-master) printf '主控版本: 2.0.0\n' ;;
            pikalot-agent) printf 'pikalot-agent 2.0.0\n' ;;
        esac
        ;;
    migrate)
        db="$fixture/data dir/pikalot.db"
        history="$fixture/history/pikalot.db"
        printf 'migrate %s\n' "$*" >> "$events"
        if [[ "$2" == --check ]]; then
            [[ "$*" == "migrate --check --config $fixture/etc/master.toml" ]]
            if [[ "$scenario" != no-migration ]]; then printf '%s\n%s\n' "$db" "$history"; fi
        else
            [[ "$*" == "migrate --config $fixture/etc/master.toml" ]]
            for database in "$db" "$history"; do
                printf 'migrated DB\n' > "$database"
                printf 'migrated WAL\n' > "$database-wal"
                printf 'migrated SHM\n' > "$database-shm"
            done
            [[ "$scenario" != migration-failure ]]
        fi
        ;;
    panel-port)
        [[ "$#" == 3 && "$2" == --config && "$3" == "$fixture/etc/master.toml" ]]
        printf 'panel-port %s\n' "$*" >> "$events"
        if [[ "$scenario" != no-migration ]] &&
            [[ "$(cat "$fixture/data dir/pikalot.db")" != 'migrated DB' ]]; then
            printf 'panel-port 在迁移完成前调用\n' >&2
            exit 2
        fi
        if [[ "$scenario" == panel-port-failure ]]; then
            printf '模拟 panel-port 读取错误\n' >&2
            exit 1
        fi
        printf '9012\n'
        ;;
esac
EOF
    local asset="pikalot-$component-linux-amd64.tar.gz"
    tar -czf "$fixture/$asset" -C "$fixture" "pikalot-$component"
    (cd "$fixture" && sha256sum "$asset") > "$fixture/SHA256SUMS"

    # 测试副本只替换固定安装路径和虚构 nexttrace 的预期摘要。
    local nexttrace_sha
    nexttrace_sha="$(sha256sum "$fixture/nexttrace")"
    sed -e "s|^readonly OPT_BASE_DIR=.*|readonly OPT_BASE_DIR=\"$fixture/opt\"|" \
        -e "s|^readonly ETC_BASE_DIR=.*|readonly ETC_BASE_DIR=\"$fixture/etc\"|" \
        -e "s|^readonly PIKA_COMMAND=.*|readonly PIKA_COMMAND=\"$fixture/bin/pika\"|" \
        -e "s|^readonly MASTER_UPDATE_UNIT=.*|readonly MASTER_UPDATE_UNIT=\"$fixture/etc/pikalot-master-update\"|" \
        -e "s|^cd /opt/pikalot/master-update$|cd \"$fixture/opt/master-update\"|" \
        -e "s|^unit=/etc/systemd/system/pikalot-master-update.timer$|unit=\"$fixture/etc/pikalot-master-update.timer\"|" \
        -e 's|^readonly REPO_URL=.*|readonly REPO_URL="https://example.com"|' \
        -e 's|^readonly REPO_API_URL=.*|readonly REPO_API_URL="https://example.com/api"|' \
        -e 's|^readonly NEXTTRACE_URL_BASE=.*|readonly NEXTTRACE_URL_BASE="https://example.com/nexttrace"|' \
        -e "s|^readonly NEXTTRACE_SHA256_AMD64=.*|readonly NEXTTRACE_SHA256_AMD64=\"${nexttrace_sha%% *}\"|" \
        "$(dirname "$0")/pikalot.sh" > "$fixture/pikalot.sh"
    cp -- "$fixture/pikalot.sh" "$fixture/raw-manager.sh"
    mkdir -p "$fixture/bin" "$fixture/opt/manager"
    cp -- "$fixture/pikalot.sh" "$fixture/opt/manager/pikalot.sh"
    printf '\n# 旧版管理脚本\n' >> "$fixture/opt/manager/pikalot.sh"

    local status=0
    local -a options=(--version "$requested_version" --channel dev)
    case "$scenario" in
        latest|config-channel) options=() ;;
        switch-channel|invalid-version) options=(--channel dev) ;;
    esac
    if [[ -n "$override" ]]; then options+=(--proxy "$override"); fi
    bash "$script_dir/online.sh" upgrade "$component" "${options[@]+"${options[@]}"}" > "$fixture/output" 2>&1 || status=$?
    if [[ "$status" != "$expected" ]]; then
        cat "$fixture/output" >&2
        printf 'FAIL %s（预期退出码 %s，实际 %s）\n' "$scenario" "$expected" "$status" >&2
        exit 1
    fi
    grep -Fxq "curl ${prefix}https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh" "$events"
    if [[ -n "$override" ]]; then
        ! grep -Fq 'curl https://blog.cloudflare.com/cdn-cgi/trace' "$events" || return 1
        grep -Fxq "curl ${prefix}https://example.com/releases/download/agent-v2.0.0/pikalot-agent-linux-amd64.tar.gz" "$events"
        grep -Fxq "curl ${prefix}https://example.com/releases/download/agent-v2.0.0/SHA256SUMS" "$events"
    fi
    if [[ "$scenario" == success ]]; then
        grep -Fxq "curl ${prefix}https://example.com/releases/download/master-v2.0.0/pikalot-master-linux-amd64.tar.gz" "$events"
        grep -Fxq "curl ${prefix}https://example.com/releases/download/master-v2.0.0/SHA256SUMS" "$events"
        grep -Fxq "curl ${prefix}https://example.com/nexttrace/nexttrace_linux_amd64" "$events"
    fi
    if grep -Eq '^curl .*/releases/download/.*pikalot\.sh$' "$events"; then return 1; fi
    case "$scenario" in
        script-download-failure|script-invalid)
            grep -Fxq '# 旧版管理脚本' "$fixture/opt/manager/pikalot.sh"
            if grep -Eq '^systemctl (stop|start)' "$events"; then return 1; fi
            printf 'PASS %s（退出码 %s）\n' "$scenario" "$status"
            return
            ;;
    esac
    case "$scenario" in
        success|no-migration|agent-success|agent-restarted-success|same-version|latest|switch-channel|config-channel)
            [[ ! -e "$fixture/opt/manager/pikalot.sh" && -x "$fixture/bin/pika" ]]
            grep -Fq ' manage "$@"' "$fixture/bin/pika"
            ;;
        *)
            grep -Fxq '# 旧版管理脚本' "$fixture/opt/manager/pikalot.sh"
            ;;
    esac

    case "$scenario" in
        success|no-migration|agent-success|agent-restarted-success|same-version)
            [[ "$(cat "$fixture/state")" == new && "$("$binary" --version)" == *2.0.0* ]]
            [[ "$(cat "$fixture/etc/$component.toml")" == 'channel = "dev"'* ]]
            if [[ "$component" == master ]]; then
                cmp "$fixture/nexttrace" "$fixture/opt/master/nexttrace"
                [[ -f "$fixture/pikalot-master-update.path.active" && ! -e "$fixture/pikalot-master-update.timer.active" ]]
                [[ -f "$fixture/opt/master-update/timer.sh" && -f "$fixture/opt/master-update/run.sh" ]]
                if [[ "$scenario" == success ]]; then
                    [[ "$(cat "$db")" == 'migrated DB' && "$(cat "$history")" == 'migrated DB' ]]
                    local update_dir="$fixture/opt/master-update"
                    touch "$update_dir/requests/auto-on"
                    bash "$update_dir/run.sh"
                    [[ "$(cat "$update_dir/timer-result")" == on ]]
                    [[ ! -e "$update_dir/requests/auto-on" && ! -e "$update_dir/auto-on.claimed" ]]
                    [[ -f "$fixture/pikalot-master-update.timer.active" && -f "$update_dir/automatic" ]]
                    touch "$update_dir/requests/auto-off"
                    bash "$update_dir/run.sh"
                    [[ "$(cat "$update_dir/timer-result")" == off ]]
                    [[ ! -e "$update_dir/requests/auto-off" && ! -e "$update_dir/auto-off.claimed" ]]
                    [[ ! -e "$fixture/pikalot-master-update.timer.active" && ! -e "$update_dir/automatic" ]]
                    touch "$update_dir/auto-on.claimed" "$update_dir/requests/auto-off"
                    bash "$update_dir/run.sh" cleanup
                    [[ "$(cat "$update_dir/timer-result")" == failed ]]
                    [[ ! -e "$update_dir/auto-on.claimed" && -e "$update_dir/requests/auto-off" ]]
                    rm -- "$update_dir/requests/auto-off"
                fi
            fi
            ;;
        switch-channel|config-channel)
            [[ "$(cat "$fixture/state")" == old ]]
            grep -Fxq 'channel = "dev"' "$fixture/etc/$component.toml"
            if [[ "$scenario" == config-channel ]]; then grep -Fxq 'github_mirrors = []' "$fixture/etc/$component.toml"; fi
            grep -q '已是最新版本' "$fixture/output"
            ;;
        invalid-version)
            [[ "$(cat "$fixture/state")" == old ]]
            grep -q '无法读取已安装版本' "$fixture/output"
            cmp "$fixture/etc/$component.toml" "$fixture/original-config"
            ;;
        *)
            [[ "$(cat "$fixture/state")" == old && "$("$binary" --version)" == *1.0.0* ]]
            cmp "$fixture/etc/$component.toml" "$fixture/original-config"
            [[ "$(cat "$fixture/opt/$component/nexttrace")" == 'old nexttrace' ]]
            ;;
    esac
    case "$scenario" in
        success|migration-failure|health-failure|panel-port-failure)
            [[ ! -e "$data_dir/backup/marker" ]]
            grep -qx 'previous_version=1.0.0' "$data_dir/backup/versions"
            grep -qx 'target_version=2.0.0' "$data_dir/backup/versions"
            [[ "$(cat "$data_dir/backup/1/pikalot.db")" == 'original DB' ]]
            [[ "$(cat "$data_dir/backup/2/pikalot.db-wal")" == 'original WAL' ]]
            ;;
        *) [[ -f "$data_dir/backup/marker" ]] ;;
    esac
    case "$scenario" in
        download-failure|checksum-failure|latest|locked|switch-channel|config-channel|invalid-version)
            ! grep -Eq '^systemctl (stop|start)' "$events" || return 1
            ;;
    esac
    if [[ "$component" == master && "$scenario" != success ]]; then
        for database in "$db" "$history"; do
            [[ "$(cat "$database")" == 'original DB' && "$(cat "$database-wal")" == 'original WAL' ]]
        done
        [[ "$(cat "$db-shm")" == 'original SHM' && ! -e "$history-shm" ]]
    fi
    if [[ "$scenario" == migration-failure || "$scenario" == health-failure || "$scenario" == panel-port-failure ]]; then
        grep -F "runuser -u pikalot -- install -m 0600 -- $data_dir/backup/1/pikalot.db $db" "$events"
        grep -F "runuser -u pikalot -- install -m 0600 -- $data_dir/backup/1/pikalot.db-wal $db-wal" "$events"
        grep -F "runuser -u pikalot -- install -m 0600 -- $data_dir/backup/1/pikalot.db-shm $db-shm" "$events"
        if [[ "$OSTYPE" == linux* ]]; then
            [[ "$(stat -c '%a' "$db" "$db-wal" "$db-shm")" == $'600\n600\n600' ]]
        fi
        grep -q 'journalctl -u pikalot-master -n 50' "$fixture/output"
    fi
    if [[ "$scenario" == no-migration ]]; then
        ! grep -q '^migrate migrate --config' "$events" || return 1
    fi
    if [[ "$scenario" == disk-full ]]; then
        grep -q '数据库备份空间不足' "$fixture/output"
    fi
    if [[ "$scenario" == latest ]]; then
        grep -Fxq "curl ${prefix}https://example.com/api/releases?per_page=100" "$events"
        grep -Fxq "curl ${prefix}https://example.com/api/releases?per_page=100&page=2" "$events"
    fi
    if [[ "$scenario" == health-failure ]]; then
        grep -q '主控健康检查失败' "$fixture/output"
    fi
    if [[ "$scenario" == panel-port-failure ]]; then
        grep -q '模拟 panel-port 读取错误' "$fixture/output"
        grep -q '主控健康检查失败' "$fixture/output"
    fi
    case "$scenario" in
        success|no-migration|health-failure|panel-port-failure)
            awk '/^migrate / { migrate = NR } /^panel-port / { port = NR } END { exit !(migrate && port > migrate) }' "$events"
            ;;
    esac
    if [[ "$scenario" == interrupted ]]; then
        grep -q '升级中断' "$fixture/output"
    fi
    printf 'PASS %s（退出码 %s）\n' "$scenario" "$status"
}

run_case success master 0 2.0.0 CN
run_case agent-success agent 0
run_case agent-success agent 0 2.0.0 CN mirror.example.com
run_case script-download-failure master 4
run_case script-invalid master 4
run_case download-failure master 1
run_case checksum-failure master 4
run_case migration-failure master 1
run_case health-failure master 1
run_case panel-port-failure master 1
run_case disk-full master 1
run_case no-migration master 0
run_case interrupted master 1
run_case same-version agent 0 1.0.0
run_case latest agent 0 2.0.0 CN
run_case switch-channel agent 0
run_case config-channel agent 0
run_case invalid-version agent 1
run_case locked master 1
run_case agent-failure agent 1
run_case agent-restarted-success agent 0
run_case agent-restarted-failure agent 1
