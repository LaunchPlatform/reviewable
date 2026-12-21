---
name: pr-adversarial-review
description: >-
  Use when the user asks to implement a change and open a pull request, or to
  put a PR through an adversarial subagent review before human review. Skip
  review-only requests that do not authorize changes.
---

# Prepare a pull request for human review

## 1. Publish the requested change

Read the applicable AGENTS.md files. Identify the user's acceptance criteria
and the intended base branch. Preserve unrelated work. Implement the request
on a topic branch and run the relevant checks. Stage only the intended files
and inspect `git diff --cached`. Commit, then inspect `git diff <base>...HEAD`
for the complete PR scope before pushing.

Open a draft PR with the change summary and actual check results. Reuse the
matching PR if one exists, preserving its status unless the user requests a
change. Confirm the URL, base and head commits. If publication fails, stop
and report the blocker.

## 2. Challenge the published diff

Only after confirming the PR exists, start a separate reviewer subagent.
Give it the original request, repository instructions, PR URL and commit IDs.
Use a prompt like this:

> Review the merge-base-to-head diff independently and read the surrounding
> code. Try to disprove each acceptance criterion. Look for concrete regressions,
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

If blockers remain, explain them and leave the PR status unchanged. Otherwise,
after the briefing, mark a newly opened PR ready unless the user wants a draft.
Leave merging and reviewer requests to the user unless asked.
