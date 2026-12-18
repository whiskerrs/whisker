# Reviewing pull requests

How maintainers, and the AI agents working for them, review and merge pull
requests. Contributors: the short version is in
[`../CONTRIBUTING.md`](../CONTRIBUTING.md).

## Order

1. **Scope.** Does the change belong in Whisker ("What Whisker accepts" in
   CONTRIBUTING)? Check every new or changed public item against those points
   before reading the implementation. A feature without an agreed issue gets a
   comment pointing at the issue process, not a code review.
2. **Approach.** Is the problem real, and does the change fix its cause rather
   than guard against a symptom? Would a smaller change do?
3. **Findings.** Concrete defects, each with the input or state that triggers
   it and what goes wrong. Leave out preferences the codebase doesn't already
   follow.
4. **Validation.** What you ran, on which platforms, and what you could not
   check.

## Tiers

| Tier | What qualifies | Who approves |
| --- | --- | --- |
| Low risk | Docs, tests, CI, chore; bug fixes and performance changes that add or change no public API and no dependency, under ~300 changed lines | The reviewing agent approves and adds the PR to the merge queue, then reports to the maintainer |
| Maintainer | Everything else: public API, features, new modules or dependencies, larger changes, anything the reviewer is unsure about | The agent drafts the review; the maintainer decides and posts |

Requesting changes always goes through the maintainer.

## Review body

Keep it short. A maintainer and the author should both be able to act on it
without rereading the diff.

```
<One line: what the change does and the verdict.>

Reviewed head: <short SHA>

- Scope: <fits / why not; public API and dependency changes>.
- <Finding or confirmation, one per bullet.>

What ran: <commands and platforms>; <what was not checked>.
```

For a plain approval with nothing to add, `LGTM, thanks.` is enough.

## Checks before approving or merging

- The PR's head is the commit you reviewed. Approve with that `commit_id`,
  and enqueue with `expectedHeadOid` set to it.
- The required checks pass on that head.
- On a re-review, read only the diff since the last reviewed head, and check
  each earlier point.

## Merging

`main` uses the merge queue (squash), so a PR behind `main` does not need
updating first. Enqueue from the PR page ("Merge when ready"), or with the
`enqueuePullRequest` GraphQL mutation. `gh pr merge` fails here because the
repository doesn't allow auto-merge. The queue reruns CI on the combined
commit and removes the PR if a required check fails.

Maintainers may fix small issues themselves: push to the contributor's branch
(fast-forward only, never force), or merge `main` into it to resolve
conflicts.
