# Pikalot Windows 节点端管理脚本。
# 支持 Windows 10 与 Windows Server 2016 及以上（x86_64），兼容 Windows PowerShell 5.1。

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ==============================================================================
# 常量定义
# ==============================================================================

$script:RepoUrl = 'https://github.com/CareyChi/Pikalot-Monitor'
$script:RepoApiBase = 'https://api.github.com/repos/CareyChi/Pikalot-Monitor'
$script:ManagerRawUrl = 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1'
$script:GitHubProxyPrefix = ''
$script:ManagerDir = Join-Path $env:ProgramFiles 'Pikalot Manager'
$script:ManagerPath = Join-Path $script:ManagerDir 'pikalot.ps1'
$script:AssetZipName = 'pikalot-agent-windows-amd64.zip'
$script:ChecksumsName = 'SHA256SUMS'
$script:TagPrefix = 'agent-v'
$script:ServiceName = 'PikalotAgent'
$script:ServiceDisplayName = 'Pikalot Agent'
$script:InstallDir = Join-Path $env:ProgramFiles 'Pikalot Agent'
$script:ConfigDir = Join-Path $env:ProgramData 'Pikalot Agent'
$script:ExeName = 'pikalot-agent.exe'
$script:ConfigFileName = 'agent.toml'
$script:LogsSubDir = 'logs'
$script:StartupCheckSeconds = 30
$script:DefaultLogLines = 100

$script:ExitOk = 0
$script:ExitFailed = 1
$script:ExitArgError = 2
$script:ExitEnvError = 3
$script:ExitVerifyError = 4

$script:ValidCommands = @(
    'install', 'upgrade', 'uninstall',
    'start', 'stop', 'restart',
    'status', 'logs', 'config'
)

$script:ConfigKeyOrder = @(
    'server',
    'tls',
    'insecure_tls',
    'secret',
    'uuid',
    'channel',
    'report_interval_secs',
    'ip_report_period_secs',
    'disk_allowlist',
    'nic_allowlist',
    'temperature',
    'skip_connection_count',
    'skip_process_count',
    'debug',
    'use_ipv6_country_code',
    'auto_update_period_mins',
    'disable_auto_update',
    'disable_command_execute',
    'disable_force_update',
    'disable_nat',
    'disable_probe',
    'disable_remote_uninstall'
)

$script:ConfigKeyTypes = @{
    server                   = 'server'
    tls                      = 'bool'
    insecure_tls             = 'bool'
    secret                   = 'secret'
    uuid                     = 'uuid'
    channel                  = 'channel'
    report_interval_secs     = 'int_1_4'
    ip_report_period_secs    = 'int_ge_30'
    disk_allowlist           = 'string_array'
    nic_allowlist            = 'bool_map'
    temperature              = 'bool'
    skip_connection_count    = 'bool'
    skip_process_count       = 'bool'
    debug                    = 'bool'
    use_ipv6_country_code    = 'bool'
    auto_update_period_mins  = 'int_ge_0'
    disable_auto_update      = 'bool'
    disable_command_execute  = 'bool'
    disable_force_update     = 'bool'
    disable_nat              = 'bool'
    disable_probe            = 'bool'
    disable_remote_uninstall = 'bool'
}

# ==============================================================================
# 路径与输出辅助
# ==============================================================================

function Get-PikalotPaths {
    param(
        [string]$InstallDir = $script:InstallDir,
        [string]$ConfigDir = $script:ConfigDir
    )
    return [ordered]@{
        InstallDir = $InstallDir
        ExePath    = Join-Path $InstallDir $script:ExeName
        ConfigDir  = $ConfigDir
        ConfigFile = Join-Path $ConfigDir $script:ConfigFileName
        LogsDir    = Join-Path $ConfigDir $script:LogsSubDir
    }
}

function Write-PikalotError {
    param([string]$Message)
    [Console]::Error.WriteLine("错误: $Message")
}

function Write-PikalotInfo {
    param([string]$Message)
    [Console]::Out.WriteLine($Message)
}

function Install-PikalotManagerEntry {
    $launcher = Join-Path $script:ManagerDir 'pika.cmd'
    $content = '@echo off' + "`r`n" +
        '"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0pikalot.ps1" %*' + "`r`n" +
        'exit /b %errorlevel%' + "`r`n"
    [IO.File]::WriteAllText($launcher, $content, [Text.Encoding]::ASCII)
    $machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $entries = @($machinePath -split ';' | Where-Object { $_ })
    if ($entries -notcontains $script:ManagerDir) {
        [Environment]::SetEnvironmentVariable('Path', (($entries + $script:ManagerDir) -join ';'), 'Machine')
    }
    if (($env:Path -split ';') -notcontains $script:ManagerDir) {
        $env:Path = $env:Path.TrimEnd(';') + ';' + $script:ManagerDir
    }
}

function Initialize-GitHubProxy {
    $script:GitHubProxyPrefix = ''
    Enable-Tls12
    try {
        $trace = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 -ErrorAction Stop -Uri 'https://blog.cloudflare.com/cdn-cgi/trace').Content
        if ($trace -cmatch '(?m)^loc=CN\r?$') {
            $script:GitHubProxyPrefix = 'https://gh-proxy.org/'
        }
    }
    catch {
        Write-PikalotError '无法判断公网 IP 地区，直接访问 GitHub。'
    }
}

function Update-PikalotManager {
    param([string]$SourcePath, [switch]$AllowOffline)

    New-Item -ItemType Directory -Path $script:ManagerDir -Force | Out-Null
    $candidate = Join-Path $script:ManagerDir ('.pikalot-' + [guid]::NewGuid().ToString('N') + '.ps1')
    $sourceIsInstalled = [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetFullPath($SourcePath), $script:ManagerPath)
    try {
        try {
            Initialize-GitHubProxy
            Invoke-WebRequest -Uri ($script:GitHubProxyPrefix + $script:ManagerRawUrl) -OutFile $candidate -UseBasicParsing -TimeoutSec 30 -Headers @{ 'Cache-Control' = 'no-cache' }
            if ((Get-Content -LiteralPath $candidate -TotalCount 1) -ne '# Pikalot Windows 节点端管理脚本。') {
                throw '管理脚本内容无效'
            }
            $tokens = $null
            $errors = $null
            [void][System.Management.Automation.Language.Parser]::ParseFile($candidate, [ref]$tokens, [ref]$errors)
            if ($errors.Count -ne 0) { throw '管理脚本语法校验失败' }
        }
        catch {
            if ($AllowOffline -and $sourceIsInstalled -and (Test-Path -LiteralPath $script:ManagerPath -PathType Leaf)) {
                Write-PikalotError '无法检查管理脚本更新，使用本地脚本；安装和升级仍需在线检查。'
                return $false
            }
            throw
        }
        $changed = -not (Test-Path -LiteralPath $script:ManagerPath -PathType Leaf)
        if (-not $changed) {
            $changed = (Get-FileHash -Algorithm SHA256 -LiteralPath $candidate).Hash -ne
                (Get-FileHash -Algorithm SHA256 -LiteralPath $script:ManagerPath).Hash
        }
        if ($changed) {
            if (Test-Path -LiteralPath $script:ManagerPath -PathType Leaf) {
                $backup = $candidate + '.bak'
                [IO.File]::Replace($candidate, $script:ManagerPath, $backup)
                Remove-Item -LiteralPath $backup -Force
            }
            else {
                [IO.File]::Move($candidate, $script:ManagerPath)
            }
            Write-PikalotInfo '管理脚本已更新。'
        }
        Install-PikalotManagerEntry
        return ($changed -or -not $sourceIsInstalled)
    }
    finally {
        if (Test-Path -LiteralPath $candidate) { Remove-Item -LiteralPath $candidate -Force }
    }
}

function Test-IsInteractiveSession {
    if (-not [Environment]::UserInteractive) {
        return $false
    }
    try {
        if ([Console]::IsInputRedirected) {
            return $false
        }
    }
    catch {
        return $false
    }
    return $true
}

# ==============================================================================
# 环境与权限检查
# ==============================================================================

function Test-PikalotEnvironment {
    # 检查操作系统版本：Windows 10 / Windows Server 2016 及以上（主版本号 >= 10）
    $osVer = [System.Environment]::OSVersion.Version
    if ($osVer.Major -lt 10) {
        return @{
            Ok      = $false
            Message = "不支持当前操作系统版本 ($($osVer.ToString()))，需要 Windows 10 或 Windows Server 2016 及以上。"
        }
    }

    # 检查架构：仅支持 x86_64（AMD64）
    $arch = $env:PROCESSOR_ARCHITECTURE
    $arch6432 = $env:PROCESSOR_ARCHITEW6432
    if (-not [System.Environment]::Is64BitOperatingSystem -or ($arch -ne 'AMD64' -and $arch6432 -ne 'AMD64')) {
        return @{
            Ok      = $false
            Message = "不支持当前处理器架构 ($arch)，仅支持 x86_64。"
        }
    }

    # 检查管理员权限
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        return @{
            Ok      = $false
            Message = '需要以管理员身份运行此脚本。'
        }
    }

    return @{
        Ok      = $true
        Message = ''
    }
}

# ==============================================================================
# 校验辅助
# ==============================================================================

function Test-ValidServerAddress {
    param([string]$Address)
    if ([string]::IsNullOrWhiteSpace($Address)) {
        return $false
    }
    $trimmed = $Address.Trim()
    if ($trimmed -ne $Address) {
        return $false
    }

    $hostPart = ''
    $portPart = ''

    if ($trimmed.StartsWith('[')) {
        $closeIdx = $trimmed.IndexOf(']')
        if ($closeIdx -lt 2) {
            return $false
        }
        $ipv6Text = $trimmed.Substring(1, $closeIdx - 1)
        $rest = $trimmed.Substring($closeIdx + 1)
        if (-not $rest.StartsWith(':')) {
            return $false
        }
        $ipObj = $null
        if (-not [System.Net.IPAddress]::TryParse($ipv6Text, [ref]$ipObj)) {
            return $false
        }
        if ($ipObj.AddressFamily -ne [System.Net.Sockets.AddressFamily]::InterNetworkV6) {
            return $false
        }
        $hostPart = $ipv6Text
        $portPart = $rest.Substring(1)
    }
    else {
        $firstColon = $trimmed.IndexOf(':')
        $lastColon = $trimmed.LastIndexOf(':')
        # 未加方括号的 IPv6 字面量含多个冒号，按 api.md §10.5 视为非法
        if ($firstColon -lt 1 -or $firstColon -ne $lastColon) {
            return $false
        }
        $hostPart = $trimmed.Substring(0, $lastColon)
        $portPart = $trimmed.Substring($lastColon + 1)
        if ($hostPart -match '\s') {
            return $false
        }
    }

    if ([string]::IsNullOrEmpty($hostPart) -or ($portPart -notmatch '^\d+$')) {
        return $false
    }
    $portNum = 0
    if (-not [int]::TryParse($portPart, [ref]$portNum)) {
        return $false
    }
    return ($portNum -ge 1 -and $portNum -le 65535)
}

function Test-ValidUuid {
    param([string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        return $false
    }
    return ($Value -match '^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$')
}

function ConvertFrom-NicList {
    param([string]$Raw)
    $map = [ordered]@{}
    if ([string]::IsNullOrWhiteSpace($Raw)) {
        return $map
    }
    foreach ($item in ($Raw -split ',')) {
        $name = $item.Trim()
        if (-not [string]::IsNullOrEmpty($name)) {
            $map[$name] = $true
        }
    }
    return $map
}

function Read-SecretFromFile {
    param([string]$FilePath)
    if ([string]::IsNullOrWhiteSpace($FilePath) -or -not (Test-Path -LiteralPath $FilePath -PathType Leaf)) {
        throw "密钥文件不存在: $FilePath"
    }
    $content = [System.IO.File]::ReadAllText($FilePath, [System.Text.Encoding]::UTF8)
    $secret = $content.Trim()
    if ([string]::IsNullOrEmpty($secret)) {
        throw "密钥文件为空: $FilePath"
    }
    return $secret
}

function ConvertFrom-SecureStringToPlain {
    param([System.Security.SecureString]$SecureValue)
    if ($null -eq $SecureValue) {
        return ''
    }
    $bstr = [System.Runtime.InteropServices.Marshal]::SecureStringToBSTR($SecureValue)
    try {
        return [System.Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
    }
    finally {
        [System.Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
    }
}

# ==============================================================================
# TOML 读写与配置操作
# ==============================================================================

function New-DefaultAgentConfig {
    return [ordered]@{
        server                   = ''
        tls                      = $false
        insecure_tls             = $false
        secret                   = ''
        uuid                     = ''
        channel                  = 'stable'
        report_interval_secs     = 3
        ip_report_period_secs    = 1800
        disk_allowlist           = @()
        nic_allowlist            = [ordered]@{}
        temperature              = $false
        skip_connection_count    = $false
        skip_process_count       = $false
        debug                    = $false
        use_ipv6_country_code    = $false
        auto_update_period_mins  = 0
        disable_auto_update      = $false
        disable_command_execute  = $false
        disable_force_update     = $false
        disable_nat              = $false
        disable_probe            = $false
        disable_remote_uninstall = $false
    }
}

function Format-TomlString {
    param([string]$Value)
    if ($null -eq $Value) {
        $Value = ''
    }
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.Append('"')
    for ($i = 0; $i -lt $Value.Length; $i++) {
        $ch = $Value[$i]
        switch ($ch) {
            '\' { [void]$sb.Append('\\') }
            '"' { [void]$sb.Append('\"') }
            "`b" { [void]$sb.Append('\b') }
            "`t" { [void]$sb.Append('\t') }
            "`n" { [void]$sb.Append('\n') }
            "`f" { [void]$sb.Append('\f') }
            "`r" { [void]$sb.Append('\r') }
            default { [void]$sb.Append($ch) }
        }
    }
    [void]$sb.Append('"')
    return $sb.ToString()
}

function Format-TomlKey {
    param([string]$Key)
    if ($Key -match '^[A-Za-z0-9_-]+$') {
        return $Key
    }
    return (Format-TomlString -Value $Key)
}

function ConvertTo-AgentToml {
    param([System.Collections.IDictionary]$Config)
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($key in $script:ConfigKeyOrder) {
        if (-not $Config.Contains($key)) {
            continue
        }
        $val = $Config[$key]
        $type = $script:ConfigKeyTypes[$key]
        switch ($type) {
            { $_ -in @('server', 'secret', 'uuid', 'channel') } {
                $lines.Add("$key = $(Format-TomlString -Value ([string]$val))")
            }
            'bool' {
                $boolText = if ([bool]$val) { 'true' } else { 'false' }
                $lines.Add("$key = $boolText")
            }
            { $_ -in @('int_1_4', 'int_ge_30', 'int_ge_0') } {
                $lines.Add("$key = $([int]$val)")
            }
            'string_array' {
                $items = @()
                if ($null -ne $val) {
                    foreach ($entry in $val) {
                        $items += (Format-TomlString -Value ([string]$entry))
                    }
                }
                if ($items.Count -eq 0) {
                    $lines.Add("$key = []")
                }
                else {
                    $lines.Add("$key = [$($items -join ', ')]")
                }
            }
            'bool_map' {
                $pairs = @()
                if ($null -ne $val) {
                    foreach ($entryKey in $val.Keys) {
                        $entryBool = if ([bool]$val[$entryKey]) { 'true' } else { 'false' }
                        $pairs += "$(Format-TomlKey -Key ([string]$entryKey)) = $entryBool"
                    }
                }
                if ($pairs.Count -eq 0) {
                    $lines.Add("$key = {}")
                }
                else {
                    $lines.Add("$key = { $($pairs -join ', ') }")
                }
            }
        }
    }
    return (($lines -join "`n") + "`n")
}

function Remove-TomlInlineComment {
    param([string]$Text)
    $inDouble = $false
    $inSingle = $false
    $escaped = $false
    for ($i = 0; $i -lt $Text.Length; $i++) {
        $ch = $Text[$i]
        if ($inDouble) {
            if ($escaped) {
                $escaped = $false
            }
            elseif ($ch -eq '\') {
                $escaped = $true
            }
            elseif ($ch -eq '"') {
                $inDouble = $false
            }
        }
        elseif ($inSingle) {
            if ($ch -eq "'") {
                $inSingle = $false
            }
        }
        else {
            if ($ch -eq '"') {
                $inDouble = $true
            }
            elseif ($ch -eq "'") {
                $inSingle = $true
            }
            elseif ($ch -eq '#') {
                return $Text.Substring(0, $i).Trim()
            }
        }
    }
    return $Text.Trim()
}

function ConvertFrom-TomlString {
    param([string]$Raw)
    $s = $Raw.Trim()
    if ($s.StartsWith('"') -and $s.EndsWith('"') -and $s.Length -ge 2) {
        $inner = $s.Substring(1, $s.Length - 2)
        $sb = New-Object System.Text.StringBuilder
        for ($i = 0; $i -lt $inner.Length; $i++) {
            $ch = $inner[$i]
            if ($ch -eq '\' -and ($i + 1) -lt $inner.Length) {
                $i++
                $next = $inner[$i]
                switch ($next) {
                    '\' { [void]$sb.Append('\') }
                    '"' { [void]$sb.Append('"') }
                    'b' { [void]$sb.Append("`b") }
                    't' { [void]$sb.Append("`t") }
                    'n' { [void]$sb.Append("`n") }
                    'f' { [void]$sb.Append("`f") }
                    'r' { [void]$sb.Append("`r") }
                    default { [void]$sb.Append($next) }
                }
            }
            else {
                [void]$sb.Append($ch)
            }
        }
        return $sb.ToString()
    }
    if ($s.StartsWith("'") -and $s.EndsWith("'") -and $s.Length -ge 2) {
        return $s.Substring(1, $s.Length - 2)
    }
    throw "无效的 TOML 字符串: $Raw"
}

function Split-TomlTopLevel {
    param([string]$Text)
    $parts = New-Object System.Collections.Generic.List[string]
    $inDouble = $false
    $inSingle = $false
    $escaped = $false
    $start = 0
    for ($i = 0; $i -lt $Text.Length; $i++) {
        $ch = $Text[$i]
        if ($inDouble) {
            if ($escaped) {
                $escaped = $false
            }
            elseif ($ch -eq '\') {
                $escaped = $true
            }
            elseif ($ch -eq '"') {
                $inDouble = $false
            }
        }
        elseif ($inSingle) {
            if ($ch -eq "'") {
                $inSingle = $false
            }
        }
        else {
            if ($ch -eq '"') {
                $inDouble = $true
            }
            elseif ($ch -eq "'") {
                $inSingle = $true
            }
            elseif ($ch -eq ',') {
                $parts.Add($Text.Substring($start, $i - $start).Trim())
                $start = $i + 1
            }
        }
    }
    $tail = $Text.Substring($start).Trim()
    if (-not [string]::IsNullOrEmpty($tail)) {
        $parts.Add($tail)
    }
    return $parts.ToArray()
}

function ConvertFrom-TomlStringArray {
    param([string]$Raw)
    $s = $Raw.Trim()
    if (-not ($s.StartsWith('[') -and $s.EndsWith(']'))) {
        throw "无效的 TOML 字符串数组: $Raw"
    }
    $inner = $s.Substring(1, $s.Length - 2).Trim()
    if ([string]::IsNullOrEmpty($inner)) {
        return @()
    }
    $result = New-Object System.Collections.Generic.List[string]
    foreach ($part in (Split-TomlTopLevel -Text $inner)) {
        if (-not [string]::IsNullOrEmpty($part)) {
            $result.Add((ConvertFrom-TomlString -Raw $part))
        }
    }
    return $result.ToArray()
}

function ConvertFrom-TomlBoolMap {
    param([string]$Raw)
    $s = $Raw.Trim()
    if (-not ($s.StartsWith('{') -and $s.EndsWith('}'))) {
        throw "无效的 TOML 内联表: $Raw"
    }
    $inner = $s.Substring(1, $s.Length - 2).Trim()
    $map = [ordered]@{}
    if ([string]::IsNullOrEmpty($inner)) {
        return $map
    }
    foreach ($part in (Split-TomlTopLevel -Text $inner)) {
        if ([string]::IsNullOrEmpty($part)) {
            continue
        }
        $eqIdx = -1
        $inDouble = $false
        $inSingle = $false
        $escaped = $false
        for ($i = 0; $i -lt $part.Length; $i++) {
            $ch = $part[$i]
            if ($inDouble) {
                if ($escaped) {
                    $escaped = $false
                }
                elseif ($ch -eq '\') {
                    $escaped = $true
                }
                elseif ($ch -eq '"') {
                    $inDouble = $false
                }
            }
            elseif ($inSingle) {
                if ($ch -eq "'") {
                    $inSingle = $false
                }
            }
            else {
                if ($ch -eq '"') {
                    $inDouble = $true
                }
                elseif ($ch -eq "'") {
                    $inSingle = $true
                }
                elseif ($ch -eq '=') {
                    $eqIdx = $i
                    break
                }
            }
        }
        if ($eqIdx -lt 1) {
            throw "无效的 TOML 键值对: $part"
        }
        $rawKey = $part.Substring(0, $eqIdx).Trim()
        $rawVal = $part.Substring($eqIdx + 1).Trim()
        $entryKey = if ($rawKey.StartsWith('"') -or $rawKey.StartsWith("'")) {
            ConvertFrom-TomlString -Raw $rawKey
        }
        else {
            $rawKey
        }
        if ($rawVal -eq 'true') {
            $map[$entryKey] = $true
        }
        elseif ($rawVal -eq 'false') {
            $map[$entryKey] = $false
        }
        else {
            throw "无效的布尔值: $rawVal"
        }
    }
    return $map
}

function ConvertFrom-AgentToml {
    param([string]$Text)
    $config = New-DefaultAgentConfig
    if ([string]::IsNullOrWhiteSpace($Text)) {
        return $config
    }
    $lines = $Text -split "\r?\n"
    foreach ($line in $lines) {
        $cleaned = Remove-TomlInlineComment -Text $line
        if ([string]::IsNullOrWhiteSpace($cleaned)) {
            continue
        }
        $eqIdx = $cleaned.IndexOf('=')
        if ($eqIdx -lt 1) {
            throw "无法解析配置行: $line"
        }
        $key = $cleaned.Substring(0, $eqIdx).Trim()
        $rawVal = $cleaned.Substring($eqIdx + 1).Trim()
        if (-not $script:ConfigKeyTypes.ContainsKey($key)) {
            continue
        }
        $type = $script:ConfigKeyTypes[$key]
        switch ($type) {
            { $_ -in @('server', 'secret', 'uuid', 'channel') } {
                $config[$key] = ConvertFrom-TomlString -Raw $rawVal
            }
            'bool' {
                if ($rawVal -eq 'true') {
                    $config[$key] = $true
                }
                elseif ($rawVal -eq 'false') {
                    $config[$key] = $false
                }
                else {
                    throw "配置项 $key 的布尔值无效: $rawVal"
                }
            }
            { $_ -in @('int_1_4', 'int_ge_30', 'int_ge_0') } {
                $num = 0
                if (-not [int]::TryParse($rawVal, [ref]$num)) {
                    throw "配置项 $key 的整数值无效: $rawVal"
                }
                $config[$key] = $num
            }
            'string_array' {
                $config[$key] = ConvertFrom-TomlStringArray -Raw $rawVal
            }
            'bool_map' {
                $config[$key] = ConvertFrom-TomlBoolMap -Raw $rawVal
            }
        }
    }
    return $config
}

function ConvertTo-ValidatedConfigValue {
    param(
        [string]$Key,
        [string]$RawValue
    )
    if (-not $script:ConfigKeyTypes.ContainsKey($Key)) {
        throw "未知配置项: $Key"
    }
    $type = $script:ConfigKeyTypes[$Key]
    switch ($type) {
        'server' {
            if (-not (Test-ValidServerAddress -Address $RawValue)) {
                throw "server 必须为有效的 主机:端口 格式: $RawValue"
            }
            return $RawValue
        }
        'secret' {
            if ([string]::IsNullOrWhiteSpace($RawValue)) {
                throw 'secret 不能为空。'
            }
            return $RawValue
        }
        'uuid' {
            if (-not (Test-ValidUuid -Value $RawValue)) {
                throw "uuid 格式无效（须为标准 UUID）: $RawValue"
            }
            return $RawValue.ToLowerInvariant()
        }
        'channel' {
            if ($RawValue -ne 'stable' -and $RawValue -ne 'dev') {
                throw "channel 只允许 stable 或 dev: $RawValue"
            }
            return $RawValue
        }
        'bool' {
            $lower = $RawValue.Trim().ToLowerInvariant()
            if ($lower -eq 'true') {
                return $true
            }
            if ($lower -eq 'false') {
                return $false
            }
            throw "$Key 必须为 true 或 false: $RawValue"
        }
        'int_1_4' {
            $num = 0
            if (-not [int]::TryParse($RawValue.Trim(), [ref]$num) -or $num -lt 1 -or $num -gt 4) {
                throw "report_interval_secs 必须为 1 到 4 的整数: $RawValue"
            }
            return $num
        }
        'int_ge_30' {
            $num = 0
            if (-not [int]::TryParse($RawValue.Trim(), [ref]$num) -or $num -lt 30) {
                throw "ip_report_period_secs 必须为不小于 30 的整数: $RawValue"
            }
            return $num
        }
        'int_ge_0' {
            $num = 0
            if (-not [int]::TryParse($RawValue.Trim(), [ref]$num) -or $num -lt 0) {
                throw "auto_update_period_mins 必须为不小于 0 的整数: $RawValue"
            }
            return $num
        }
        'string_array' {
            $trimmed = $RawValue.Trim()
            if ([string]::IsNullOrEmpty($trimmed) -or $trimmed -eq '[]') {
                return @()
            }
            if ($trimmed.StartsWith('[')) {
                return (ConvertFrom-TomlStringArray -Raw $trimmed)
            }
            $arr = New-Object System.Collections.Generic.List[string]
            foreach ($item in ($trimmed -split ',')) {
                $val = $item.Trim()
                if (-not [string]::IsNullOrEmpty($val)) {
                    $arr.Add($val)
                }
            }
            return $arr.ToArray()
        }
        'bool_map' {
            $trimmed = $RawValue.Trim()
            if ([string]::IsNullOrEmpty($trimmed) -or $trimmed -eq '{}') {
                return [ordered]@{}
            }
            if ($trimmed.StartsWith('{')) {
                # 同时兼容 JSON 对象（{"eth0":true}）与 TOML 内联表（{ eth0 = true }）
                if ($trimmed -match '"\s*:') {
                    $parsedJson = ConvertFrom-Json -InputObject $trimmed
                    $map = [ordered]@{}
                    foreach ($prop in $parsedJson.PSObject.Properties) {
                        if ($prop.Value -isnot [bool]) {
                            throw "nic_allowlist 项 $($prop.Name) 的值必须为布尔值。"
                        }
                        $map[$prop.Name] = [bool]$prop.Value
                    }
                    return $map
                }
                return (ConvertFrom-TomlBoolMap -Raw $trimmed)
            }
            return (ConvertFrom-NicList -Raw $trimmed)
        }
    }
    throw "不支持的配置项类型: $Key"
}

function Format-AgentConfigForDisplay {
    param([System.Collections.IDictionary]$Config)
    $copy = [ordered]@{}
    foreach ($key in $script:ConfigKeyOrder) {
        if ($Config.Contains($key)) {
            if ($key -eq 'secret') {
                $copy[$key] = if ([string]::IsNullOrEmpty([string]$Config[$key])) { '' } else { '********' }
            }
            else {
                $copy[$key] = $Config[$key]
            }
        }
    }
    return (ConvertTo-AgentToml -Config $copy)
}

function Write-Utf8NoBomFile {
    param(
        [string]$Path,
        [string]$Content
    )
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Set-RestrictedAcl {
    param(
        [string]$Path,
        [switch]$IsDirectory
    )
    $systemSid = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-18')
    $adminsSid = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')

    $acl = Get-Acl -LiteralPath $Path
    # 移除继承且不保留已继承规则
    $acl.SetAccessRuleProtection($true, $false)

    foreach ($existingRule in @($acl.Access)) {
        [void]$acl.RemoveAccessRuleSpecific($existingRule)
    }

    if ($IsDirectory) {
        $inheritance = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
    }
    else {
        $inheritance = [System.Security.AccessControl.InheritanceFlags]::None
    }
    $propagation = [System.Security.AccessControl.PropagationFlags]::None
    $rights = [System.Security.AccessControl.FileSystemRights]::FullControl
    $allow = [System.Security.AccessControl.AccessControlType]::Allow

    $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($systemSid, $rights, $inheritance, $propagation, $allow)))
    $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($adminsSid, $rights, $inheritance, $propagation, $allow)))

    Set-Acl -LiteralPath $Path -AclObject $acl
}

# ==============================================================================
# 版本选择、下载与 SHA256SUMS 校验
# ==============================================================================

function Enable-Tls12 {
    $current = [Net.ServicePointManager]::SecurityProtocol
    if (($current -band [Net.SecurityProtocolType]::Tls12) -eq 0) {
        [Net.ServicePointManager]::SecurityProtocol = $current -bor [Net.SecurityProtocolType]::Tls12
    }
}

function Select-AgentReleaseFromList {
    param(
        [object[]]$Releases,
        [string]$Channel = 'stable'
    )
    if ($Channel -ne 'stable' -and $Channel -ne 'dev') {
        throw "无效渠道: $Channel"
    }
    if ($null -eq $Releases -or $Releases.Count -eq 0) {
        return $null
    }
    # PowerShell 5.1 中 @(ConvertFrom-Json ...) 或 @(Invoke-RestMethod ...) 可能把 JSON 数组包成单元素嵌套数组
    if ($Releases.Count -eq 1 -and $Releases[0] -is [System.Array]) {
        $Releases = $Releases[0]
    }
    if ($null -eq $Releases -or $Releases.Count -eq 0) {
        return $null
    }

    if ($Channel -eq 'stable') {
        $best = $null
        $bestVer = $null
        foreach ($rel in $Releases) {
            if ($null -eq $rel) { continue }
            if ($rel.draft -eq $true) { continue }
            if ($rel.prerelease -eq $true) { continue }
            $tag = [string]$rel.tag_name
            if ($tag -cmatch '^agent-v(\d+)\.(\d+)\.(\d+)$') {
                $ver = New-Object System.Version([int]$Matches[1], [int]$Matches[2], [int]$Matches[3])
                if ($null -eq $bestVer -or $ver.CompareTo($bestVer) -gt 0) {
                    $bestVer = $ver
                    $best = $rel
                }
            }
        }
        if ($null -eq $best) {
            return $null
        }
        $tagName = [string]$best.tag_name
        return [ordered]@{
            Tag     = $tagName
            Version = $tagName.Substring($script:TagPrefix.Length)
        }
    }
    else {
        $best = $null
        $bestVer = $null
        $bestTime = [DateTimeOffset]::MinValue
        foreach ($rel in $Releases) {
            if ($null -eq $rel) { continue }
            if ($rel.draft -eq $true) { continue }
            if ($rel.prerelease -ne $true) { continue }
            $tag = [string]$rel.tag_name
            if ($tag -cmatch '^agent-v(\d+\.\d+\.\d+)\+[0-9a-fA-F]+$') {
                $ver = [version]$Matches[1]
                $parsedTime = [DateTimeOffset]::MinValue
                if (-not [DateTimeOffset]::TryParse([string]$rel.published_at, [ref]$parsedTime)) {
                    continue
                }
                if ($null -eq $best -or $ver -gt $bestVer -or ($ver -eq $bestVer -and $parsedTime -gt $bestTime)) {
                    $bestVer = $ver
                    $bestTime = $parsedTime
                    $best = $rel
                }
            }
        }
        if ($null -eq $best) {
            return $null
        }
        $tagName = [string]$best.tag_name
        return [ordered]@{
            Tag     = $tagName
            Version = $tagName.Substring($script:TagPrefix.Length)
        }
    }
}

function Get-ReleaseDownloadUrl {
    param(
        [string]$Version,
        [string]$AssetName,
        [string]$RepoUrl = $script:RepoUrl
    )
    $tag = "$($script:TagPrefix)$Version"
    $encodedTag = $tag.Replace('+', '%2B')
    return "$RepoUrl/releases/download/$encodedTag/$AssetName"
}

function Resolve-TargetAgentVersion {
    param(
        [string]$RequestedVersion,
        [string]$Channel = 'stable',
        [string]$CurrentVersion
    )
    if (-not [string]::IsNullOrWhiteSpace($RequestedVersion)) {
        return $RequestedVersion.Trim()
    }

    Enable-Tls12
    $headers = @{
        'User-Agent' = 'Pikalot-Agent-Script'
        'Accept'     = 'application/vnd.github+json'
    }
    $url = "$($script:RepoApiBase)/releases?per_page=100"
    $releases = New-Object System.Collections.Generic.List[object]
    $page = 1
    do {
        $pageUrl = if ($page -eq 1) { $url } else { "$url&page=$page" }
        $response = Invoke-RestMethod -Uri ($script:GitHubProxyPrefix + $pageUrl) -Headers $headers -Method Get
        $entries = @($response)
        foreach ($entry in $entries) {
            $releases.Add($entry)
        }
        $page++
    } while ($entries.Count -ge 100)
    $selected = Select-AgentReleaseFromList -Releases $releases -Channel $Channel
    if ($null -eq $selected) {
        if ($CurrentVersion) { return $null }
        throw "未在渠道 $Channel 中找到可用的节点端发布版本。"
    }
    if ($CurrentVersion) {
        $currentBase = [version]($CurrentVersion.Split('+')[0])
        $targetBase = [version]($selected.Version.Split('+')[0])
        if ($targetBase -lt $currentBase -or
            ($targetBase -eq $currentBase -and ($CurrentVersion -notlike '*+*' -or $CurrentVersion -ceq $selected.Version))) {
            return $null
        }
    }
    return $selected.Version
}

function Test-Sha256SumsFile {
    param(
        [string]$FilePath,
        [string]$ChecksumsPath,
        [string]$AssetName
    )
    if (-not (Test-Path -LiteralPath $FilePath -PathType Leaf)) {
        return @{
            Ok      = $false
            Message = "待校验文件不存在: $FilePath"
        }
    }
    if (-not (Test-Path -LiteralPath $ChecksumsPath -PathType Leaf)) {
        return @{
            Ok      = $false
            Message = "校验文件不存在: $ChecksumsPath"
        }
    }

    $expectedHash = $null
    $lines = [System.IO.File]::ReadAllLines($ChecksumsPath, [System.Text.Encoding]::UTF8)
    foreach ($line in $lines) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
            $hash = $Matches[1].ToLowerInvariant()
            $name = $Matches[2].Trim()
            if ($name -eq $AssetName) {
                $expectedHash = $hash
                break
            }
        }
    }

    if ([string]::IsNullOrEmpty($expectedHash)) {
        return @{
            Ok      = $false
            Message = "SHA256SUMS 中未找到资产 $AssetName 的摘要。"
        }
    }

    $actualHash = (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        return @{
            Ok      = $false
            Message = "SHA-256 校验失败：期望 $expectedHash，实际 $actualHash。"
        }
    }

    return @{
        Ok      = $true
        Message = ''
    }
}

function Invoke-DownloadAndVerifyAgent {
    param(
        [string]$Version,
        [string]$TempDir
    )
    Enable-Tls12
    $zipUrl = Get-ReleaseDownloadUrl -Version $Version -AssetName $script:AssetZipName
    $sumsUrl = Get-ReleaseDownloadUrl -Version $Version -AssetName $script:ChecksumsName
    $zipPath = Join-Path $TempDir $script:AssetZipName
    $sumsPath = Join-Path $TempDir $script:ChecksumsName
    $headers = @{ 'User-Agent' = 'Pikalot-Agent-Script' }

    try {
        Invoke-WebRequest -Uri ($script:GitHubProxyPrefix + $zipUrl) -OutFile $zipPath -Headers $headers -UseBasicParsing
    }
    catch {
        return @{
            Ok       = $false
            ExitCode = $script:ExitFailed
            Message  = "下载 $zipUrl 失败: $($_.Exception.Message)"
        }
    }

    try {
        Invoke-WebRequest -Uri ($script:GitHubProxyPrefix + $sumsUrl) -OutFile $sumsPath -Headers $headers -UseBasicParsing
    }
    catch {
        return @{
            Ok       = $false
            ExitCode = $script:ExitFailed
            Message  = "下载 $sumsUrl 失败: $($_.Exception.Message)"
        }
    }

    $verify = Test-Sha256SumsFile -FilePath $zipPath -ChecksumsPath $sumsPath -AssetName $script:AssetZipName
    if (-not $verify.Ok) {
        return @{
            Ok       = $false
            ExitCode = $script:ExitVerifyError
            Message  = $verify.Message
        }
    }

    $extractDir = Join-Path $TempDir 'extracted'
    New-Item -ItemType Directory -Path $extractDir -Force | Out-Null
    try {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $extractDir)
    }
    catch {
        return @{
            Ok       = $false
            ExitCode = $script:ExitFailed
            Message  = "解压安装包失败: $($_.Exception.Message)"
        }
    }

    $exeCandidate = Join-Path $extractDir $script:ExeName
    if (-not (Test-Path -LiteralPath $exeCandidate -PathType Leaf)) {
        $found = Get-ChildItem -LiteralPath $extractDir -Filter $script:ExeName -Recurse -File | Select-Object -First 1
        if ($null -eq $found) {
            return @{
                Ok       = $false
                ExitCode = $script:ExitFailed
                Message  = "安装包中未找到 $($script:ExeName)。"
            }
        }
        $exeCandidate = $found.FullName
    }

    return @{
        Ok       = $true
        ExitCode = $script:ExitOk
        ExePath  = $exeCandidate
        Message  = ''
    }
}

# ==============================================================================
# 服务与状态辅助
# ==============================================================================

function Get-AgentServiceObject {
    return (Get-Service -Name $script:ServiceName -ErrorAction SilentlyContinue)
}

function Get-AgentBinaryVersion {
    param([string]$ExePath)
    if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
        return $null
    }
    try {
        $out = & $ExePath --version 2>$null
        if ($LASTEXITCODE -ne 0 -or $null -eq $out) {
            return $null
        }
        $firstLine = (@($out)[0]).ToString().Trim()
        if ($firstLine -match '^pikalot-agent\s+(.+)$') {
            return $Matches[1].Trim()
        }
        if (-not [string]::IsNullOrEmpty($firstLine)) {
            return $firstLine
        }
        return $null
    }
    catch {
        return $null
    }
}

function Get-AgentStatusObject {
    param(
        [string]$InstallDir = $script:InstallDir,
        [string]$ServiceState = $null,
        [Nullable[bool]]$InstalledOverride = $null,
        [string]$VersionOverride = $null,
        [switch]$UseOverrides
    )
    if ($UseOverrides) {
        $installed = [bool]$InstalledOverride
        $svcState = if ([string]::IsNullOrEmpty($ServiceState)) { 'not_installed' } else { $ServiceState }
        $ver = if ($installed -and -not [string]::IsNullOrEmpty($VersionOverride)) { $VersionOverride } else { $null }
        return [ordered]@{
            component = 'agent'
            installed = $installed
            version   = $ver
            service   = $svcState
        }
    }

    $paths = Get-PikalotPaths -InstallDir $InstallDir
    $svc = Get-AgentServiceObject
    $dirExists = Test-Path -LiteralPath $paths.InstallDir
    $installed = ($null -ne $svc) -or $dirExists

    $svcState = 'not_installed'
    if ($null -ne $svc) {
        if ($svc.Status -eq [System.ServiceProcess.ServiceControllerStatus]::Running) {
            $svcState = 'running'
        }
        else {
            $svcState = 'stopped'
        }
    }

    $version = $null
    if ($installed) {
        $version = Get-AgentBinaryVersion -ExePath $paths.ExePath
    }

    return [ordered]@{
        component = 'agent'
        installed = $installed
        version   = $version
        service   = $svcState
    }
}

function Stop-AgentServiceWait {
    param([int]$TimeoutSeconds = 30)
    $svc = Get-AgentServiceObject
    if ($null -eq $svc) {
        return
    }
    if ($svc.Status -eq [System.ServiceProcess.ServiceControllerStatus]::Stopped) {
        return
    }
    Stop-Service -Name $script:ServiceName -Force -ErrorAction Stop
    $svc.WaitForStatus([System.ServiceProcess.ServiceControllerStatus]::Stopped, [TimeSpan]::FromSeconds($TimeoutSeconds))
}

function Start-AgentServiceWait {
    param([int]$TimeoutSeconds = 30)
    $svc = Get-AgentServiceObject
    if ($null -eq $svc) {
        throw "服务 $($script:ServiceName) 未安装。"
    }
    if ($svc.Status -ne [System.ServiceProcess.ServiceControllerStatus]::Running) {
        Start-Service -Name $script:ServiceName -ErrorAction Stop
        $svc.WaitForStatus([System.ServiceProcess.ServiceControllerStatus]::Running, [TimeSpan]::FromSeconds($TimeoutSeconds))
    }
}

function Remove-AgentWindowsService {
    $svc = Get-AgentServiceObject
    if ($null -eq $svc) {
        return
    }
    try {
        Stop-AgentServiceWait -TimeoutSeconds 30
    }
    catch {
        # 停止失败时继续尝试删除服务，并在删除失败时抛出
        $null = $_
    }
    $scOutput = & sc.exe delete $script:ServiceName 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "删除服务 $($script:ServiceName) 失败: $($scOutput -join ' ')"
    }
    # 等待服务管理器完成移除
    for ($i = 0; $i -lt 15; $i++) {
        if ($null -eq (Get-AgentServiceObject)) {
            break
        }
        Start-Sleep -Seconds 1
    }
}

# ==============================================================================
# 参数解析
# ==============================================================================

function Expand-CliArgs {
    param([object[]]$RawArgs)
    $list = New-Object System.Collections.Generic.List[string]
    if ($null -eq $RawArgs) {
        return $list.ToArray()
    }
    foreach ($item in $RawArgs) {
        if ($null -eq $item) {
            continue
        }
        if ($item -is [System.Array]) {
            # PowerShell 未加引号的逗号分隔参数（如 --nic eth0,eth1）会以数组传入
            $joined = (@($item) | ForEach-Object { [string]$_ }) -join ','
            $list.Add($joined)
        }
        else {
            $list.Add([string]$item)
        }
    }
    return $list.ToArray()
}

function Parse-PikalotArguments {
    param([object[]]$RawArgs)

    $tokens = Expand-CliArgs -RawArgs $RawArgs
    $result = [ordered]@{
        Ok                     = $true
        ExitCode               = $script:ExitOk
        Error                  = ''
        Mode                   = 'headless'
        Command                = ''
        Component              = ''
        Version                = ''
        Channel                = 'stable'
        ChannelExplicit        = $false
        Yes                    = $false
        NonInteractive         = $false
        Purge                  = $false
        Json                   = $false
        Lines                  = $script:DefaultLogLines
        Follow                 = $false
        Server                 = ''
        Tls                    = $false
        TlsExplicit            = $false
        SecretFile             = ''
        Uuid                   = ''
        Nic                    = ''
        NicExplicit            = $false
        DisableCommandExecute  = $false
        DisableNat             = $false
        DisableForceUpdate     = $false
        DisableAutoUpdate      = $false
        DisableProbe           = $false
        DisableRemoteUninstall = $false
        ConfigArgs             = @()
    }

    if ($tokens.Length -eq 0) {
        $result.Mode = 'interactive'
        return $result
    }

    # 无命令但含 --non-interactive 等选项时直接作为参数错误
    if ($tokens[0].StartsWith('-')) {
        $result.Ok = $false
        $result.ExitCode = $script:ExitArgError
        $result.Error = "缺少命令。用法: pikalot.ps1 <命令> agent [参数]"
        return $result
    }

    $cmd = $tokens[0]
    if ($script:ValidCommands -notcontains $cmd) {
        $result.Ok = $false
        $result.ExitCode = $script:ExitArgError
        $result.Error = "未知命令: $cmd"
        return $result
    }
    $result.Command = $cmd

    if ($tokens.Length -lt 2) {
        $result.Ok = $false
        $result.ExitCode = $script:ExitArgError
        $result.Error = "缺少组件参数（Windows 仅支持 agent）。"
        return $result
    }

    $component = $tokens[1]
    if ($component -ne 'agent') {
        $result.Ok = $false
        $result.ExitCode = $script:ExitArgError
        $result.Error = "Windows 管理脚本仅支持节点端（agent），不支持组件: $component"
        return $result
    }
    $result.Component = $component

    $configSetItems = New-Object System.Collections.Generic.List[string]
    $i = 2
    while ($i -lt $tokens.Length) {
        $tok = $tokens[$i]

        if ($tok.StartsWith('--')) {
            switch ($tok) {
                '--version' {
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $result.Version = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --version'; return $result
                    }
                    if ([string]::IsNullOrWhiteSpace($result.Version)) {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '--version 不能为空。'; return $result
                    }
                }
                '--channel' {
                    $chVal = ''
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $chVal = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --channel'; return $result
                    }
                    if ($chVal -ne 'stable' -and $chVal -ne 'dev') {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--channel 仅支持 stable 或 dev: $chVal"; return $result
                    }
                    $result.Channel = $chVal
                    $result.ChannelExplicit = $true
                }
                '--yes' {
                    $result.Yes = $true
                }
                '--non-interactive' {
                    $result.NonInteractive = $true
                }
                '--purge' {
                    if ($cmd -ne 'uninstall') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--purge 仅适用于 uninstall 命令。"; return $result }
                    $result.Purge = $true
                }
                '--json' {
                    if ($cmd -ne 'status') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--json 仅适用于 status 命令。"; return $result }
                    $result.Json = $true
                }
                '--lines' {
                    if ($cmd -ne 'logs') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--lines 仅适用于 logs 命令。"; return $result }
                    $linesRaw = ''
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $linesRaw = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --lines'; return $result
                    }
                    $linesNum = 0
                    if (-not [int]::TryParse($linesRaw, [ref]$linesNum) -or $linesNum -lt 1) {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--lines 必须为正整数: $linesRaw"; return $result
                    }
                    $result.Lines = $linesNum
                }
                '--follow' {
                    if ($cmd -ne 'logs') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--follow 仅适用于 logs 命令。"; return $result }
                    $result.Follow = $true
                }
                '--set' {
                    if ($cmd -ne 'config') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '--set 仅适用于 config 命令。'; return $result }
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $setVal = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --set'; return $result
                    }
                    if ($setVal.StartsWith('--')) {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --set'; return $result
                    }
                    if ($setVal.IndexOf('=') -lt 1) {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "参数 --set 的值须为 键=值 格式: $setVal"; return $result
                    }
                    $configSetItems.Add($setVal)
                }
                '--server' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--server 仅适用于 install 命令。"; return $result }
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $result.Server = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --server'; return $result
                    }
                }
                '--tls' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--tls 仅适用于 install 命令。"; return $result }
                    $result.Tls = $true
                    $result.TlsExplicit = $true
                }
                '--secret-file' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--secret-file 仅适用于 install 命令。"; return $result }
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $result.SecretFile = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --secret-file'; return $result
                    }
                }
                '--uuid' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--uuid 仅适用于 install 命令。"; return $result }
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $result.Uuid = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --uuid'; return $result
                    }
                }
                '--nic' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "--nic 仅适用于 install 命令。"; return $result }
                    if (($i + 1) -lt $tokens.Length) {
                        $i++
                        $result.Nic = $tokens[$i]
                    }
                    else {
                        $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = '缺少参数值: --nic'; return $result
                    }
                    $result.NicExplicit = $true
                }
                '--disable-command-execute' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableCommandExecute = $true
                }
                '--disable-nat' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableNat = $true
                }
                '--disable-force-update' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableForceUpdate = $true
                }
                '--disable-auto-update' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableAutoUpdate = $true
                }
                '--disable-probe' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableProbe = $true
                }
                '--disable-remote-uninstall' {
                    if ($cmd -ne 'install') { $result.Ok = $false; $result.ExitCode = $script:ExitArgError; $result.Error = "$tok 仅适用于 install 命令。"; return $result }
                    $result.DisableRemoteUninstall = $true
                }
                default {
                    $result.Ok = $false
                    $result.ExitCode = $script:ExitArgError
                    $result.Error = "未知参数: $tok"
                    return $result
                }
            }
        }
        else {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = "多余参数: $tok"
            return $result
        }
        $i++
    }

    $result.ConfigArgs = $configSetItems.ToArray()

    # 命令级必填参数校验（无头模式）
    if ($cmd -eq 'install') {
        if ([string]::IsNullOrWhiteSpace($result.Server)) {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = '缺少必填参数: --server'
            return $result
        }
        if (-not (Test-ValidServerAddress -Address $result.Server)) {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = "--server 格式无效（须为 主机:端口）: $($result.Server)"
            return $result
        }
        if ([string]::IsNullOrWhiteSpace($result.SecretFile) -and [string]::IsNullOrWhiteSpace($env:PIKALOT_AGENT_SECRET)) {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = '缺少连接密钥：请提供 --secret-file 或设置环境变量 PIKALOT_AGENT_SECRET。'
            return $result
        }
        if (-not [string]::IsNullOrWhiteSpace($result.Uuid) -and -not (Test-ValidUuid -Value $result.Uuid)) {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = "--uuid 格式无效（须为标准 UUID）: $($result.Uuid)"
            return $result
        }
    }
    elseif ($cmd -eq 'uninstall') {
        if (-not $result.Yes) {
            $result.Ok = $false
            $result.ExitCode = $script:ExitArgError
            $result.Error = '无头模式下卸载必须指定 --yes。'
            return $result
        }
    }

    return $result
}

# ==============================================================================
# 配置生成与修改核心函数（无副作用，便于单测与命令复用）
# ==============================================================================

function Merge-AgentInstallConfig {
    param(
        [System.Collections.IDictionary]$ExistingConfig,
        [System.Collections.IDictionary]$Options,
        [string]$Secret
    )
    $isReinstall = ($null -ne $ExistingConfig)
    $cfg = if ($isReinstall) {
        $clone = [ordered]@{}
        foreach ($k in $script:ConfigKeyOrder) {
            if ($ExistingConfig.Contains($k)) {
                $clone[$k] = $ExistingConfig[$k]
            }
        }
        $defaults = New-DefaultAgentConfig
        foreach ($k in $script:ConfigKeyOrder) {
            if (-not $clone.Contains($k)) {
                $clone[$k] = $defaults[$k]
            }
        }
        $clone
    }
    else {
        New-DefaultAgentConfig
    }

    $cfg['server'] = [string]$Options['Server']
    $cfg['secret'] = $Secret

    if ($Options['ChannelExplicit']) {
        $cfg['channel'] = [string]$Options['Channel']
    }
    elseif (-not $isReinstall) {
        $cfg['channel'] = [string]$Options['Channel']
    }

    if ($Options['TlsExplicit']) {
        $cfg['tls'] = [bool]$Options['Tls']
    }
    elseif (-not $isReinstall) {
        $cfg['tls'] = [bool]$Options['Tls']
    }

    if (-not [string]::IsNullOrWhiteSpace([string]$Options['Uuid'])) {
        $cfg['uuid'] = ([string]$Options['Uuid']).ToLowerInvariant()
    }
    elseif ([string]::IsNullOrWhiteSpace([string]$cfg['uuid'])) {
        $cfg['uuid'] = [guid]::NewGuid().ToString().ToLowerInvariant()
    }

    if ($Options['NicExplicit']) {
        $cfg['nic_allowlist'] = ConvertFrom-NicList -Raw ([string]$Options['Nic'])
    }

    if ($Options['DisableCommandExecute']) { $cfg['disable_command_execute'] = $true }
    if ($Options['DisableNat']) { $cfg['disable_nat'] = $true }
    if ($Options['DisableForceUpdate']) { $cfg['disable_force_update'] = $true }
    if ($Options['DisableAutoUpdate']) { $cfg['disable_auto_update'] = $true }
    if ($Options['DisableProbe']) { $cfg['disable_probe'] = $true }
    if ($Options['DisableRemoteUninstall']) { $cfg['disable_remote_uninstall'] = $true }

    return $cfg
}

function Parse-ConfigUpdatePairs {
    param([string[]]$ConfigArgs)
    $updates = [ordered]@{}
    if ($null -eq $ConfigArgs -or $ConfigArgs.Length -eq 0) {
        return $updates
    }

    foreach ($arg in $ConfigArgs) {
        $eqIdx = $arg.IndexOf('=')
        if ($eqIdx -lt 1) {
            throw "无效的配置修改参数（请使用 --set 键=值）: $arg"
        }
        $key = $arg.Substring(0, $eqIdx).Trim()
        $rawVal = $arg.Substring($eqIdx + 1)
        $updates[$key] = ConvertTo-ValidatedConfigValue -Key $key -RawValue $rawVal
    }
    return $updates
}

# ==============================================================================
# 各子命令实现
# ==============================================================================

function Invoke-AgentInstall {
    param(
        [System.Collections.IDictionary]$Options,
        [string]$SecretOverride = ''
    )
    $paths = Get-PikalotPaths

    # 重复安装检查：服务或程序目录存在即视为已安装
    $existingSvc = Get-AgentServiceObject
    $dirExists = Test-Path -LiteralPath $paths.InstallDir
    if ($null -ne $existingSvc -or $dirExists) {
        $statusObj = Get-AgentStatusObject
        $verText = if ([string]::IsNullOrEmpty([string]$statusObj.version)) { '未知' } else { $statusObj.version }
        Write-PikalotError "节点端已安装（版本: $verText，服务状态: $($statusObj.service)）。如需更新请使用 upgrade agent。"
        return $script:ExitFailed
    }

    # 获取连接密钥（不写日志、不回显）
    $secret = $SecretOverride
    if ([string]::IsNullOrEmpty($secret)) {
        if (-not [string]::IsNullOrWhiteSpace([string]$Options['SecretFile'])) {
            try {
                $secret = Read-SecretFromFile -FilePath ([string]$Options['SecretFile'])
            }
            catch {
                Write-PikalotError $_.Exception.Message
                return $script:ExitArgError
            }
        }
        else {
            $secret = ([string]$env:PIKALOT_AGENT_SECRET).Trim()
        }
    }
    if ([string]::IsNullOrEmpty($secret)) {
        Write-PikalotError '连接密钥为空。'
        return $script:ExitArgError
    }

    $existedConfigDir = Test-Path -LiteralPath $paths.ConfigDir
    $existedConfigFile = Test-Path -LiteralPath $paths.ConfigFile
    $existedLogsDir = Test-Path -LiteralPath $paths.LogsDir
    $originalConfigBytes = $null
    $existingConfig = $null

    if ($existedConfigFile) {
        try {
            $originalConfigBytes = [System.IO.File]::ReadAllBytes($paths.ConfigFile)
            $existingText = [System.Text.Encoding]::UTF8.GetString($originalConfigBytes)
            $existingConfig = ConvertFrom-AgentToml -Text $existingText
        }
        catch {
            Write-PikalotError "读取已有配置文件失败: $($_.Exception.Message)"
            return $script:ExitFailed
        }
    }

    # 确定渠道：显式指定优先，否则配置已存在时沿用其中的渠道，新装缺省为 stable
    $effectiveChannel = [string]$Options['Channel']
    if (-not $Options['ChannelExplicit'] -and $null -ne $existingConfig -and ($existingConfig['channel'] -eq 'stable' -or $existingConfig['channel'] -eq 'dev')) {
        $effectiveChannel = [string]$existingConfig['channel']
    }

    # 解析目标版本并下载校验
    $targetVersion = ''
    try {
        $targetVersion = Resolve-TargetAgentVersion -RequestedVersion ([string]$Options['Version']) -Channel $effectiveChannel
    }
    catch {
        Write-PikalotError "解析目标版本失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }

    $tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("pikalot-install-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

    $createdInstallDir = $false
    $createdConfigDir = $false
    $createdLogsDir = $false
    $createdConfigFile = $false
    $modifiedExistingConfig = $false
    $createdService = $false
    $currentStep = '下载与校验'

    try {
        Write-PikalotInfo "正在下载节点端 v$targetVersion（渠道: $effectiveChannel）..."
        $dl = Invoke-DownloadAndVerifyAgent -Version $targetVersion -TempDir $tempDir
        if (-not $dl.Ok) {
            Write-PikalotError "$currentStep 失败: $($dl.Message)"
            return $dl.ExitCode
        }

        $currentStep = '创建程序目录并安装二进制'
        New-Item -ItemType Directory -Path $paths.InstallDir -Force | Out-Null
        $createdInstallDir = $true
        Copy-Item -LiteralPath $dl.ExePath -Destination $paths.ExePath -Force

        $currentStep = '准备配置与日志目录及 ACL'
        if (-not $existedConfigDir) {
            New-Item -ItemType Directory -Path $paths.ConfigDir -Force | Out-Null
            $createdConfigDir = $true
        }
        if (-not $existedLogsDir) {
            New-Item -ItemType Directory -Path $paths.LogsDir -Force | Out-Null
            $createdLogsDir = $true
        }
        Set-RestrictedAcl -Path $paths.ConfigDir -IsDirectory

        $currentStep = '写入节点端配置文件'
        $mergedConfig = Merge-AgentInstallConfig -ExistingConfig $existingConfig -Options $Options -Secret $secret
        $tomlContent = ConvertTo-AgentToml -Config $mergedConfig
        Write-Utf8NoBomFile -Path $paths.ConfigFile -Content $tomlContent
        if ($existedConfigFile) {
            $modifiedExistingConfig = $true
        }
        else {
            $createdConfigFile = $true
        }
        Set-RestrictedAcl -Path $paths.ConfigFile

        $currentStep = '注册 Windows 服务'
        $binPath = "`"$($paths.ExePath)`" service"
        New-Service -Name $script:ServiceName -BinaryPathName $binPath -DisplayName $script:ServiceDisplayName -StartupType Automatic | Out-Null
        $createdService = $true
        # 配置服务异常自动重启（间隔 5 秒，与 Linux RestartSec=5 一致）
        & sc.exe failure $script:ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/5000 | Out-Null

        $currentStep = '启动节点端服务'
        Start-AgentServiceWait -TimeoutSeconds 30

        Write-PikalotInfo "节点端 v$targetVersion 安装完成并已启动。"
        return $script:ExitOk
    }
    catch {
        Write-PikalotError "安装失败（步骤：$currentStep）: $($_.Exception.Message)"
        # 清理本次安装创建的内容，保留安装前已存在的内容
        if ($createdService) {
            try { Remove-AgentWindowsService } catch { $null = $_ }
        }
        if ($createdInstallDir -and (Test-Path -LiteralPath $paths.InstallDir)) {
            Remove-Item -LiteralPath $paths.InstallDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        if ($createdConfigFile -and (Test-Path -LiteralPath $paths.ConfigFile)) {
            Remove-Item -LiteralPath $paths.ConfigFile -Force -ErrorAction SilentlyContinue
        }
        elseif ($modifiedExistingConfig -and $null -ne $originalConfigBytes) {
            try {
                [System.IO.File]::WriteAllBytes($paths.ConfigFile, $originalConfigBytes)
                Set-RestrictedAcl -Path $paths.ConfigFile
            }
            catch { $null = $_ }
        }
        if ($createdLogsDir -and (Test-Path -LiteralPath $paths.LogsDir)) {
            Remove-Item -LiteralPath $paths.LogsDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        if ($createdConfigDir -and (Test-Path -LiteralPath $paths.ConfigDir)) {
            Remove-Item -LiteralPath $paths.ConfigDir -Recurse -Force -ErrorAction SilentlyContinue
        }
        return $script:ExitFailed
    }
    finally {
        if (Test-Path -LiteralPath $tempDir) {
            Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

function Save-AgentUpgradeChannel {
    param(
        [string]$Path,
        [System.Collections.IDictionary]$Config,
        [string]$Channel
    )
    if ($Config['channel'] -ne $Channel) {
        $Config['channel'] = $Channel
        Write-Utf8NoBomFile -Path $Path -Content (ConvertTo-AgentToml -Config $Config)
        Set-RestrictedAcl -Path $Path
    }
}

function Invoke-AgentUpgrade {
    param([System.Collections.IDictionary]$Options)
    $paths = Get-PikalotPaths

    $svc = Get-AgentServiceObject
    if ($null -eq $svc -or -not (Test-Path -LiteralPath $paths.ExePath -PathType Leaf)) {
        Write-PikalotError '节点端未安装，无法升级。'
        return $script:ExitFailed
    }

    # 确定渠道：显式指定优先，否则沿用配置文件中的渠道，缺省为 stable
    $channel = [string]$Options['Channel']
    $existingConfig = $null
    if (Test-Path -LiteralPath $paths.ConfigFile -PathType Leaf) {
        try {
            $text = [System.IO.File]::ReadAllText($paths.ConfigFile, [System.Text.Encoding]::UTF8)
            $existingConfig = ConvertFrom-AgentToml -Text $text
            if (-not $Options['ChannelExplicit'] -and ($existingConfig['channel'] -eq 'stable' -or $existingConfig['channel'] -eq 'dev')) {
                $channel = [string]$existingConfig['channel']
            }
        }
        catch {
            Write-PikalotError "读取配置文件失败: $($_.Exception.Message)"
            return $script:ExitFailed
        }
    }

    $requestedVersion = [string]$Options['Version']
    $currentVersion = ''
    if ([string]::IsNullOrWhiteSpace($requestedVersion)) {
        $currentVersion = Get-AgentBinaryVersion -ExePath $paths.ExePath
        if ($currentVersion -notmatch '^\d+\.\d+\.\d+(\+[0-9a-fA-F]+)?$') {
            Write-PikalotError '无法读取已安装版本。'
            return $script:ExitFailed
        }
    }
    $targetVersion = ''
    try {
        $targetVersion = Resolve-TargetAgentVersion -RequestedVersion $requestedVersion -Channel $channel -CurrentVersion $currentVersion
    }
    catch {
        Write-PikalotError "解析目标版本失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }

    if (-not $targetVersion) {
        try {
            if ($null -eq $existingConfig) {
                throw "配置文件不存在：$($paths.ConfigFile)"
            }
            Save-AgentUpgradeChannel -Path $paths.ConfigFile -Config $existingConfig -Channel $channel
        }
        catch {
            Write-PikalotError "写入升级渠道失败: $($_.Exception.Message)"
            return $script:ExitFailed
        }
        Write-PikalotInfo "节点端已是最新版本（当前 v$currentVersion）。"
        return $script:ExitOk
    }

    $tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("pikalot-upgrade-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

    try {
        Write-PikalotInfo "正在下载节点端 v$targetVersion（渠道: $channel）..."
        $dl = Invoke-DownloadAndVerifyAgent -Version $targetVersion -TempDir $tempDir
        if (-not $dl.Ok) {
            Write-PikalotError $dl.Message
            return $dl.ExitCode
        }

        Write-PikalotInfo '正在停止节点端服务...'
        try {
            Stop-AgentServiceWait -TimeoutSeconds 30
        }
        catch {
            Write-PikalotError "停止服务失败: $($_.Exception.Message)"
            return $script:ExitFailed
        }

        $backupExe = "$($paths.ExePath).old"
        if (Test-Path -LiteralPath $backupExe) {
            Remove-Item -LiteralPath $backupExe -Force
        }
        Move-Item -LiteralPath $paths.ExePath -Destination $backupExe -Force

        $startFailed = $false
        $failureReason = ''
        try {
            Copy-Item -LiteralPath $dl.ExePath -Destination $paths.ExePath -Force
            Start-AgentServiceWait -TimeoutSeconds 30

            # 启动后观察 30 秒，期间进程退出视为启动失败并回滚
            Write-PikalotInfo "正在等待 $($script:StartupCheckSeconds) 秒以确认新版本稳定运行..."
            $serviceFilter = "Name = '$($script:ServiceName)'"
            $curSvc = Get-CimInstance -ClassName Win32_Service -Filter $serviceFilter
            if ($null -eq $curSvc -or $curSvc.State -ne 'Running' -or $curSvc.ProcessId -eq 0) {
                throw '节点端新版本启动后没有运行中的服务进程。'
            }
            $pidAtStart = $curSvc.ProcessId
            for ($sec = 0; $sec -lt $script:StartupCheckSeconds; $sec++) {
                Start-Sleep -Seconds 1
                $curSvc = Get-CimInstance -ClassName Win32_Service -Filter $serviceFilter
                if ($null -eq $curSvc -or $curSvc.State -ne 'Running' -or $curSvc.ProcessId -ne $pidAtStart) {
                    $startFailed = $true
                    $failureReason = "新版本在 $($sec + 1) 秒内退出。"
                    break
                }
            }
        }
        catch {
            $startFailed = $true
            $failureReason = $_.Exception.Message
        }

        if ($startFailed) {
            Write-PikalotError "新版本启动失败：$failureReason 正在回滚旧版本..."
            try {
                Stop-AgentServiceWait -TimeoutSeconds 30
                if (Test-Path -LiteralPath $paths.ExePath) {
                    Remove-Item -LiteralPath $paths.ExePath -Force
                }
                Move-Item -LiteralPath $backupExe -Destination $paths.ExePath -Force
                Start-AgentServiceWait -TimeoutSeconds 30
                Write-PikalotError "已回滚并重新启动旧版本。请检查日志目录: $($paths.LogsDir)"
            }
            catch {
                Write-PikalotError "回滚失败: $($_.Exception.Message)。请检查日志目录: $($paths.LogsDir)"
            }
            return $script:ExitFailed
        }

        # 检查通过：删除旧程序，记录所用渠道到配置文件
        if (Test-Path -LiteralPath $backupExe) {
            Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
        }
        if ($null -ne $existingConfig) {
            Save-AgentUpgradeChannel -Path $paths.ConfigFile -Config $existingConfig -Channel $channel
        }

        Write-PikalotInfo "节点端已成功升级到 v$targetVersion。"
        return $script:ExitOk
    }
    finally {
        if (Test-Path -LiteralPath $tempDir) {
            Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

function Invoke-AgentUninstall {
    param([System.Collections.IDictionary]$Options)
    $paths = Get-PikalotPaths

    try {
        Remove-AgentWindowsService
    }
    catch {
        Write-PikalotError $_.Exception.Message
        return $script:ExitFailed
    }

    if (Test-Path -LiteralPath $paths.InstallDir) {
        try {
            Remove-Item -LiteralPath $paths.InstallDir -Recurse -Force
        }
        catch {
            Write-PikalotError "删除程序目录失败: $($_.Exception.Message)"
            return $script:ExitFailed
        }
    }

    if ($Options['Purge']) {
        if (Test-Path -LiteralPath $paths.ConfigDir) {
            try {
                Remove-Item -LiteralPath $paths.ConfigDir -Recurse -Force
            }
            catch {
                Write-PikalotError "删除配置与数据目录失败: $($_.Exception.Message)"
                return $script:ExitFailed
            }
        }
        Write-PikalotInfo '节点端已卸载，配置与日志目录已一并删除。'
    }
    else {
        Write-PikalotInfo "节点端已卸载，配置与日志目录已保留：$($paths.ConfigDir)"
    }

    return $script:ExitOk
}

function Invoke-AgentServiceAction {
    param([string]$Action)
    $svc = Get-AgentServiceObject
    if ($null -eq $svc) {
        Write-PikalotError "服务 $($script:ServiceName) 未安装。"
        return $script:ExitFailed
    }
    try {
        switch ($Action) {
            'start' {
                Start-AgentServiceWait -TimeoutSeconds 30
                Write-PikalotInfo '节点端服务已启动。'
            }
            'stop' {
                Stop-AgentServiceWait -TimeoutSeconds 30
                Write-PikalotInfo '节点端服务已停止。'
            }
            'restart' {
                Stop-AgentServiceWait -TimeoutSeconds 30
                Start-AgentServiceWait -TimeoutSeconds 30
                Write-PikalotInfo '节点端服务已重启。'
            }
        }
        return $script:ExitOk
    }
    catch {
        Write-PikalotError "执行 $Action 失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }
}

function Invoke-AgentStatus {
    param([System.Collections.IDictionary]$Options)
    $status = Get-AgentStatusObject
    if ($Options['Json']) {
        $json = $status | ConvertTo-Json -Compress
        Write-PikalotInfo $json
    }
    else {
        $installedText = if ($status.installed) { '是' } else { '否' }
        $versionText = if ($null -eq $status.version) { '—' } else { $status.version }
        Write-PikalotInfo "组件: $($status.component)"
        Write-PikalotInfo "已安装: $installedText"
        Write-PikalotInfo "版本: $versionText"
        Write-PikalotInfo "服务状态: $($status.service)"
    }
    return $script:ExitOk
}

function Invoke-AgentLogs {
    param([System.Collections.IDictionary]$Options)
    $paths = Get-PikalotPaths
    if (-not (Test-Path -LiteralPath $paths.LogsDir -PathType Container)) {
        Write-PikalotError "日志目录不存在: $($paths.LogsDir)"
        return $script:ExitFailed
    }

    $logFile = Get-ChildItem -LiteralPath $paths.LogsDir -File | Sort-Object -Property LastWriteTime -Descending | Select-Object -First 1
    if ($null -eq $logFile) {
        Write-PikalotError "日志目录中尚无日志文件: $($paths.LogsDir)"
        return $script:ExitFailed
    }

    $lines = [int]$Options['Lines']
    try {
        if ($Options['Follow']) {
            Get-Content -LiteralPath $logFile.FullName -Tail $lines -Wait -Encoding UTF8
        }
        else {
            Get-Content -LiteralPath $logFile.FullName -Tail $lines -Encoding UTF8
        }
        return $script:ExitOk
    }
    catch {
        Write-PikalotError "读取日志失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }
}

function Invoke-AgentConfig {
    param(
        [System.Collections.IDictionary]$Options,
        [string]$ConfigFileOverride = '',
        [switch]$SkipRestart
    )
    $paths = Get-PikalotPaths
    $configFile = if ([string]::IsNullOrEmpty($ConfigFileOverride)) { $paths.ConfigFile } else { $ConfigFileOverride }

    if (-not (Test-Path -LiteralPath $configFile -PathType Leaf)) {
        Write-PikalotError "配置文件不存在: $configFile"
        return $script:ExitFailed
    }

    $cfg = $null
    try {
        $text = [System.IO.File]::ReadAllText($configFile, [System.Text.Encoding]::UTF8)
        $cfg = ConvertFrom-AgentToml -Text $text
    }
    catch {
        Write-PikalotError "读取配置文件失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }

    $configArgs = @($Options['ConfigArgs'])
    if ($configArgs.Length -eq 0) {
        Write-PikalotInfo (Format-AgentConfigForDisplay -Config $cfg).TrimEnd("`r", "`n")
        return $script:ExitOk
    }

    $updates = $null
    try {
        $updates = Parse-ConfigUpdatePairs -ConfigArgs $configArgs
    }
    catch {
        Write-PikalotError $_.Exception.Message
        return $script:ExitArgError
    }

    foreach ($key in $updates.Keys) {
        $cfg[$key] = $updates[$key]
    }

    try {
        Write-Utf8NoBomFile -Path $configFile -Content (ConvertTo-AgentToml -Config $cfg)
        if ([string]::IsNullOrEmpty($ConfigFileOverride)) {
            Set-RestrictedAcl -Path $configFile
        }
    }
    catch {
        Write-PikalotError "写入配置文件失败: $($_.Exception.Message)"
        return $script:ExitFailed
    }

    if (-not $SkipRestart) {
        Write-PikalotInfo '配置已保存，正在重启节点端服务使其生效...'
        return (Invoke-AgentServiceAction -Action 'restart')
    }

    Write-PikalotInfo '配置已保存。'
    return $script:ExitOk
}

# ==============================================================================
# 交互菜单
# ==============================================================================

function Invoke-InteractiveAgentInstall {
    $server = (Read-Host '主控地址（主机:端口）').Trim()
    if (-not (Test-ValidServerAddress -Address $server)) {
        Write-PikalotError "主控地址格式无效（须为 主机:端口）: $server"
        return $script:ExitArgError
    }
    $tlsAnswer = (Read-Host '是否使用 TLS [y/N]').Trim().ToLowerInvariant()
    $useTls = ($tlsAnswer -eq 'y' -or $tlsAnswer -eq 'yes')
    $secureSecret = Read-Host '连接密钥' -AsSecureString
    $plainSecret = ConvertFrom-SecureStringToPlain -SecureValue $secureSecret
    if ([string]::IsNullOrWhiteSpace($plainSecret)) {
        Write-PikalotError '连接密钥不能为空。'
        return $script:ExitArgError
    }
    $opts = [ordered]@{
        Version                = ''
        Channel                = 'stable'
        ChannelExplicit        = $false
        Server                 = $server
        Tls                    = $useTls
        TlsExplicit            = $true
        SecretFile             = ''
        Uuid                   = ''
        Nic                    = ''
        NicExplicit            = $false
        DisableCommandExecute  = $false
        DisableNat             = $false
        DisableForceUpdate     = $false
        DisableAutoUpdate      = $false
        DisableProbe           = $false
        DisableRemoteUninstall = $false
    }
    return (Invoke-AgentInstall -Options $opts -SecretOverride $plainSecret)
}

function Invoke-InteractiveMenu {
    while ($true) {
        Write-PikalotInfo ''
        Write-PikalotInfo '=== Pikalot 节点端管理 ==='
        Write-PikalotInfo '1. 安装节点端 (install)'
        Write-PikalotInfo '2. 升级节点端 (upgrade)'
        Write-PikalotInfo '3. 卸载节点端 (uninstall)'
        Write-PikalotInfo '4. 启动服务 (start)'
        Write-PikalotInfo '5. 停止服务 (stop)'
        Write-PikalotInfo '6. 重启服务 (restart)'
        Write-PikalotInfo '7. 查看状态 (status)'
        Write-PikalotInfo '8. 查看日志 (logs)'
        Write-PikalotInfo '9. 查看/修改配置 (config)'
        Write-PikalotInfo '0. 退出'

        $choice = (Read-Host '请选择操作 [0-9]').Trim()
        switch ($choice) {
            '1' { & $script:ManagerPath --interactive-install agent }
            '2' { & $script:ManagerPath upgrade agent }
            '3' {
                $confirm = (Read-Host '确认卸载节点端？[y/N]').Trim().ToLowerInvariant()
                if ($confirm -ne 'y' -and $confirm -ne 'yes') {
                    Write-PikalotInfo '已取消卸载。'
                    continue
                }
                $purgeAnswer = (Read-Host '是否同时删除配置与日志目录（--purge）？[y/N]').Trim().ToLowerInvariant()
                $opts = [ordered]@{
                    Purge = ($purgeAnswer -eq 'y' -or $purgeAnswer -eq 'yes')
                    Yes   = $true
                }
                [void](Invoke-AgentUninstall -Options $opts)
            }
            '4' { [void](Invoke-AgentServiceAction -Action 'start') }
            '5' { [void](Invoke-AgentServiceAction -Action 'stop') }
            '6' { [void](Invoke-AgentServiceAction -Action 'restart') }
            '7' { [void](Invoke-AgentStatus -Options ([ordered]@{ Json = $false })) }
            '8' {
                $linesInput = (Read-Host "显示行数（默认 $($script:DefaultLogLines)）").Trim()
                $lines = $script:DefaultLogLines
                if (-not [string]::IsNullOrEmpty($linesInput)) {
                    $parsedLines = 0
                    if (-not [int]::TryParse($linesInput, [ref]$parsedLines) -or $parsedLines -lt 1) {
                        Write-PikalotError "行数必须为正整数: $linesInput"
                        continue
                    }
                    $lines = $parsedLines
                }
                $followAnswer = (Read-Host '是否持续跟踪（--follow）？[y/N]').Trim().ToLowerInvariant()
                $opts = [ordered]@{
                    Lines  = $lines
                    Follow = ($followAnswer -eq 'y' -or $followAnswer -eq 'yes')
                }
                [void](Invoke-AgentLogs -Options $opts)
            }
            '9' {
                $viewRc = Invoke-AgentConfig -Options ([ordered]@{ ConfigArgs = @() })
                if ($viewRc -ne $script:ExitOk) {
                    continue
                }
                $keyName = (Read-Host '输入要修改的配置项名（直接回车返回）').Trim()
                if ([string]::IsNullOrEmpty($keyName)) {
                    continue
                }
                if (-not $script:ConfigKeyTypes.ContainsKey($keyName)) {
                    Write-PikalotError "未知配置项: $keyName"
                    continue
                }
                $newVal = ''
                if ($keyName -eq 'secret') {
                    $secVal = Read-Host '新连接密钥' -AsSecureString
                    $newVal = ConvertFrom-SecureStringToPlain -SecureValue $secVal
                }
                else {
                    $newVal = Read-Host "请输入 $keyName 的新值"
                }
                [void](Invoke-AgentConfig -Options ([ordered]@{ ConfigArgs = @("$keyName=$newVal") }))
            }
            '0' { return $script:ExitOk }
            default { Write-PikalotError "无效选项: $choice" }
        }
    }
}

# ==============================================================================
# 主入口
# ==============================================================================

function Invoke-PikalotMain {
    param([object[]]$CliArgs, [string]$SourcePath)

    $refresh = $CliArgs.Count -eq 0 -or $CliArgs[0] -in @('install', 'upgrade', 'bootstrap', '--interactive-install')
    if ($refresh) {
        $envCheck = Test-PikalotEnvironment
        if (-not $envCheck.Ok) {
            Write-PikalotError $envCheck.Message
            return $script:ExitEnvError
        }
        try {
            $relaunch = Update-PikalotManager -SourcePath $SourcePath -AllowOffline:($CliArgs.Count -eq 0)
        }
        catch {
            Write-PikalotError "管理脚本更新失败: $($_.Exception.Message)"
            return $script:ExitVerifyError
        }
        if ($relaunch) {
            & $script:ManagerPath @CliArgs
            return $LASTEXITCODE
        }
        if ($CliArgs.Count -eq 1 -and $CliArgs[0] -eq 'bootstrap') {
            Write-PikalotInfo '管理脚本已就绪，重新打开 CMD 后输入 pika 打开菜单。'
            return $script:ExitOk
        }
        if ($CliArgs.Count -eq 2 -and $CliArgs[0] -eq '--interactive-install' -and $CliArgs[1] -eq 'agent') {
            if (-not (Test-IsInteractiveSession)) { return $script:ExitArgError }
            return (Invoke-InteractiveAgentInstall)
        }
    }

    $parsed = Parse-PikalotArguments -RawArgs $CliArgs
    if (-not $parsed.Ok) {
        Write-PikalotError $parsed.Error
        return $parsed.ExitCode
    }

    if ($parsed.Mode -eq 'interactive') {
        if (-not (Test-IsInteractiveSession)) {
            Write-PikalotError '当前非交互终端，无法打开菜单。请使用无头命令调用：pikalot.ps1 <命令> agent [参数]'
            return $script:ExitArgError
        }
        $envCheck = Test-PikalotEnvironment
        if (-not $envCheck.Ok) {
            Write-PikalotError $envCheck.Message
            return $script:ExitEnvError
        }
        return (Invoke-InteractiveMenu)
    }

    $envCheck = Test-PikalotEnvironment
    if (-not $envCheck.Ok) {
        Write-PikalotError $envCheck.Message
        return $script:ExitEnvError
    }

    switch ($parsed.Command) {
        'install'   { return (Invoke-AgentInstall -Options $parsed) }
        'upgrade'   { return (Invoke-AgentUpgrade -Options $parsed) }
        'uninstall' { return (Invoke-AgentUninstall -Options $parsed) }
        'start'     { return (Invoke-AgentServiceAction -Action 'start') }
        'stop'      { return (Invoke-AgentServiceAction -Action 'stop') }
        'restart'   { return (Invoke-AgentServiceAction -Action 'restart') }
        'status'    { return (Invoke-AgentStatus -Options $parsed) }
        'logs'      { return (Invoke-AgentLogs -Options $parsed) }
        'config'    { return (Invoke-AgentConfig -Options $parsed) }
        default {
            Write-PikalotError "未知命令: $($parsed.Command)"
            return $script:ExitArgError
        }
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    exit (Invoke-PikalotMain -CliArgs $args -SourcePath $PSCommandPath)
}
