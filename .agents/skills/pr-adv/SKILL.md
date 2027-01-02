---
name: pr-adv
description: >-
  Use when the user asks to implement a change and open a pull request, or to
  put a PR through an adversarial subagent review before human review. Skip
  review-only requests that do not authorize changes.
---

# Prepare a pull request for human review

## 1. Publish the requested change

Read the applicable AGENTS.md files. Identify the user's acceptance criteria
and the intended base branch. Preserve unrelated work.
Set the chat session title to a few plain words that capture the user's goal,
such as `Fix GitHub sign-in`.

First look for distinct features or logical changes that can be understood,
tested and merged in any order. Prefer separate PRs targeting the same base
over a stack for these independent changes. Apply the workflow below to each
PR and link all of them in the briefing.

Default to one PR per cohesive change. Size alone never justifies a split.
If splitting would send reviewers back and forth to reconstruct the context,
keep the change together. For a large single PR, include a short reading guide
in the description.

Consider GitHub's stacked PRs only when a large change is hard to review as a
whole and breaks naturally into steps that depend on one another. Keep each
step with its tests and explain its dependencies in the PR description. Ask
the reviewer to check each step and the combined change. List stacked PRs in
dependency order in the briefing.

If the request changes the UI, capture the affected views before editing.
Save screenshots outside the Git worktree.

Implement each PR on its own topic branch and run the relevant checks.
Stage only the intended files and inspect `git diff --cached`.
Commit, then inspect `git diff <base>...HEAD`
for the complete PR scope before pushing.

Open every new PR as a draft (`gh pr create --draft` or `draft: true`),
including each PR in a stack. If a matching PR exists, reuse it. Preserve
an already-ready PR's status unless the user requests a change.

Include the change summary and actual check results. Confirm the URL, base
and head commits, and draft status. If draft creation is unavailable or
publication fails, stop and report the blocker. Keep new and reused drafts
in draft through adversarial review, fixes, verification and the user briefing.

### Keep stacked PRs linear

**Always rebase to update a stack. Never merge the target branch or a lower
PR into a topic branch.** Merge commits can block GitHub's automatic rebase
after a lower PR lands, even when the files match. See [GitHub's stack merge
requirements](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/merging-stacked-pull-requests#merge-requirements).

Start each dependent branch at its parent's tip. Before rewriting a stack,
explicitly fetch the target and every published branch. Reconcile any
unexpected changes with local work first. Record each verified remote
SHA for the push and save the old parent tips for the rebase.

When the target advances or a lower PR changes, rebase from the bottom up.
Rebase the lowest open PR onto the stack target, then replay only each
affected child's commits with `git rebase --onto <new-parent> <old-parent> <child>`.
Resolve conflicts during the rebase. Never use a merge to bypass them.

Before publishing or updating a stack, check every open PR against its
intended base, starting with the latest target for the bottom PR.
Require `git merge-base --is-ancestor <base> <head>` to succeed and
`git rev-list --merges <base>..<head>` to return no commits. If either
check fails, repair the history and check again. Inspect each diff and
push rewritten branches with `--force-with-lease=refs/heads/<branch>:<verified-sha>`.
If a lease fails, reconcile the new commits before retrying. Verify the
remote bases and heads after pushing.

### Register dependent PRs as a native GitHub stack

When you choose a stack, register it through the GitHub REST API after
opening the PRs. Chaining base branches alone does not create a GitHub stack.

1. Check each PR's existing membership via GraphQL `PullRequest.stack`.
   Order the PRs from bottom to top. Each successive PR must target the
   preceding PR's head branch.
2. For a new stack, `POST /repos/{owner}/{repo}/stacks` with the ordered
   PR numbers, for example `{"pull_requests":[101,102,103]}`. Reuse an
   existing matching stack. To extend it, send only the new PRs in order
   to `POST /repos/{owner}/{repo}/stacks/{stack_number}/add`.
3. Read back `GET /repos/{owner}/{repo}/stacks/{stack_number}` and verify
   that `pull_requests[].number` matches the full intended order. Include
   the verified stack number in the briefing. If membership conflicts,
   registration fails or verification is incomplete, report the blocker
   and keep new drafts in draft. Never claim a stack based on branches alone.

## 2. Challenge the published diff

Only after confirming the PR exists, start a separate reviewer subagent.
Give it the original request, repository instructions, PR URL and commit IDs.
For multiple PRs, map each acceptance criterion to the PRs responsible for
it. Check that the map covers the full request and share it with the reviewer.
Use a prompt like this:

> Review the merge-base-to-head diff independently and read the surrounding
> code. Try to disprove each acceptance criterion assigned to this PR or, for
> a single PR, the full request. Look for concrete regressions,
> missed edge cases, unsafe assumptions and missing tests. For each finding,
> give severity, file and line, a triggering scenario, impact and a way to
> verify the fix. Report any gaps in coverage and say explicitly if you found
> no issues. Return your report privately. Do not edit files, publish feedback
> or delegate further.

Wait for the report. If the reviewer cannot finish, report the missing
review as a blocker and leave the PR status unchanged.

## 3. Decide and verify

Check each finding against the request and the code. Reproduce failures where
possible. Fix supported, in-scope issues and follow the repository's regression
test rules. Record why you declined or deferred any suggestion.

Rerun affected checks and the required handoff checks. Push fixes to the same
PR, update its description and verify the final remote diff and check status.
If the head changed unexpectedly, reconcile it before proceeding. Have the
reviewer inspect substantial revisions and triage any new findings.

## 4. Brief the user

Before inviting human review, link the PR and summarize:

- What changed and how it meets the request.
- What the reviewer found, including an explicit clean result if applicable.
- What you fixed, how you verified it and what remains open or disputed.
- Which checks passed, failed, are pending or could not run.

For UI changes, attach labeled **Before** and **After** screenshots in the
chat briefing. Capture the final UI after any review fixes using the same
window size, theme and sample data so the difference is clear. If a view
is entirely new, show it and explain how to reach it. If capture fails,
share any available images and explain what prevented the comparison.
Only commit screenshots or publish them on GitHub if explicitly requested.

Alongside the screenshots, give the user one copyable, single-line
Storybook preview command per UI PR. Use the actual PR number in place of
`123` so the launcher fetches the published head. Verify the exact names
with `.\preview-storybook 123 --list`. For the review command, use `--review`
and repeat `--component` and `--story` for each example in review order.
Explain that **Next** and **Previous** step through the list.

```powershell
.\preview-storybook 123 --review --component "PR stack" --story "Open dependencies" --component "Pull requests" --story "Overview and changed files"
```

Run from the checkout root with Python 3.11+ and `psutil` available in
isolated mode (`-I`). If the Windows launcher is missing or outdated, run
`python -I scripts/preview.py --install` first. On Linux or macOS,
use `python3 -I scripts/preview.py --storybook` in place of `.\preview-storybook`
for both listing and review.

After the briefing, mark each draft ready for review (`gh pr ready <url>`)
only when its review and verification are complete and the user can review
the final diff. Confirm the new status. If any blockers remain for that PR,
explain them and keep it in draft. Honor requests to keep a PR in draft.
Leave merging and reviewer requests to the user unless asked.
