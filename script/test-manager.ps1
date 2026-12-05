# 在线脚本执行测试：只使用内存中的响应，不接触真实安装目录。
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$testState = @{ Region = 'JP'; Mode = 'ok'; Calls = 0; Prefix = ''; Result = ''; TraceCalls = 0 }
$env:PIKALOT_MANAGER_ARGS = '["upgrade","agent","--channel","dev"]'
$env:PIKALOT_GITHUB_MIRRORS = 'https://gh-proxy.org/'

function Invoke-WebRequest {
    param($Uri, [switch]$UseBasicParsing, $TimeoutSec, $Headers)
    if ($Uri -eq 'https://blog.cloudflare.com/cdn-cgi/trace') {
        $testState.TraceCalls++
        return @{ Content = "ip=192.0.2.1`nloc=$($testState.Region)`n" }
    }
    $expected = $testState.Prefix + 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1'
    if ($Uri -ne $expected) { throw "Unexpected URL: $Uri" }
    $testState.Calls++
    if ($testState.Mode -eq 'offline') { throw 'Simulated connection failure' }
    $code = switch ($testState.Mode) {
        'invalid' { '<html>invalid</html>' }
        'syntax' { "# Pikalot Windows 节点端管理脚本。`nfunction {" }
        default {
            @'
# Pikalot Windows 节点端管理脚本。
function Invoke-PikalotMain {
    param([object[]]$CliArgs)
    $testState.Result = ($CliArgs -join ' ') + '|' + $script:GitHubProxyPrefix + '|' + $script:GitHubProxyReady
    return 0
}
'@
        }
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes($code)
    return @{ RawContentStream = [IO.MemoryStream]::new($bytes) }
}

try {
    foreach ($region in @('JP','CN')) {
        $testState.Region = $region
        $testState.Prefix = if ($region -eq 'CN') { 'https://gh-proxy.org/' } else { '' }
        & (Join-Path $PSScriptRoot 'online.ps1')
        if ($LASTEXITCODE -ne 0 -or $testState.Result -ne ('upgrade agent --channel dev|' + $testState.Prefix + '|True')) {
            throw "Online invocation failed for $region"
        }
    }
    $testState.Prefix = 'https://mirror.example.com/'
    $env:PIKALOT_MANAGER_ARGS = '["upgrade","agent","--proxy","mirror.example.com","--channel","dev"]'
    & (Join-Path $PSScriptRoot 'online.ps1')
    if ($LASTEXITCODE -ne 0 -or $testState.Result -ne 'upgrade agent --channel dev|https://mirror.example.com/|True' -or $testState.TraceCalls -ne 2) {
        throw 'Explicit proxy must override region detection'
    }
    $env:PIKALOT_MANAGER_ARGS = '["upgrade","agent","--channel","dev"]'
    $env:PIKALOT_GITHUB_MIRRORS = "https://unavailable.example.com/`nhttps://gh-proxy.org/"
    $testState.Prefix = 'https://gh-proxy.org/'
    & (Join-Path $PSScriptRoot 'online.ps1')
    if ($LASTEXITCODE -ne 0 -or $testState.Result -ne 'upgrade agent --channel dev|https://gh-proxy.org/|True') { throw 'Mirror priority fallback failed' }
    $env:PIKALOT_GITHUB_MIRRORS = 'https://gh-proxy.org/'
    foreach ($mode in @('offline','invalid','syntax')) {
        $testState.Mode = $mode
        $testState.Result = ''
        & (Join-Path $PSScriptRoot 'online.ps1')
        if ($LASTEXITCODE -ne 4 -or $testState.Result) { throw "Expected no execution for $mode" }
    }
    if ($testState.Calls -ne 7) { throw 'Unexpected download count' }
    Write-Output 'PASS Windows online manager execution, region selection, download failure and syntax validation'
}
finally {
    Remove-Item Env:PIKALOT_MANAGER_ARGS,Env:PIKALOT_GITHUB_MIRRORS -ErrorAction SilentlyContinue
}
exit 0
