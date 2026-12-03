# 在线执行 Windows 节点端管理命令，不创建脚本文件。
$ErrorActionPreference = 'Stop'
$rc = 4
try {
    $cli = [object[]](ConvertFrom-Json -InputObject $env:PIKALOT_MANAGER_ARGS)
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
    $block = [ScriptBlock]::Create($code)
    if ($env:PIKALOT_MANAGER_WAIT_PID) {
        $parent = Get-Process -Id ([int]$env:PIKALOT_MANAGER_WAIT_PID) -ErrorAction SilentlyContinue
        if ($null -ne $parent) { $parent.WaitForExit() }
    }
    . $block
    $script:GitHubProxyPrefix = $prefix
    $script:GitHubProxyReady = $true
    $rc = 1
    $rc = Invoke-PikalotMain -CliArgs $cli
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($env:PIKALOT_MANAGER_PAUSE -eq '1') { [void](Read-Host '按回车关闭窗口') }
}
exit $rc
