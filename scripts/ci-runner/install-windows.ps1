# Installs (or updates) the foreman-local-win GitHub Actions runner on this Windows PC.
# No admin rights needed. From a checkout of Foreman, in PowerShell:
#   powershell -ExecutionPolicy Bypass -File scripts\ci-runner\install-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\ci-runner\install-windows.ps1 -Remove
#
# What you get (the Windows twin of install.sh):
#   - the runner in %LOCALAPPDATA%\fci, registered to Hellsparks/Foreman, label foreman-local-win;
#   - a job-started hook that refuses any job that isn't the owner's own push, manual run
#     or same-repo pull request, whatever the workflow file says;
#   - its own rustup/cargo homes and a cargo target dir outside the checkout (warm cache,
#     your own toolchain untouched), wiped past 30 GB by the job-completed hook;
#   - a logon task (below-normal priority, hidden) that starts it, sets the repo variable
#     LOCAL_CI_WINDOWS to "on", and back to "off" when the runner stops or Windows shuts
#     down, so CI falls back to GitHub's windows-latest while this PC is off.
# Unlike Linux there is no sandbox: jobs run as you. The hook is what keeps others out.
# Needs: gh (logged in), Git for Windows, Visual Studio Build Tools with the C++ workload.
param([switch]$Remove)
$ErrorActionPreference = 'Stop'

$Repo = 'Hellsparks/Foreman'
$Label = 'foreman-local-win'
$Root = Join-Path $env:LOCALAPPDATA 'fci'
$Task = 'Foreman CI runner'
$OffTask = 'Foreman CI runner off at shutdown'
$Here = $PSScriptRoot

function Set-LocalCi([string]$value) {
    & gh variable set LOCAL_CI_WINDOWS --repo $Repo --body $value
}

if ($Remove) {
    Unregister-ScheduledTask -TaskName $Task -Confirm:$false -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName $OffTask -Confirm:$false -ErrorAction SilentlyContinue
    Get-Process -Name 'Runner.Listener', 'Runner.Worker' -ErrorAction SilentlyContinue | Stop-Process -Force
    if (Test-Path (Join-Path $Root '.runner')) {
        $token = & gh api -X POST "repos/$Repo/actions/runners/remove-token" --jq .token
        Push-Location $Root; try { & .\config.cmd remove --token $token } finally { Pop-Location }
    }
    Set-LocalCi 'off'
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
    Write-Output 'foreman-local-win runner removed'
    exit 0
}

# Prerequisites.
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw 'gh (GitHub CLI) is missing: winget install GitHub.cli, then gh auth login' }
& gh auth status | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'gh is not logged in: run gh auth login' }
$gitBin = Join-Path $env:ProgramFiles 'Git\bin'
if (-not (Test-Path (Join-Path $gitBin 'bash.exe'))) { throw 'Git for Windows is missing (CI steps need its bash): winget install Git.Git' }
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$msvc = if (Test-Path $vswhere) { & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath } else { $null }
if (-not $msvc) { throw 'Visual Studio Build Tools with "Desktop development with C++" are missing (Rust needs the MSVC linker)' }

New-Item -ItemType Directory -Force -Path $Root, "$Root\hooks", "$Root\cache", "$Root\cargo", "$Root\rustup" | Out-Null

# 1. Runner binaries: latest release, checked against the SHA-256 in its release notes.
if (-not (Test-Path (Join-Path $Root 'config.cmd'))) {
    $tag = & gh api repos/actions/runner/releases/latest --jq .tag_name
    $ver = $tag.TrimStart('v')
    $file = "actions-runner-win-x64-$ver.zip"
    $body = (& gh api repos/actions/runner/releases/latest --jq .body) -join "`n"
    if ($body -notmatch '<!-- BEGIN SHA win-x64 -->([0-9a-f]{64})') { throw 'no win-x64 checksum in the release notes' }
    $want = $Matches[1]
    $zip = Join-Path $Root $file
    Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/actions/runner/releases/download/$tag/$file" -OutFile $zip
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLower()
    if ($got -ne $want) { Remove-Item $zip; throw "checksum mismatch: $got, want $want" }
    Expand-Archive -LiteralPath $zip -DestinationPath $Root -Force
    Remove-Item $zip
}

# 2. Hooks and the start wrapper, copied out of the checkout so a pull request can't change them.
Copy-Item -Force (Join-Path $Here 'job-started.ps1') "$Root\hooks\job-started.ps1"
Copy-Item -Force (Join-Path $Here 'job-completed.ps1') "$Root\hooks\job-completed.ps1"

# 3. Register once (the token is short-lived and never written to disk by us).
if (-not (Test-Path (Join-Path $Root '.runner'))) {
    $token = & gh api -X POST "repos/$Repo/actions/runners/registration-token" --jq .token
    Push-Location $Root
    try {
        & .\config.cmd --unattended --replace --url "https://github.com/$Repo" --token $token `
            --name "$Label-$env:COMPUTERNAME" --labels $Label --work _work
        if ($LASTEXITCODE -ne 0) { throw 'runner registration failed' }
    } finally { Pop-Location }
}

# 4. Environment every job gets. Git's bash goes first on PATH so "shell: bash" steps
# don't pick up WSL's bash.exe from System32.
@(
    "CARGO_HOME=$Root\cargo",
    "RUSTUP_HOME=$Root\rustup",
    "CARGO_TARGET_DIR=$Root\cache\target",
    "npm_config_cache=$Root\cache\npm",
    # aws-lc-sys needs NASM on Windows; GitHub's image has it, this PC may not.
    # Use the assembly objects the crate ships instead of installing NASM.
    "AWS_LC_SYS_PREBUILT_NASM=1",
    "ACTIONS_RUNNER_HOOK_JOB_STARTED=$Root\hooks\job-started.ps1",
    "ACTIONS_RUNNER_HOOK_JOB_COMPLETED=$Root\hooks\job-completed.ps1"
) | Set-Content -Encoding ASCII -LiteralPath "$Root\.env"
$path = @("$Root\cargo\bin", $gitBin) + ($env:Path -split ';' | Where-Object { $_ -and $_ -notlike "*\.cargo\bin*" })
($path -join ';') | Set-Content -Encoding ASCII -NoNewline -LiteralPath "$Root\.path"

# 5. Start wrapper: LOCAL_CI_WINDOWS on, run the runner (it restarts itself after updates),
# LOCAL_CI_WINDOWS off when it ends.
@"
`$ErrorActionPreference = 'Continue'
Set-Location -LiteralPath '$Root'
# The runner looks up "bash" on its own PATH; without this it finds WSL's System32\bash.exe.
`$env:Path = '$Root\cargo\bin;$gitBin;' + `$env:Path
& gh variable set LOCAL_CI_WINDOWS --repo $Repo --body on
try { & '$Root\run.cmd' } finally { & gh variable set LOCAL_CI_WINDOWS --repo $Repo --body off }
"@ | Set-Content -Encoding ASCII -LiteralPath "$Root\start.ps1"

# 6. Logon task, hidden, below-normal priority (jobs inherit it), restarts on failure.
$ps = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$me = "$env:USERDOMAIN\$env:USERNAME"
$action = New-ScheduledTaskAction -Execute $ps -Argument "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$Root\start.ps1`""
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $me
$settings = New-ScheduledTaskSettingsSet -Priority 7 -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -MultipleInstances IgnoreNew
$principal = New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null

# 7. Best-effort "off" at shutdown/restart (System event 1074), in case the wrapper is
# killed before it can say so.
$offAction = New-ScheduledTaskAction -Execute $ps -Argument "-NoProfile -WindowStyle Hidden -Command `"gh variable set LOCAL_CI_WINDOWS --repo $Repo --body off`""
$class = Get-CimClass -Namespace Root/Microsoft/Windows/TaskScheduler -ClassName MSFT_TaskEventTrigger
$offTrigger = New-CimInstance -CimClass $class -ClientOnly
$offTrigger.Enabled = $true
$offTrigger.Subscription = '<QueryList><Query Id="0" Path="System"><Select Path="System">*[System[Provider[@Name=''User32''] and EventID=1074]]</Select></Query></QueryList>'
Register-ScheduledTask -TaskName $OffTask -Action $offAction -Trigger $offTrigger -Settings (New-ScheduledTaskSettingsSet -Priority 4) -Principal $principal -Force | Out-Null

# Start now and show the result.
Stop-ScheduledTask -TaskName $Task -ErrorAction SilentlyContinue
Get-Process -Name 'Runner.Listener' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-ScheduledTask -TaskName $Task
Start-Sleep -Seconds 10
# (no double quotes in the jq filter: Windows PowerShell 5.1 mangles them for native commands)
& gh api "repos/$Repo/actions/runners" --jq '.runners[] | [.name, .status] | @tsv'
& gh variable list --repo $Repo
