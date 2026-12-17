# Windows twin of job-started.sh: runs before every job on the foreman-local-win runner
# (ACTIONS_RUNNER_HOOK_JOB_STARTED). The installed copy lives in the runner folder, so a
# pull request can't change it. Any job that isn't the owner's own push, manual run or
# same-repo pull request fails here, before its checkout or steps run.
$ErrorActionPreference = 'Stop'
$Owner = 'Hellsparks'
$Repo = 'Hellsparks/Foreman'

function Deny([string]$why) {
    [Console]::Error.WriteLine("foreman-local-win runner refused this job: $why")
    exit 1
}

if ($env:GITHUB_REPOSITORY -ne $Repo) { Deny "repository is $($env:GITHUB_REPOSITORY)" }
if ($env:GITHUB_ACTOR -ne $Owner) { Deny "actor is $($env:GITHUB_ACTOR)" }
$trigger = if ($env:GITHUB_TRIGGERING_ACTOR) { $env:GITHUB_TRIGGERING_ACTOR } else { $env:GITHUB_ACTOR }
if ($trigger -ne $Owner) { Deny "triggering actor is $trigger" }

switch ($env:GITHUB_EVENT_NAME) {
    'push' { }
    'workflow_dispatch' { }
    'pull_request' {
        $payload = Get-Content -Raw -LiteralPath $env:GITHUB_EVENT_PATH | ConvertFrom-Json
        $head = $payload.pull_request.head.repo.full_name
        if ($head -ne $Repo) { Deny "pull request comes from $head" }
    }
    default { Deny "event $($env:GITHUB_EVENT_NAME) is not allowed here" }
}

Write-Output "foreman-local-win runner: $($env:GITHUB_EVENT_NAME) by $($env:GITHUB_ACTOR) on $($env:GITHUB_REF), allowed"
exit 0
