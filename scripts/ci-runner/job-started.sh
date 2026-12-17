#!/usr/bin/env bash
# Runs before every job on the foreman-local self-hosted runner (ACTIONS_RUNNER_HOOK_JOB_STARTED).
# The installed copy lives in the runner folder, not in the checkout, so a pull request
# can't change it. A job that isn't the owner's own run fails here, before any of its
# steps or its checkout run. This is the gate that holds even if a pull request edits
# a workflow to ask for this runner; ci.yml's routing is only the polite half.
set -euo pipefail

OWNER="Hellsparks"
REPO="Hellsparks/Foreman"

deny() {
  echo "foreman-local runner refused this job: $*" >&2
  exit 1
}

[[ "${GITHUB_REPOSITORY:-}" == "$REPO" ]] || deny "repository is ${GITHUB_REPOSITORY:-unset}"
[[ "${GITHUB_ACTOR:-}" == "$OWNER" ]] || deny "actor is ${GITHUB_ACTOR:-unset}"
[[ "${GITHUB_TRIGGERING_ACTOR:-${GITHUB_ACTOR:-}}" == "$OWNER" ]] ||
  deny "triggering actor is ${GITHUB_TRIGGERING_ACTOR:-unset}"

case "${GITHUB_EVENT_NAME:-}" in
  push | workflow_dispatch) ;;
  pull_request)
    head_repo=$(jq -r '.pull_request.head.repo.full_name // ""' "${GITHUB_EVENT_PATH:?}")
    [[ "$head_repo" == "$REPO" ]] || deny "pull request comes from ${head_repo:-a deleted fork}"
    ;;
  *) deny "event ${GITHUB_EVENT_NAME:-unset} is not allowed here" ;;
esac

echo "foreman-local runner: ${GITHUB_EVENT_NAME} by ${GITHUB_ACTOR} on ${GITHUB_REF:-?}, allowed"
