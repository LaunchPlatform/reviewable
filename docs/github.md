# Connect GitHub to Reviewable

Reviewable connects one GitHub.com account on this computer. Local review works offline and requires no account. The connection reads your profile and lists the repositories available to both you and the installed app. The PRs tab uses this same account to read reviews and changes, post comments, and confirm merges and source branch deletions. Local files and Git credentials stay on this computer.

## Sign in and select repositories

1. Choose **Connect GitHub** in PRs, click **GitHub** in the bottom bar, or use Ctrl+Shift+P (Cmd+Shift+P on macOS) and choose **Connect GitHub**.
   This opens **GitHub connection** in your current tab. Use Back and Forward to revisit pages. Ctrl/Cmd-click or middle-click the status button, or press Ctrl/Cmd+Enter in the command panel, to open a new tab.
2. Choose **Continue with GitHub**. Click **Copy code and open GitHub**.
3. On [github.com/login/device](https://github.com/login/device), paste only the code you just requested in Reviewable. Check the account and app name before authorizing. Never enter a code sent by another person.
4. Return to Reviewable. Check the displayed username. Previously accessible repositories appear automatically. Select a username, organization or repository to open it on GitHub. Public profile thumbnails load from avatars.githubusercontent.com without credentials. If an image is unavailable, the account icon remains visible.
5. To add access, choose **Select repositories**. On GitHub select the personal account or organization, **Only select repositories**, then the repositories to share. Click **Install** or **Request**. An organization owner may need to approve the request. For organizations using SAML, establish an active SSO session before authorizing.
6. Return to Reviewable and check the list. Choose **Refresh access** after any later approval. You can leave the page and continue reviewing locally even if no repositories are available.

Switching tabs keeps sign-in active. **Cancel sign-in** stops it, as does leaving or closing the last GitHub page. Going Forward afterward shows the current account state and never replays a code.

Click your username to manage access or disconnect. **Disconnect GitHub** removes credentials on this computer. To revoke authorization across devices, visit [Authorized GitHub Apps](https://github.com/settings/apps/authorizations). To change repository selection use [Installed GitHub Apps](https://github.com/settings/installations) or the organization's installation settings. Uninstalling an organization app can affect other users.

Credentials are stored in macOS Keychain, Windows Credential Manager or a Linux Secret Service keyring. If the keyring is unavailable, unlock it and retry or sign in for this session only. Existing inaccessible keyring entries may remain until you unlock the keyring. Tokens normally last eight hours. Reviewable renews them five minutes before expiration and replaces the stored pair together. Expired refresh tokens or revoked authorization require signing in again.

## Configure the GitHub App

The desktop build defaults to [Reviewable Desktop](https://github.com/apps/reviewable-desktop), client ID `Iv23lij7TgUth01kCtr0`. An app manager should verify the settings below. A separate registration is useful for development.

1. Open [LaunchPlatform's GitHub Apps settings](https://github.com/organizations/LaunchPlatform/settings/apps). Edit **Reviewable Desktop**. For a separate development app, click **New GitHub App** and choose a unique name such as **Reviewable Desktop Dev**.
2. Set the homepage to `https://github.com/LaunchPlatform/reviewable`. Describe the app as a desktop code review tool.
3. Under user authorization, enable **Device Flow** and keep user token expiration enabled. Leave **Request user authorization (OAuth) during installation** unchecked. Leave callback and setup URLs empty and redirect on update disabled.
4. Disable **Active** under Webhook. No webhook endpoint, event subscriptions, private key, or client secret are needed.
5. Under repository permissions keep the mandatory **Metadata** permission at **Read-only**. Enable **Pull requests** and **Contents** at **Read and write**, plus **Checks** and **Commit statuses** at **Read-only**. Leave other permissions at **No access**.
6. For the public app select **Any account** under installation availability. Save changes or click **Create GitHub App**. Marketplace publication is optional.
7. For a development build, copy the public **Client ID** (different from App ID) and slug from the app page URL. Set both at build time. Each client ID has its own keyring entry.

```sh
REVIEWABLE_GITHUB_CLIENT_ID='<development-client-id>' \
REVIEWABLE_GITHUB_APP_SLUG='<development-slug>' \
cargo run --locked --bin reviewable
```

GitHub's [device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app#using-the-device-flow-to-generate-a-user-access-token) supports desktop authorization and [refresh](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens) without embedding a client secret. The app uses GitHub's user access token, checks the numeric user ID, and reads `/user/installations` and `/user/installations/{id}/repositories` with pagination. A successful login alone does not grant access to private repositories.

## Live verification

Repeat on Windows, macOS, and Linux with a test account. Start signed out, cancel one code, deny another, then authorize. Select one private test repository and leave a second unselected. Verify only the first appears. Restart and verify the account is restored. Change selection, return to Reviewable and confirm the list updates. Repeat with an organization requiring approval. Disconnect, restart and verify the account stays signed out and the shared installation remains. Test offline local review and a locked keyring separately.

## Pull request permissions

Existing installations must approve increased permissions. Reading PRs and individual commits requires **Pull requests** and **Contents** read access. The overview uses **Checks** and **Commit statuses** to display results. Posting comments, replies and reviews requires **Pull requests** write access. Confirmed merges and branch deletions require **Contents** write access and remain subject to the user's permissions and repository rules. Reviewable rechecks the target branch, draft status and head SHA before requesting a merge. It submits the reviewed head SHA so GitHub can reject a merge if the branch has advanced. See [GitHub App permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps).

Inline comments and replies expand to fit their contents and scroll with the diff. Click **Reply** to open the reply editor. Collapse a thread to hide the conversation. Saved comments render Markdown, including links, code blocks, task lists and tables. Inline reviews show image descriptions without downloading images. The editor shows Markdown source and scrolls independently while you type.

### Change a pull request’s status

On **Overview**, expand the checks summary in the merge status card to see individual results. Failed checks appear first. Select a linked result to open the CI job or GitHub check summary in your browser. Results without a web link appear as plain text.

On the same card, authors and users with write access can choose **Convert to draft** or **Ready for review**. To close without merging, choose **Close PR**, check the number, and confirm. The tab stays open so you can choose **Reopen pull request** if GitHub allows it. These actions require **Pull requests** write access for the GitHub App.

You can keep browsing the PR list or open another PR while a status change runs. As with merging, you can cancel during the initial check. Once submission begins, the PR row shows progress until GitHub replies.

To copy the URL, right-click **View on GitHub** and choose **Copy PR link**.

### After a PR merges or closes

The open PR list omits merged and closed PRs. In a tab that still has the full PR diff, you can use **Comment now** and **Reply now**, edit or delete comments, and resolve or reopen threads when GitHub allows it. If the PR changes while you work, reload it before retrying. You can still edit or delete existing pending comments in **Review**.

**Add to review** and **Submit review** require an open PR. Shift+Enter in a new comment or reply never publishes it directly.

### Submitting a review

In Split, **Before** uses the left file’s line numbers and **After** uses the right file’s. Unified shows After with deleted lines from Before in a popup. A selection covering both deleted and unchanged lines stays on the Before side. Reviewable translates a selection entirely within one unchanged patch segment to its corresponding After lines. After a failed line comment, you can select a new range in the same file without losing your text. Replies use the existing thread.

The badge beside the PR state shows the approval count or **Changes requested** when any reviewer requests changes. An approval count alone does not guarantee the PR can merge. The **Review** tab shows up to three dots and a **+N** count for additional reviewers. Green means approved, amber means changes requested, blue means commented, and gray marks a dismissed review. PRs with no reviews show no dots. Hover over a reviewer’s dot for their name and decision. Open **Review** to see each reviewer’s latest decision. **Review details** appears to the right of the review form on wide pages and above it on narrow pages.

**Add to review** and Shift+Enter create or extend your pending GitHub review using [GitHub GraphQL mutations](https://docs.github.com/en/graphql/reference/mutations#addpullrequestreview). You can reopen it on GitHub. Select the pending count in the PR list to open the **Review** tab. It lists all pending comments, including replies and outdated comments. **Changed files** shows the comment count for each file in the PR diff. Select a comment location in **Review** to expand its thread in the diff. File-level comments open the file. Outdated pending comments stay visible without a jump link. Counts include pending comments on current files and submitted comments from the first 100 review threads, up to 100 comments per thread. **Submit review** publishes them with your verdict. Before submitting, Reviewable checks the current revisions, pending GitHub review ID, saved summary, comment IDs and text. **Request changes** requires a summary. On your own PR, GitHub only allows **Comment**. You can submit pending comments without adding a summary.

By default, Reviewable adds “Reviewed with [Reviewable](https://github.com/LaunchPlatform/reviewable)” below your summary when you submit a review. Clear the checkbox at the bottom of the summary field to omit the footer for this review. Change the default in **Settings → Pull requests**. The footer never counts toward a required summary.

Hover over an inline comment or reply to reveal its available edit and delete actions, even while drafting a reply. Use the pencil icon on a review comment or reply in the diff or pending list to edit its Markdown in place. Choose **Save changes** or press Shift+Enter to update the comment on GitHub. Choose **Cancel** or press Escape to discard your changes. The pencil appears when GitHub allows editing. Reviewable checks the original text and publication state before saving. Pending comments stay pending. The **edited** mark appears when GitHub reports an edit time.

Use the trash icon on an inline comment or reply, or in the pending list, to delete that comment from GitHub. The icon appears when GitHub grants delete permission. Confirming the deletion rechecks the comment text, publication state and permissions before sending the request. Reviewable then reloads the PR and pending count.

**Comment now** and **Reply now** use the [review comments REST API](https://docs.github.com/en/rest/pulls/comments#create-a-review-comment-for-a-pull-request) immediately. Press **Ctrl+Enter** (**Cmd+Enter** on macOS) in a new comment or reply to publish it immediately. Enter alone inserts a new line. If you have a pending GitHub review, Reviewable stops both direct actions before posting. On an open PR, choose **Add to review** to include the draft or submit the pending GitHub review in **Review** first. On merged or closed PRs, check the pending GitHub review on GitHub and reload the PR. GitHub’s API can reject lines outside the original patch even when the web interface accepts them. GitHub validates diff locations and permissions. A failed submission keeps your input available for retry. If a write succeeds but refresh fails, choose **Reload PR** to fetch the saved changes without resubmitting.

### Comments outside the GitHub diff

You can read and draft while GitHub comment ranges load. Sending a new line comment waits for validation. Existing thread replies use their thread IDs. If validation fails, choose **Retry ranges** in the composer or reopen the PR if the revisions changed. Validated ranges stay in memory with the matching repository, PR, base and head.

Reviewable shows the whole file. GitHub’s API accepts a narrower set of lines. For a new comment, Reviewable checks the selected side against the patch returned by GitHub for the PR. A range within one hunk uses a native line thread, including unchanged context in that hunk. Replies always use their existing thread.

**Settings → Pull requests → Use file comments for lines outside the GitHub diff** is on by default. If the selection extends outside one hunk, spans multiple hunks, or GitHub omits the patch, the composer tells you it will post a file comment. The comment includes your text, a GitHub permalink, the selected source as a code block and a short note linking to [Reviewable](https://github.com/LaunchPlatform/reviewable) and [issue #140](https://github.com/LaunchPlatform/reviewable/issues/140). Before lines link to the merge base and use the old path for renamed files. After lines link to the PR head. If the complete quote is unavailable or too long, narrow the selection and retry.

- **Comment now** sends REST `subject_type: "file"` without line coordinates.
- **Add to review** uses GraphQL `addPullRequestReviewThread` with `subjectType: FILE`. The initial draft thread input lacks that field, so Reviewable creates a pending GitHub review first if needed. If attaching the thread fails, retrying checks GitHub again and reuses the pending GitHub review.
- On reload, Reviewable checks the recorded range against the quoted code. After a push or rebase, it places the discussion inline only if the complete quote has a unique, exact match on the same side of the comparison. If it cannot safely restore the range, the discussion appears above the code with an **Outdated** label and the original context. Native GitHub file discussions and comments with the old `reviewable-range-v1` marker also appear above the code. Reviewable restores line placement only from verified `reviewable-range-v2` markers. Turning the setting off does not change existing comments.

With the setting off, **Use L3–6** is an example of the correction offered when exactly one hunk overlaps the selection. It updates the highlighted lines and draft together, keeps your text and waits for you to submit. If there is no unambiguous correction, select a range within one hunk. Reviewable blocks submission until the range is valid.

#### What we reproduced

On [PR #122](https://github.com/LaunchPlatform/reviewable/pull/122) at `8b97399`, the first hunk of `docs/github.md` ended at current line 6. Both REST direct comments and GraphQL pending comments accepted L3–6 and rejected L3–7. REST returned HTTP 422 with `pull_request_review_thread.line could not be resolved`. The [GitHub web interface](https://github.blog/changelog/2025-09-25-pull-request-files-changed-public-preview-now-supports-commenting-on-unchanged-lines/) accepted the longer range and marked it outdated. With a pending GitHub review, both direct requests failed with a separate pending-review conflict. [Issue #140](https://github.com/LaunchPlatform/reviewable/issues/140) collects related reports and tracks when to retire the workaround.

### Merge and cleanup

The merge menu lists the methods enabled by the repository (merge commit, squash, or rebase). For a stacked PR, the Overview shows the stack with the base branch at the bottom. The double ring marks the current PR. The solid line connects the PRs included in the merge to the base branch. PRs above the current one stay open and have a dashed line. Select a PR number to review it. The confirmation shows the affected PRs, final target branch, method and any requested cleanup. Reviewable rechecks the stack before submission. If GitHub returns an incomplete stack or the stack changed, reload the PR and review the new list.

Reviewable uses [GitHub’s asynchronous merge API](https://docs.github.com/rest/pulls/pulls#merge-a-pull-request-asynchronously). When a merge queue is enabled, confirm **Add to merge queue** and reload the PR later to check whether it merged. If Reviewable loses the result, check GitHub before retrying. Queued or unverified merges skip automatic branch cleanup.

If a merge is blocked and GitHub reports that you can bypass rules, the confirmation offers **Bypass repository rules**. This starts unchecked each time. Selecting it requests a bypass for the entire merge, including any lower PRs listed in the confirmation. It may skip other checks as well as a required approval. Reviewable rechecks your permission before submission. GitHub decides which rules you can bypass. Reviewable never retries a failed merge with a bypass automatically.

Only the selected PR’s branch is eligible for automatic cleanup. **Delete source branch after merge** applies to this merge in Reviewable. Use **Settings → Pull requests** to select it by default.

After a merge, **Delete branch** also lets you request cleanup manually. Reviewable checks that the source branch belongs to this repository, is neither the base nor the default branch, and has no open PRs using it as a source or target. After confirmation it repeats these checks and asks GitHub to delete the branch only if it still points to the merged head SHA.

The separate local deletion preference applies to both automatic and manual cleanup. Both preferences default to off. Reviewable verifies the merged PR and checks that the exact remote ref is gone, including when GitHub removed the branch automatically at merge time. It only removes a same-named local branch at the reviewed SHA in the matching repository. Reviewable keeps branches checked out in any worktree or configured to track another branch or repository. A cleanup failure leaves the merge in place. If local deletion fails, the bottom status bar explains why. When the PR branch is checked out here, choose **Switch to default branch and retry** to switch to the repository’s local default branch and retry deletion. This requires a clean checkout and an existing local copy of that branch. For a branch held by another worktree, switch branches there and choose **Retry local cleanup** on the PR page. The retry verifies the merged PR and remote removal again without deleting any remote ref. Squash and rebase merges use the original PR head for the local check.

Hover over the date or relative time on the PR description, discussion comments and inline reviews to see the exact time in UTC. Click it to open the original on GitHub. In the full PR comparison, the speech bubble beside a changed file counts line and file comments and replies, including resolved threads and pending comments. Outdated line threads and unsent drafts are excluded. Counts cover the first 100 threads and include all replies in those threads. Reviewable displays up to 100 comments per inline thread.

The list shows up to 100 open PRs and 100 commits per PR. Merging removes the PR from the list and keeps its review page open for branch cleanup. The PR page loads up to 100 entries each for comments, latest reviews, labels and check contexts. If more reviews exist, the badge shows the total review count unless a loaded review requests changes. Choose **View on GitHub** to see all reviews.

Reviewable keeps the active PR and up to six recently viewed PRs in memory. Reopening a PR refreshes its details in the background and reuses the patch when both base and head revisions match. Refreshing the PR list keeps the current rows, search and expanded commits visible while GitHub responds. For a slow refresh, use **×** in the list header to cancel. If the request fails, hover over **Refresh failed** for details and use the refresh button to retry. A successful refresh clears cached reviews and keeps the active comparison open when its author and revisions still match.

## Markdown file previews

Choose **Preview** to read rendered Markdown or **Source + Preview** to keep the source diff alongside it. Hover over the circle at the top right of a Markdown diff preview or focus it with Tab to reveal the version choices. **Diff** highlights changes by default. **Before** shows the original document and **After** shows the revised document. The source diff stays visible in **Source + Preview**. In the Files view, choose **Source** to return.

Relative image paths start in the document directory. A leading slash starts at the repository root. Local files use images in the checkout and local diffs use Git objects from the displayed revision. GitHub previews resolve relative paths at the selected commit. Private images may be unavailable because downloads never use GitHub credentials. Markdown images and HTML `<img>` tags follow the same permission rules.

Hover over a code block to copy its source. Fenced code uses the source viewer’s syntax colors when the language is recognized. Hover over a Mermaid diagram to see the source and copy buttons. You can also reach these controls with Tab.

**Settings → Markdown resources** lists the HTTPS sites allowed to load images automatically across projects, including PR descriptions and discussions. The defaults cover GitHub media and the GitHub attachment path. Add or remove individual sites here. The `markdown_resources` array in `user-settings.json` accepts exact HTTPS origins such as `https://images.example.org`. An empty list disables automatic loading except for separately authorized PRs.

A warning lists blocked sites before the preview contacts them. **Allow once** applies to the listed images until you switch versions or close the document. **Add to allowlist** saves the selected site across projects. **Open settings** lets you review or revoke access. Each preview considers the first 12 supported images and uses the same download limits as PRs.

## PR Markdown and images

Descriptions and discussion comments support tables, task lists and strikethrough. Large tables fall back to plain text. Raw HTML stays inactive.

Reviewable can fetch PNG, JPEG, WebP and animated GIF images over HTTPS from allowed sites. Other image hosts can see your IP address and when you read the PR. Reviewable lists them before connecting. **Allow for this PR** lasts until you leave the review. **Always allow** covers all PRs and commenters in that repository. Revoke it in **Settings → External PR images**. Author trust is separate.

The viewer considers the first 12 supported image URLs across the description and comments. Downloads use a separate client without GitHub credentials. Redirects require both sites to be allowlisted. Nonstandard ports, private addresses and IPv6 are unsupported. Each download is limited to 10 MiB and 4096 pixels per side. GIF decoding has a 24 MiB allocation limit. Playback pauses off screen.

## PR author trust

The navigation sidebar loads titles, authors and commit summaries before fetching source files. When you open a PR, commit or range from an untrusted author, the **PR access prompt** asks whether to fetch its content. Granting access does not submit an Approve verdict on GitHub. **Review once** applies while that PR remains active. Remembering an author stores the platform, repository name and ID, and account handle and ID in your local settings. Accounts without a verified GitHub user ID can only be reviewed once. Revoke individual trust decisions in **Settings → Trusted PR authors**.

The author is the person who opened the PR. Other people may have pushed commits. **Review once** keeps navigation syntax-only. If you trust both the local project and the PR author for this repository, Reviewable automatically starts language analysis for the reviewed revision. This also applies to previously saved trust settings. Changing the revision or leaving the PR cancels pending analysis. You can cancel analysis in the status bar without revoking either trust setting.

For Rust, Reviewable writes the reviewed Rust sources, Cargo manifests and lockfiles to a temporary directory and runs rust-analyzer offline. It omits PR toolchain overrides, Cargo configuration and symlinks. Build scripts and procedural macros stay disabled. The directory is removed when the worker finishes. Swift package plugins can execute code, so SourceKit-LSP uses the trusted local checkout only when the provider verifies its sources and build inputs against the reviewed revision. If analysis fails or finds no links, syntax navigation remains available. Hover over the status for details.

## Review context

In the **PRs** sidebar, filter the loaded open pull requests by title, source or target branch, author, or number. A partial name such as `review-timestamps` matches `codex/review-timestamps`. Search ignores case and requires every term to match. A leading `@` searches authors and a leading `#` searches PR numbers. If a branch starts with either character, omit it from your search. For example, search for `145-tool` to find `#145-tool`.

In the status bar, click **PR #118** (or the active PR number) to return to its overview. Click **Worktree** to return to the local session. Back and Forward follow both visits. The short commit ID identifies the revision used for navigation.

GitHub supplies PR metadata, checks, discussions and review actions. Reviewable reads code exclusively from local Git objects. Your Git remote needs its own working SSH or HTTPS authentication. After approval, Reviewable fetches missing objects from the base repository using `refs/pull/<number>/head` and the base branch. This also works for fork PRs. Trusted reviews store fetched tips under `refs/reviewable/pulls/<number>/`. Review once uses a temporary bare repository that can read the local object store. Neither flow checks out a branch or changes your index or working files.

Reviewable verifies the expected commit IDs before displaying a comparison. If a fetch fails, check your Git access and retry. If history is too shallow to identify the merge base, deepen the clone. Once prepared, file navigation works without additional source requests. The Git diff engine compares the PR head to its merge base, a single commit to its first parent, or a comparison head to the range’s merge base. Git supplies the changed files and hunk counts. Binary files and unavailable contents show a notice.

A file visit records its repository, PR, comparison and path. For example, `reviewable://github.com/org/repo/pull/42/files/src/lib.rs` identifies the file within PR #42. Commit and range addresses add `commit/<sha>` or `compare/<base>...<head>` before `files/`. The app keeps up to four full documents per cached review. Public GitHub avatar thumbnails are shared in memory across the account and PR views.


### Navigating review files

The pull request icon and number identify review tabs. A dot marks every tab in the active PR. Hover over a tab for the title, branch, revision and full path.

Files, search results and symbol jumps open the diff whenever the destination changed in the active PR or commit comparison. Unchanged files open read-only at the reviewed revision. Following a link from an unchanged file back to a changed file returns you to the diff.

Right-click a review file or diff tab and choose **Open PR** to see its overview in that tab. **Back** returns to the file. Ctrl-click, Cmd-click or middle-click **Open PR** to open the overview in a new tab. You can also copy the relative path or reviewed commit ID. **Duplicate tab** opens the same view with its own history. **Close other tabs** and **Close tabs to the right** use the tab you right-clicked as their reference point.

### Diagnosing review loading

When the Changed files pane has no cached list to show, it displays the active step and Cancel immediately. The bar animates while the amount of work is unknown. Cancel stops the current load. Retry loading files resumes the same comparison.

Set `REVIEWABLE_CACHE_DIAGNOSTICS=1` before launching Reviewable. Compare the first open with a repeat using the same revisions. The timings use fixed names and omit paths.

- `review-open` measures the whole details or comparison request on its worker. `review-metadata` includes PR details and pending GitHub review data.
- `open-store` covers local repository setup. `check-revisions` checks the pinned commits. `fetch` appears when Git needs history or missing objects. `resolve-base`, `prepare-objects` and `changed-files` measure base selection, scanning for missing blobs and computing the file list.
- On open PRs, `download-ranges` overlaps Git work. The file list and diffs become available as soon as Git finishes. The separate `review-ranges` timer covers the remaining wait and `validate-ranges` checks both revisions. Neither blocks reading.
- A cached comparison can skip the Git and range steps. Opening an individual file has separate timings.

### Diagnosing file switches

Set `REVIEWABLE_CACHE_DIAGNOSTICS=1` before launching Reviewable to log elapsed times for Git reads, fetching, diff generation, parsing, highlighting, indexing and the first text and color frames. The frame measurements end when egui paints the document. Run `cargo test --release --locked --lib rust_highlight_latency -- --ignored --nocapture` for a separate single-side Rust syntax benchmark. Replace `rust_highlight_latency` with `rust_review_first_color` to include local Git reads, diff generation and a headless egui frame. Both probes use synthetic Rust files.

### Reopening trusted comparisons

For trusted reviews, Reviewable caches the file list, rename paths, line statistics and hunk counts under the exact resolved Git base and head IDs. These summaries share the code cache's eviction budget. They contain no source text, credentials, comment ranges or write permissions. **Review once** bypasses this disk cache. Object availability is still checked, and damaged or missing entries fall back to a local Git comparison.

To measure file-list construction separately from fetching, point `REVIEWABLE_BENCH_REPO` at a local repository with at least six commits on the first-parent chain and run `cargo test --release --locked --lib comparison_cache_latency -- --ignored --nocapture`. The probe uses a temporary cache and checks all restored fields against Git.

When a trusted PR has left memory, Reviewable checks the local Git comparison cache while refreshing GitHub details. **Cached files · Refreshing…** identifies a read-only preview pinned to the revisions in the PR list. It can lag behind a push. Matching revisions keep the open document. A changed comparison discards it and looks up the selected path again. A failed refresh closes the preview. This shortcut is unavailable for **Review once**.

In Changed files, resting the pointer over another row for 80 ms gives that file priority over neighboring files for background diff and syntax preparation. This can help when jumping to a distant Rust file. The selected file stays first and the cache still holds at most four documents. Clicking immediately takes the normal foreground path.

### Why the review still requests GitHub patches

Git supplies the file list and source for both panes. The background `ReviewFiles` request supplies hunk boundaries for suggestions and maps unchanged lines on the left to their positions on the right when posting comments. Two edits can produce identical text and identical hunk boundaries but disagree on which repeated line was deleted. That changes where a comment goes. An omitted patch also gives us no mapping. GitHub ultimately decides which comments it accepts.

We compared Reviewable's three-line Git diffs against the GitHub patches using the same parser and range builder for both. Each row counts files. The two difference columns overlap.

| PR | Head | Files | Exact matches | Different hunk bounds | Different context mappings |
| --- | --- | ---: | ---: | ---: | ---: |
| #122 | 4538237 | 62 | 45 | 16 | 17 |
| #139 | cfdb7d0 | 32 | 22 | 8 | 10 |
| #143 | e96ad1b | 4 | 2 | 2 | 2 |
| #146 | 5a77429 | 8 | 5 | 3 | 3 |
| #149 | cae4fe2 | 13 | 10 | 3 | 3 |
| #150 | 5163153 | 5 | 4 | 1 | 1 |
| Total | | 124 | 88 | 33 | 36 |

All paths matched and every file had a patch in this sample. Three files had identical bounds but different context mappings. The results apply to these six snapshots and the current diff implementation. Keep the range request off the file-opening path and use its validated result for comment routing. The probe makes no review submissions.

To repeat with a PR in this checkout, ensure both commits and their history are available locally. The following example uses GitHub CLI and jq. Store fixtures privately since they include patches. Discard the capture if either endpoint moves or the file count differs.

```bash
set -e
dir=$(mktemp -d)
pr=149
endpoint="repos/LaunchPlatform/reviewable/pulls/$pr"
gh api "$endpoint" --jq '[.base.sha,.head.sha]|@tsv' > "$dir/$pr.ids"
gh api --paginate "$endpoint/files?per_page=100" > "$dir/pages"
jq -s 'add' "$dir/pages" > "$dir/$pr.json"
gh api "$endpoint" > "$dir/after"
jq -r '[.base.sha,.head.sha]|@tsv' "$dir/after" > "$dir/check"
cmp "$dir/$pr.ids" "$dir/check"
test "$(jq length "$dir/$pr.json")" = "$(jq .changed_files "$dir/after")"
REVIEWABLE_RANGE_FIXTURES="$dir" cargo test --locked --lib review_range_parity -- --ignored --nocapture
```
