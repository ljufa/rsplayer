#!/usr/bin/env bash
# Wait until a self-hosted runner with all the given labels is online, at most
# WAIT_MINUTES (default 10). Fails when none came online in time, so the job
# that needs it is skipped instead of sitting in the queue for up to 24 hours
# (GitHub's queue limit for self-hosted runners; `timeout-minutes` only counts
# time the job runs).
#
# Usage: wait-for-runner.sh <label>...
# Env:   GH_TOKEN      token that can list the repository's runners
#                      (fine-grained PAT with "Administration: Read-only")
#        REPO          owner/name, e.g. ljufa/rsplayer
#        WAIT_MINUTES  optional, default 10
#
# Without GH_TOKEN the check is skipped with a warning and succeeds, so the
# workflow behaves as it did before the check existed.
set -uo pipefail

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <label>..." >&2
    exit 2
fi
wanted="$*"

if [ -z "${GH_TOKEN:-}" ]; then
    echo "::warning::RUNNERS_READ_TOKEN is not set: not checking for a runner with labels [$wanted]"
    exit 0
fi

# Runner labels match case-insensitively, as in `runs-on`.
labels_json=$(printf '%s\n' "$@" | tr '[:upper:]' '[:lower:]' | jq -R . | jq -cs .)
filter=".runners[]
  | select(.status == \"online\")
  | select([.labels[].name | ascii_downcase] as \$have | $labels_json | all(. as \$l | \$have | index(\$l)))
  | .name"

deadline=$(( $(date +%s) + ${WAIT_MINUTES:-10} * 60 ))
while :; do
    if ! online=$(gh api --paginate "repos/$REPO/actions/runners" --jq "$filter" 2>&1); then
        echo "::warning::Could not list the runners ($online): not checking for a runner with labels [$wanted]"
        exit 0
    fi
    if [ -n "$online" ]; then
        echo "Online runner(s) with labels [$wanted]: $(echo "$online" | paste -sd, -)"
        exit 0
    fi
    if [ "$(date +%s)" -ge "$deadline" ]; then
        break
    fi
    echo "No online runner with labels [$wanted] yet, checking again in 30 s"
    sleep 30
done

echo "::error::No runner with labels [$wanted] came online within ${WAIT_MINUTES:-10} minutes. Its build is skipped, the release goes out without it."
exit 1
