#!/usr/bin/env bash
# Usage: rerun-unassigned-jobs.sh <owner/repo> <run id> <head branch>
# Re-runs a failed workflow run when the only jobs that failed never got a runner.
set -euo pipefail

repo=$1 run=$2 branch=$3

# A re-run joins the ref's concurrency group and would cancel a newer run.
workflow=$(gh api "repos/$repo/actions/runs/$run" --jq .workflow_id)
newest=$(gh api -X GET "repos/$repo/actions/workflows/$workflow/runs" \
  -f branch="$branch" -F per_page=1 --jq '.workflow_runs[0].id')
if [ "$newest" != "$run" ]; then
  echo "Run $newest is newer than $run on $branch; not re-running."
  exit 0
fi

failed=$(gh api --paginate "repos/$repo/actions/runs/$run/jobs?per_page=100" \
  --jq '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | .id')
if [ -z "$failed" ]; then
  echo "No job failed."
  exit 0
fi

for job in $failed; do
  # A job cancelled by hand or by a newer push also has no runner; only the annotation differs.
  unassigned=$(gh api "repos/$repo/check-runs/$job/annotations" \
    --jq 'any(.[]; .message | contains("was not acquired by Runner"))')
  if [ "$unassigned" != true ]; then
    echo "Job $job failed for another reason; not re-running."
    exit 0
  fi
done

if [ -n "${DRY_RUN:-}" ]; then
  echo "Would re-run the failed jobs of $run."
  exit 0
fi
gh api -X POST "repos/$repo/actions/runs/$run/rerun-failed-jobs"
echo "Re-running the failed jobs of $run."
