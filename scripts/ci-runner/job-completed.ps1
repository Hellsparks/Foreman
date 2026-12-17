# Windows twin of job-completed.sh: runs after every job on the foreman-local-win runner.
# Wipes the shared cargo target dir once it passes the cap (default 30 GB) and deletes
# runner logs and temp files older than 14 days. Best-effort: never fails the job.
$ErrorActionPreference = 'SilentlyContinue'
$Root = Split-Path -Parent $PSScriptRoot
$CapGB = if ($env:FOREMAN_CI_TARGET_CAP_GB) { [int]$env:FOREMAN_CI_TARGET_CAP_GB } else { 30 }
$Target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'cache\target' }

if (Test-Path -LiteralPath $Target) {
    $bytes = (Get-ChildItem -LiteralPath $Target -Recurse -File -Force | Measure-Object -Property Length -Sum).Sum
    $gb = [math]::Round($bytes / 1GB, 1)
    if ($gb -gt $CapGB) {
        Write-Output "foreman-local-win runner: cargo target is $gb GB (cap $CapGB GB), wiping it"
        Remove-Item -LiteralPath $Target -Recurse -Force
    } else {
        Write-Output "foreman-local-win runner: cargo target is $gb GB (cap $CapGB GB)"
    }
}

$cutoff = (Get-Date).AddDays(-14)
foreach ($dir in @((Join-Path $Root '_diag'), (Join-Path $Root '_work\_temp'))) {
    Get-ChildItem -LiteralPath $dir -Recurse -Force |
        Where-Object { $_.LastWriteTime -lt $cutoff -and -not $_.PSIsContainer } |
        Remove-Item -Force
}
exit 0
