#requires -Version 7.0
[CmdletBinding()]
param([ValidateRange(1, 180)][int]$SmokeTimeoutSeconds = 30)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Invoke-AgentHubSmoke {
    param([string]$Executable, [string]$Flag, [string]$Screenshot)
    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Executable
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($Executable)
    $start.ArgumentList.Add($Flag)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardError = $true
    if ($Screenshot) { $start.Environment['AGENTHUB_SCREENSHOT'] = $Screenshot }
    $process = [System.Diagnostics.Process]::Start($start)
    try {
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(1000 * $SmokeTimeoutSeconds)) {
            $process.Kill($true)
            throw "$Flag timed out after $SmokeTimeoutSeconds s."
        }
        if ($process.ExitCode -ne 0) {
            throw "$Flag failed with exit code $($process.ExitCode). $($stderr.GetAwaiter().GetResult())"
        }
        Write-Host "$Flag passed."
    } finally {
        $process.Dispose()
    }
}

$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
$staging = Join-Path ([IO.Path]::GetTempPath()) ('AgentHub-' + [guid]::NewGuid().ToString('N'))
Push-Location -LiteralPath $root
try {
    if ($env:GITHUB_ACTIONS -eq 'true') {
        cargo test --locked --bin agenthub windows::glass::pixels::composed_corners_and_gap_at_150_percent -- --exact --ignored --nocapture
        if ($LASTEXITCODE -ne 0) { throw "Windows composition check failed." }
    }
    # Cargo may place the executable under a configured target triple.
    $artifacts = @(cargo build --release --locked --bin agenthub --target-dir target --message-format=json-render-diagnostics |
        ForEach-Object { ConvertFrom-Json -InputObject $_ -AsHashtable } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'agenthub' -and
                       $_.target.kind -contains 'bin' -and $_.executable })
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
    $null = [IO.Directory]::CreateDirectory($dist)
    $null = [IO.Directory]::CreateDirectory($staging)
    $exe = Join-Path $staging 'AgentHub.exe'
    if ($artifacts.Count -ne 1) { throw 'Expected a single AgentHub executable from Cargo.' }
    Copy-Item -LiteralPath $artifacts[0].executable -Destination $exe
    $screenshot = Join-Path $dist 'agenthub-windows.bmp'
    $views = @(
        'windows', 'scoped', 'sessions', 'search', 'grouped', 'detail', 'detail-pet',
        'detail-hidden', 'detail-empty', 'detail-running', 'detail-readonly', 'detail-work', 'detail-multiline',
        'detail-tools', 'detail-table', 'detail-links', 'question', 'approval', 'high-risk',
        'review', 'review-edit', 'usage', 'usage-local', 'start', 'pet', 'studio', 'notifications',
        'settings', 'themes', 'motion-preview', 'motion-paused', 'popup', 'keyboard', 'notice', 'pill', 'preview', 'notch', 'notch-collapsed',
        'left-edge', 'quota', 'edges', 'zcode', 'island', 'island-running', 'island-done',
        'island-approval', 'taskbar', 'taskbar-mini', 'obsidian'
    ) | ForEach-Object { Join-Path $dist "agenthub-$_.bmp" }
    foreach ($view in $views) {
        if (Test-Path -LiteralPath $view) { Remove-Item -LiteralPath $view -Force }
    }
    Invoke-AgentHubSmoke -Executable $exe -Flag '--smoke-test'
    Invoke-AgentHubSmoke -Executable $exe -Flag '--ui-smoke' -Screenshot $screenshot
    foreach ($view in $views) {
        $bitmap = [IO.File]::ReadAllBytes($view)
        if ($bitmap.Length -le 54 -or $bitmap[0] -ne 0x42 -or $bitmap[1] -ne 0x4d) {
            throw "Missing or malformed native UI screenshot $view"
        }
    }

    $name = 'AgentHub-Windows-x64.zip'
    $zip = Join-Path $dist $name
    Compress-Archive -LiteralPath @(
        $exe
        (Join-Path $root 'THIRD_PARTY_NOTICES.txt')
        (Join-Path $root 'examples/otter-apricot.json')
        (Join-Path $root 'examples/otter-mint.json')
    ) -DestinationPath $zip -CompressionLevel Optimal -Force
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$zip.sha256", "$hash  $name`n", [Text.Encoding]::ASCII)
    Write-Host "$hash  $zip"
} finally {
    Pop-Location
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
}
