# 在线执行 Windows 节点端管理命令，不创建脚本文件。
$ErrorActionPreference = 'Stop'
function Get-ConfiguredGitHubMirrors {
    if (Test-Path Env:PIKALOT_GITHUB_MIRRORS) {
        $env:PIKALOT_GITHUB_MIRRORS -split '\r?\n' | Where-Object { $_ }
    } else {
        $config = Join-Path $env:ProgramData 'Pikalot Agent\agent.toml'
        $line = if (Test-Path -LiteralPath $config -PathType Leaf) {
            Get-Content -LiteralPath $config | Where-Object { $_ -cmatch '^\s*github_mirrors\s*=' } | Select-Object -First 1
        }
        if ($null -ne $line) {
            [regex]::Matches(($line -split '=', 2)[1], '"https://(?:[^"\\]|\\.)*"') | ForEach-Object {
                $_.Value | ConvertFrom-Json
            }
        } else {
            'https://gh-proxy.org/'
        }
    }
}
$rc = 4
try {
    $cli = [object[]](ConvertFrom-Json -InputObject $env:PIKALOT_MANAGER_ARGS)
    $url = 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $prefixes = @('')
    $prefix = ''
    $rc = 2
    $proxy = ''
    $filtered = New-Object System.Collections.Generic.List[object]
    for ($i = 0; $i -lt $cli.Count; $i++) {
        if ($cli[$i] -ceq '--proxy') {
            if ($proxy -or ($i + 1) -ge $cli.Count -or [string]$cli[$i + 1] -cnotmatch '^(https://)?[a-zA-Z0-9][a-zA-Z0-9.-]*(:[0-9]+)?(/[a-zA-Z0-9._~/-]*)?$') {
                throw '--proxy 需要一个 HTTPS 镜像域名或 URL，且只能指定一次。'
            }
            $i++
            $proxy = [string]$cli[$i]
        } else {
            $filtered.Add($cli[$i])
        }
    }
    $cli = $filtered.ToArray()
    if ($proxy -and ($cli.Count -eq 0 -or $cli[0] -notin @('install', 'upgrade'))) {
        throw '--proxy 仅适用于 install 和 upgrade。'
    }
    $rc = 4
    if ($proxy) {
        $prefixes = @('https://' + ($proxy -creplace '^https://', '').TrimEnd('/') + '/')
    } else {
        try {
            $trace = (Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 -Uri 'https://blog.cloudflare.com/cdn-cgi/trace').Content
            if ($trace -cmatch '(?m)^loc=CN\r?$') {
                $prefixes = @(Get-ConfiguredGitHubMirrors)
                if ($prefixes.Count -eq 0) { $prefixes = @('') }
            }
        } catch { Write-Warning '无法判断公网 IP 地区，直接访问 GitHub。' }
    }
    $block = $null
    $lastError = $null
    foreach ($prefix in $prefixes) {
        try {
            $response = Invoke-WebRequest -UseBasicParsing -TimeoutSec 30 -Headers @{ 'Cache-Control' = 'no-cache' } -Uri ($prefix + $url)
            $code = [Text.Encoding]::UTF8.GetString($response.RawContentStream.ToArray()).TrimStart([char]0xFEFF)
            if (-not $code.StartsWith('# Pikalot Windows 节点端管理脚本。')) { throw '管理脚本内容无效' }
            $block = [ScriptBlock]::Create($code)
            break
        } catch { $lastError = $_ }
    }
    if ($null -eq $block) { throw $lastError }
    if ($env:PIKALOT_MANAGER_WAIT_PID) {
        $parent = Get-Process -Id ([int]$env:PIKALOT_MANAGER_WAIT_PID) -ErrorAction SilentlyContinue
        if ($null -ne $parent) { $parent.WaitForExit() }
    }
    . $block
    $script:GitHubProxyPrefix = $prefix
    $script:GitHubProxyPrefixes = $prefixes
    $script:GitHubProxyReady = $true
    $rc = 1
    $rc = Invoke-PikalotMain -CliArgs $cli
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($env:PIKALOT_MANAGER_PAUSE -eq '1') { [void](Read-Host '按回车关闭窗口') }
}
exit $rc
