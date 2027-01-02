# Reviewing code

[Diffs](#read-a-diff) · [Call paths](#trace-a-call) · [Markdown](#review-markdown) · [Zen mode](#zen-mode) · [GitHub](#review-a-pull-request)

## Open a project

Choose **Project → Open project** (Ctrl/Cmd+O) to browse folders, filter by name or enter a path with the pencil button. Select a repository and click **Open project**. Double-click a repository to browse inside it.

Choose **Git** to review local commits without signing in. Click a commit and Shift-click another to compare them. Ctrl/Cmd-click toggles a comparison endpoint.

The Project menu also lists recent checkouts, **Reload project** (Ctrl/Cmd+R), **Go to file** (Ctrl/Cmd+P), **Command palette** (Ctrl/Cmd+Shift+P) and **Settings** (Ctrl/Cmd+,). Recent paths stay in local settings. Use the monitor, sun or moon button in the upper right to choose **Match system**, **Light** or **Dark**.

Press F10 to open **Project**. **Edit** offers clipboard actions, **Find in file** (Ctrl/Cmd+F outside Zen), **Search in project** (Ctrl/Cmd+Shift+F) and next/previous match (F3/Shift+F3). Select all (Ctrl/Cmd+A) targets the focused text field or code pane. Source files remain read-only.

In **View**, use Alt+1 for unified and Alt+2 for split diffs. Toggle word wrap with Alt+W, the sidebar with Alt+S and the tool panels with Alt+C. These shortcuts leave focused text inputs alone. Opening project search restores the sidebar. Alt+Z toggles Zen mode. F toggles fullscreen independently. In Zen, **Edit → Comment** (C) and **Edit → Ask AI** (A) use the current hunk, line or selected range.

## Read a diff

Opening a changed file loads the full source at the Before and After revisions. **Unified** shows the complete After file with additions in green and deletion markers.

Click a marker such as `-5` to see deleted lines. Drag the grip on the left edge to move the popup up or down. Release it to snap to the nearest line. Drag the top or bottom edge to resize it. Set the opening height in **Settings → Code → Deleted lines popup height** (1–100 lines, default 13). Short deletions fit their contents. Reopening restores the original position and configured height.

**Split** shows both versions. Ctrl/Cmd-click or middle-click a file to open it in a new tab. Back and Forward revisit files within a PR, commit or range.

Click a symbol to inspect it in the **Inspection panel**. Hover over a symbol for 350 ms to choose **Call path to here**, **References**, or **Definition**. Hold Ctrl or Cmd to skip the wait. Change **Settings → Code → Symbol hover delay (ms)** or set it to 0 for immediate actions. **Definition** jumps to the symbol when there’s a single target. Right-click a variable to keep its uses highlighted. The After side supports cross-file navigation once its syntax index is ready. The Before side supports inspection within the open file.

- **Back and forward.** Each tab keeps its own history. The arrows sit beside the file path. Use Alt+Left or Alt+Right to navigate, or right-click an arrow to jump to a specific view. Drag a tab to rearrange it. Release outside the strip to cancel.
- **Highlight a name.** Hover lights one binding. Pin a color and it stays on that symbol while you scroll.
- **Minimap.** On a long file the change is a small mark. Click it to jump there.

The viewer title shows the file type and, for files in the current comparison, the change status and available line counts. When space is tight, the title stays on one line. Hover the filename for the full path and change details. Hover the status to see its meaning and the previous path for a rename. The two icons beside the theme control toggle **Zen mode** and **Fullscreen** independently. In fullscreen, both icons move to the bottom-right corner of the document, just left of the minimap when visible. To leave fullscreen, click the rightmost icon, click the temporary hint or press **F**.

## Trace a call

Symbol inspection runs locally without calling a language model. Syntax-only call paths and definitions rely on identifier matches. Choose **Inspect** on the tool rail. Use **Call paths** and **References** to revisit inspections. The blue underline follows the visible tab.

- **Call path to here.** The Call paths tab maps callers by file. Green marks the target. Caller files and their outgoing lines shift from cyan through blue to muted lavender with distance. Hop labels count the fewest calls from each file to the target. Choose **Layered** or **Radial**, change **Layers** from the default of six to as many as 20, or use **+N** and **−** to expand and fold individual branches. The map stops at 96 links and limits callers per function. Analysis can miss indirect calls and dynamic dispatch. Scroll to zoom and drag to pan.
- **Follow a route.** Hover a call to preview it or click to pin it. An amber pulse follows the numbered calls in order. Other routes through the selected call stay highlighted. **Route** cycles through available paths. A **+** after the count indicates a limited search. Use **←** and **→** to step between calls, double-click a line to zoom to its other end, or press **Esc** to clear the route. In the bottom strip, click a function to open its definition or an arrow to cycle through call sites. Right-click a function to make it the target, focus it on the map, or open its definition.
- **Jump to the call.** Click a highlighted line of code to open the call site. Clicking a curve pins the route.

## Review Markdown

Markdown opens in **Preview** (Alt+3), including read-only files. In a diff, deleted words are struck through and additions are underlined. A margin bar marks an edited paragraph. Changes to structure, formatting and code retain separate before and after blocks.

**Source + Preview** (Alt+4) pairs numbered Markdown source with rendered revisions. Hover either pane to outline matching blocks, including unchanged context. **Unified** (Alt+1) and **Split** (Alt+2) show the source diff.

In Zen at file or hunk level, press **Tab** to cycle through Preview → Source + Preview → Split → Unified or **Shift+Tab** to go back. In **Settings → Markdown views**, reorder the views to change the cycle and choose which view opens first. Read-only files have a separate Preview or Source preference.

At hunk level, **J** and **K** move between changes, including in fullscreen. On wide screens, Preview shows line numbers in the left margin and the change number on the right. Opening Find, navigating to a source line or starting a comment returns to source.

## Zen mode

Press **Alt+Z** to toggle Zen mode. In Zen, Tab switches between PRs and the selected PR’s commits. J/K move through either list. In commits, press V to anchor a range, move to the other endpoint, then press L to open the comparison. In a diff, J/K move between highlighted hunks, Tab switches layouts and H returns to the list.

In Zen, press **C** on a hunk for **Review comment** or **A** for **Ask AI**. Both select all changed lines on the active side and focus the editor when available. After submitting or dismissing the editor, press **J** or **K** to move directly to the next or previous hunk. Review comments still require a writable PR diff. For an addition or deletion, Zen switches to the side with the change if needed.

At hunk level, **Tab** and **Shift+Tab** cycle through Unified, Split right and Split left. Press **L** on a hunk to enter lines. The rounded hunk outline becomes a horizontal band with a solid leading edge. Press **V** and extend a line selection with **J/K**. **L** on a visual line selection opens its actions.

Press **Tab** or **Shift+Tab** to switch between lines and free-form navigation. In free-form mode the block marks one character. **H/L** move left and right, **J/K** move between source lines and remember the column, **W/B** move by word, and **0/$** jump to the first or last character. **V** toggles a selection that includes both endpoints. **Esc** clears it, then returns to lines. Switching to lines with **Tab** expands a partial selection to whole lines.

Press **C** to comment or **A** to ask AI at the cursor or on a selection. Ask AI quotes the selected characters and includes surrounding lines. GitHub attaches comments to the enclosing lines. After submission the cursor stays at the moving end in the same mode. You can keep navigating and composing while a comment sends.

In Zen with word wrap off, press **←** or **→** to scroll eight columns without moving the cursor or selection. Vim’s **zh** and **zl** scroll one column left or right. **zH** and **zL** scroll half a pane. In split diffs only the focused pane moves. Bare **h** and **l** keep their navigation actions.

Zen navigation keys hide the symbol toolbar while the mouse stays still. Move the pointer or click to use it again.

## Review a pull request

**PRs** opens by default. Choose **Connect GitHub** in **PRs** and follow the [GitHub App sign-in steps](github.md). If the repository is missing, choose **Manage repository selection**. Reviewable checks the GitHub.com remote (preferring `origin`) against the connected repositories and lists up to 100 open PRs. Select **Git** for local review without signing in.

Select a PR or expand its commits, then choose a changed file. Before fetching content from an untrusted PR author, the PR access prompt asks whether to review once or trust the author for this repository. Revoke access in **Settings → Trusted PR authors**. This choice leaves local project trust unchanged.

While a PR tab is active, **Git** shows the PR commits and changed files. Choose a commit or range to review its changes, or click the branch comparison to return to the whole PR. **Files**, **Search**, and Ctrl/Cmd+P use the selected commit, the range’s head, or the PR head. The sidebar shows the PR number and revision. Choose **Working tree** to return to local files. No checkout is performed.

Reviewable fetches missing PR and base objects through the matching Git remote. Git access must work independently of the GitHub App sign-in. Changed files, diffs, search and navigation read the pinned local Git objects. Review once uses a temporary bare repository. Trusted reviews reuse your repository’s object store and syntax cache. The snapshot skips symlinks, submodules, common build directories and files larger than 1 MB. Search and indexing use text files. If the tree is incomplete or exceeds 20,000 eligible files or 64 MiB, the sidebar reports the limit and keeps local results out of the review.

Reopening a PR shows its cached content while Reviewable checks GitHub for updates. Reviewable preloads nearby diffs and syntax colors and keeps recent files and commit comparisons in memory.

Under **Settings → Pull requests → Page width**, **Auto** centers Overview, Commits and Review and uses 75% of the pane with a target of 1,080–1,440 points. Choose **Custom** to drag or type a maximum of 720–2,560 points, or **Full width** to use all available space. Narrow panes always fit the window. Diffs always use the full pane. Use **Prev hunk** and **Next hunk** to cross file boundaries in either PRs or Git.

### Comment and submit a review

In the full diff of a GitHub PR, click or drag line numbers to review a line or range. Select the line link to highlight the range. Click **Reply** beneath a thread to open its editor. The caret collapses the conversation. **Resolve** and **Reopen** update the thread on GitHub when you have permission. **Comment now** and **Reply now** publish immediately on GitHub. Press **Ctrl+Enter** (**Cmd+Enter** on macOS) in the editor to do the same. If you have a pending GitHub review, submit it before posting a comment or reply directly. On open PRs, **Add to review** or **Shift+Enter** sends the comment to your private pending GitHub review. The trash icon asks for confirmation if the draft contains text.

For lines outside the GitHub diff, Reviewable posts a file comment with the selected code and a link to those lines. It displays that thread inline on the matching revision. Turn this off in **Settings → Pull requests** to require an in-diff selection. [How range correction and file comments work](github.md#comments-outside-the-github-diff).

The badge beside the PR state summarizes submitted reviews. Hover over a dot beside **Review** to see who reviewed the PR and their decision. Open **Review** for the full list of loaded reviewers and your pending comments and replies.

The PR list shows your pending comment count. Select it to open **Review**. Choose **Comment**, **Approve**, or **Request changes**, add a summary if required, then choose **Submit review** to publish. If GitHub declines a submission, the text stays available to edit and retry.

The diff loads up to 100 threads with up to 100 comments each and displays current line threads. Reviewable fetches every page of pending comments, including outdated ones. Unsent text stays in memory. After a PR merges or closes, you can still comment, reply, edit, delete, and resolve or reopen threads in the full diff when GitHub permits it. Individual commit comparisons and local files remain read-only for line reviews.

### Merge and clean up branches

**Comment on GitHub** posts to the PR. Use the arrow beside **Merge pull request** to choose among the repository’s allowed merge methods. Reviewable asks for confirmation and checks the reviewed head SHA. Select **Delete source branch after merge** to request cleanup as part of that confirmation. After merging, the review stays open and the PR disappears from the open list. **Delete branch** asks for confirmation before removing the source branch on GitHub. It is available for unchanged branches in the same repository when you have write access, excluding the base branch, default branch and branches with open PRs.

Under **Settings → Pull requests**, you can check the cleanup box by default and separately opt into deleting the matching local branch. Both settings start off. Local cleanup requires a confirmed remote deletion, a merged PR, and an unchanged local branch that is not checked out in any worktree.
