# Windows 管理脚本独立更新测试（不修改系统 PATH 或真实安装目录）。
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not $env:ProgramFiles) { $env:ProgramFiles = $PSScriptRoot }
if (-not $env:ProgramData) { $env:ProgramData = $PSScriptRoot }
. (Join-Path $PSScriptRoot 'pikalot.ps1')
$testDir = Join-Path ([IO.Path]::GetTempPath()) ('pikalot-manager-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $testDir | Out-Null
try {
    $script:ManagerDir = Join-Path $testDir 'manager'
    $script:ManagerPath = Join-Path $script:ManagerDir 'pikalot.ps1'
    $script:RawFixture = Join-Path $testDir 'raw.ps1'
    $script:DownloadMode = 'ok'
    $script:EntryCalls = 0
    $script:DownloadCalls = 0
    $script:TestRegion = 'JP'
    $source = Join-Path $PSScriptRoot 'pikalot.ps1'
    Copy-Item -LiteralPath $source -Destination $script:RawFixture

    function Invoke-WebRequest {
        param($Uri, $OutFile, [switch]$UseBasicParsing, $TimeoutSec, $Headers, $ErrorAction)
        if ($Uri -eq 'https://blog.cloudflare.com/cdn-cgi/trace') { return @{ Content = "ip=192.0.2.1`nloc=$script:TestRegion`n" } }
        $prefix = if ($script:TestRegion -eq 'CN') { 'https://gh-proxy.org/' } else { '' }
        if ($Uri -ne ($prefix + 'https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1')) { throw "Unexpected URL: $Uri" }
        $script:DownloadCalls++
        if ($script:DownloadMode -eq 'offline') { throw 'Simulated connection failure' }
        if ($script:DownloadMode -eq 'invalid') {
            [IO.File]::WriteAllText($OutFile, '<html>invalid</html>')
            return
        }
        Copy-Item -LiteralPath $script:RawFixture -Destination $OutFile
    }
    function Install-PikalotManagerEntry { $script:EntryCalls++ }

    if (-not (Update-PikalotManager -SourcePath $source)) { throw 'Bootstrap must relaunch installed manager' }
    $script:TestRegion = 'CN'
    if ((Get-FileHash $source).Hash -ne (Get-FileHash $script:ManagerPath).Hash) { throw 'Bootstrap content mismatch' }
    if (Update-PikalotManager -SourcePath $script:ManagerPath) { throw 'Unchanged manager must not relaunch' }

    $script:TestRegion = 'JP'
    [IO.File]::AppendAllText($script:RawFixture, "`r`n# newer independent manager`r`n")
    if (-not (Update-PikalotManager -SourcePath $script:ManagerPath)) { throw 'Changed manager must relaunch' }
    $expected = (Get-FileHash $script:RawFixture).Hash
    if ((Get-FileHash $script:ManagerPath).Hash -ne $expected) { throw 'Updated content mismatch' }

    foreach ($mode in @('offline','invalid')) {
        $script:DownloadMode = $mode
        $failed = $false
        try { [void](Update-PikalotManager -SourcePath $script:ManagerPath) }
        catch { $failed = $true }
        if (-not $failed) { throw "Upgrade must fail for $mode" }
        if ((Get-FileHash $script:ManagerPath).Hash -ne $expected) { throw "Manager overwritten for $mode" }
        if (Update-PikalotManager -SourcePath $script:ManagerPath -AllowOffline) { throw 'Offline menu must retain local manager' }
    }
    if ($script:EntryCalls -ne 3 -or $script:DownloadCalls -ne 7) { throw 'Unexpected refresh counts' }
    if (@(Get-ChildItem -LiteralPath $script:ManagerDir -Force).Count -ne 1) { throw 'Staged update files were not cleaned' }
    Write-Output 'PASS Windows manager bootstrap, update, unchanged, failure and offline menu'
}
finally {
    Remove-Item -LiteralPath $testDir -Recurse -Force
}
