# GitaRus

GitaRus is a lightweight Rust terminal client for reviewing, investigating, and changing a Git repository. Run `gitarus` anywhere inside a working tree to open it. Two questions shape the main views. **Changes** answers “What am I about to commit?” **History** answers “Who changed this, what did they change, and when?”

## Opening a repository

Discover the working tree from the current directory using `git rev-parse --show-toplevel`, including when launched inside a linked worktree. Open Changes with the current branch and repository name visible. An empty repository opens ready for its first commit. A detached HEAD shows the checked-out commit.

When Git finds no repository, show the current folder and offer to create a repository, clone one or quit. Let the user choose the initial branch, optionally override the local author name and email, and optionally add an origin URL. Initialize only after the user selects **Create repository** and confirms with `Enter`. Open Changes with existing files unstaged. Preserve Git errors for inaccessible or broken repositories.

For a clone, collect a source and a destination and suggest a folder name from the source. Resolve links and relative parts, then preview the full destination and the redacted source. Accept only a missing or empty folder. Contact the source after confirmation. Resolve and check the destination again just before running Git, and stop if it changed. Hand the terminal to Git for prompts and restore it on every exit. Open the repository only if its root is the reviewed destination. Leave cleanup to Git and keep the form after a failure.

Draw the interface as soon as the repository is identified. Load status and the first page of history independently. Startup needs only local Git data. Fetching is an explicit action.

## Screen and navigation

Use the rounded panels, focused borders, restrained colors, and compact labels of [appi-dashboard](https://github.com/suomiton/appi-dashboard). Take split panes and a persistent status line from Neovim. Use arrow keys throughout. In a wide terminal, keep the list and its preview visible together. In a narrow terminal, give the focused pane the available width.

Below 500 pixels wide, replace the interface, including repository setup, with a prompt to widen the terminal. Use a minimum of 60 columns when the terminal reports no pixel width. Ignore commands and pasted text for the hidden view. Restore the current selection and any open dialog as soon as the window is wide enough.

Use the same padding for every pane, dialog and console panel. Reserve one cell on each side when the terminal is at least 44 columns wide and one row above and below when it is at least 22 rows tall. Resizing an individual pane or changing focus keeps that spacing intact.

```text
 GitaRus   appi-dashboard       Branch main       Remote origin
 [Changes]   History   Branches
╭ Files ─────────────────╮ ╭ Staged · src/config.rs ───────────────────────────╮
│ Staged                 │ │ @@ -8 +8 @@                                       │
│ ▸ M  src/config.rs     │ │ -const TIMEOUT_SECS: u64 = 10;                    │
│                        │ │ +const TIMEOUT_SECS: u64 = 30;                    │
│ Unstaged               │ │                                                   │
│   M  src/config.rs     │ │                                                   │
╰────────────────────────╯ ╰───────────────────────────────────────────────────╯
 Tab views   F1 actions   ↑↓ select   Enter inspect
```

| Key | Behavior |
| --- | --- |
| Tab / Shift + Tab | Open the next or previous top-level view. In the search form, move between fields. |
| ↑ / ↓ | Select a row or menu item. In a patch, scroll lines. |
| → | Expand the selected folder in a branch tree. |
| ← | Collapse the selected folder in a branch tree or move to its parent. |
| Enter / Esc | Activate the selected item or return. In a text field, arrows edit or navigate the text and Esc returns to browsing. |
| F1 | Open or close the Actions popup for the current view. |
| v | Toggle a bordered, full-width Console output panel beneath the current view. It records repository-changing Git commands and their output. Shift + Page Up / Down scrolls its transcript and End resumes live output. |
| s | Review a pull in Changes, search History, or filter Branches by local or remote-qualified name. |
| e in Changes | Open the highlighted file’s working copy in the system editor, then refresh the status and patch. |
| Space / x in Changes | Stage or unstage the highlighted file or all marked files in its section. Use x to toggle marks. |
| Shift / F4 in Changes | Move to the next populated file section. F4 works when the terminal cannot report a standalone modifier. |
| c / p in Changes | Open the commit dialog / push the current branch to its displayed destination. |
| n in Branches | Create and check out a local branch from the selected starting point. |

Moving the highlight updates the preview. Repository actions have context-specific shortcuts and appear in F1. Type to filter the actions without triggering their shortcuts. Keep shortcuts visible alongside matches. Enter runs the highlighted match and does nothing for an empty list. Apply the filter to branch actions that arrive while the palette is open. Closing the palette clears the query. The footer shows controls for the focused pane.

The file finder searches tracked paths, including files with no pending edits. Match characters in order across the repository-relative path. Offer file history, working-copy blame and the configured editor for the selected path. Keep the underlying path independent of its display label and preserve the original selection on cancel.

## Changes and commits

| Selection | Patch shown |
| --- | --- |
| Unstaged file | Index to working copy. For an untracked text file, preview its contents as additions. |
| Staged file | HEAD to index. Before the first commit, show staged contents as additions. |
| File in a past commit | Selected parent to commit. For a root commit, use the empty tree. For a merge, default to the first parent and offer a labeled parent selector. |

A partially staged file appears in both lists. Each row opens its own patch. Show old and new paths for renames and an explicit file-change summary for binary files. Preserve the selected path across refreshes when it still exists.

Offer **Select hunks or lines** with F1 or `h` on a modified text file. Use ↑ and ↓ for hunks, `l` for changed lines, `x` to anchor or clear a contiguous range in the hunk and `h` to return to whole hunks. Highlight the exact changes. Space updates only the index. The `r` confirmation shows what will be lost on disk and, for staged selections, in the index. Esc cancels.

Use complete raw diff bytes, preserve context, tabs, line endings and missing final newlines, and recalculate both sets of hunk coordinates. Recheck the checkout, selected file, side and source versions before applying. Refuse an incomplete patch, unsafe overlap or unsupported file type with an explanation. Keep file actions available outside selection mode. Never expand a failed selection to the whole file.

Before any partial discard, verify that Git’s checkout conversion reproduces the current working file byte for byte. If the check fails, leave the index and working file untouched. Allow unstaging selected edits when the working file has been deleted, preserving the deletion.

Space updates the index for the highlighted file, or for the files marked with x in that section. Two quick presses of x mark the entire section. The r shortcut opens a confirmation listing the paths to revert. Unstaged revert restores tracked files from the index and deletes the reviewed untracked files from disk. Label each deletion explicitly. Staged revert removes staged changes while keeping separate unstaged edits and leaving added files on disk.

Unstaging preserves the working copy. Review staged patches in Changes and press c to write a message. The commit dialog summarizes the staged files, accepts a subject and optional body, and submits on Enter. Esc asks before discarding a nonempty draft. A failed hook or signing step keeps the draft available and shows Git’s error.

**Amend last commit** opens the full message and identifies the commit and staged files. Warn about rewriting published history. Permit a message-only amend, preserve the parents and separate unstaged edits, and keep the draft after failure. Require an existing HEAD and no operation in progress. Recheck the checkout, HEAD and staged snapshot on submission. If a hook updates the index before a failure, refresh the staged summary for review without retargeting the draft. Write new and amended messages as UTF-8.

**Ignore in root .gitignore** previews a literal, root-anchored rule for one highlighted untracked file or directory. Keep the existing bytes and newline convention and separate an unterminated final line. Reject duplicate rules, changed destinations, symlinks and newly tracked selections. Leave the selected files and index intact.

**Stash changes** lists staged and unstaged edits, accepts an optional message, and uses Tab to opt into untracked files. Identify working files Git will replace after staged deletions or renames. Block file and directory obstructions, leave submodule working copies alone and verify Git created a new stash before reporting success.

**View stashes** lists local stash entries. Enter drills into the files and bounded patches for the staged, unstaged and untracked versions. Offer Apply, Pop and Drop through F1 and confirm the selected entry. Verify both the stash reference and the object ID immediately before execution. Check untracked destinations before restoring any edits and request index restoration with `--index`. Apply keeps the stash, Pop removes it only on success and Drop permanently removes it. Show conflicts in Changes when Git leaves unmerged entries.

Offer **Copy file path** on working and historical files, **Copy commit hash** in History and **Copy branch name** in both branch trees. Use the complete underlying value, including remote prefixes. Preserve the selection, checkout and index. Report success or an actionable clipboard error. Refuse lossy conversion.

Display unpushed commits above the files and use the local record of the push destination for the comparison. The p shortcut confirms the checked-out branch and its reviewed push destination. The s shortcut reviews the pull source and strategy, with automatic stashing disabled. Git reports any untracked paths that would be overwritten.

## History and search

Show optional branch and commit-details panels on either side of the graph. Use `b` and `d` to toggle them independently, and `1`, `2`, and `3` to reveal and focus branches, the graph, and details. In narrow terminals, display the focused pane. The History branch panel shares navigation, filtering, and actions with Branches. Press `g` on a branch to select its exact tip in the graph. Load more pages and include other refs as needed. This navigation leaves the checkout untouched.

Draw branch and merge lanes beside commit subjects, with refs, author, and date. Start from the current HEAD and offer an all-branches view. Selecting a commit shows its full hash, parents, message, author, author date, committer, and commit date. Drill into its changed files, then its patch. Returning to the graph restores the selected commit.

History search offers **Commit message** and **Changed lines**, with filters for author, date range, and path. Search the selected history scope, including commits beyond the loaded page. Changed-lines search uses Git’s patch search semantics (`git log -G`). Open a result at the matching file and hunk. For example, searching for `TIMEOUT_SECS` should find the change from 10 to 30 even if the commit message only says “Allow slower requests.” A running search can be cancelled while keeping the graph usable.

### Revision comparisons, file history and blame

In History and either branch tree, mark a full commit ID as the comparison base and select a second endpoint. Label the direction and show Files and patches for a direct two-tree diff, independent of search and merge-parent selection.

Show a tracked file's history from HEAD in Changes or from the selected revision in History. Follow renames and retain both literal paths on rename records. Open each change with its historical path.

Read machine-readable blame incrementally for the working copy in Changes or the selected revision in History. For a deleted historical file, offer the earlier side explicitly. Show line number, author, author date, originating commit and contents. Distinguish uncommitted lines. Enter on a committed line locates the full ID across pages of History. Esc returns to the same line.

Page long results, cancel abandoned reads and ignore stale responses. Preserve the original view, graph scope, search, cursor and preview on return. Leave HEAD, index and working files unchanged.

### File and branch recovery

Offer to restore one file from History. Show the source commit, destination path and a diff of the proposed change against the working copy. Require confirmation before replacing any local edits. Check the destination again before writing and reject stale contents, newly created obstructions and paths through symlinks. Leave the index, checkout and unrelated files unchanged.

Browse the local HEAD reflog to find commits that no longer appear in the graph. Use the full object ID of the selected entry for recovery, since reflog positions can change. Preview the commit and new branch name. Create the branch without switching to it, replacing an existing branch or publishing it.

### Individual commits

Offer these actions through F1 on the History graph, details and search results. Capture the selected commit ID and subject independently of branch lookup. Recheck the object, checkout and operation state before writing.

- **Check out this commit** explains detached HEAD and switches to that commit without moving a branch. Keep checkout of a containing branch’s tip separate. Warn before leaving unreferenced detached commits and recheck reachability at confirmation.
- **Create branch here** validates a local name and switches to a new branch at the selected commit, including from detached HEAD. Leave tracking and publication for later.
- **Cherry-pick onto current branch** and **Revert this commit** show the source and the destination branch and tip. Require a clean, idle checkout of an existing local branch. Reject merges with an explanation about mainline selection and refuse a shallow boundary with missing parents. Protect ignored files during both operations and branch or commit switches.
- Cherry-pick creates a commit with the selected change. Revert stages its inverse, then asks for confirmation of Git’s prepared message. Recheck the staged content and message before committing. Esc at the message leaves the revert pending in Changes. Keep successful commits and preflight failures in History. Clear an empty revert without resetting working files.
- **Reset branch to this commit** moves HEAD and the checked-out local branch to an earlier ancestor after verifying the reviewed tip. Default to Soft, which keeps the index and working files. Mixed resets the index and keeps working files. Hard replaces the index and tracked files. Warn about lost edits and possible deletion of obstructing untracked files, and require a second confirmation for Hard.

### Tags

List tags through F1 in History with their kind, target, date and subject. Inspect the full ref, the tag object, the target and the message, and locate a target commit in the graph. Bound the message and scroll it by wrapped rows.

- **Create tag here** captures the selected commit. A blank message creates a lightweight tag and any other an annotated one. Refuse existing names.
- **Delete local tag** removes the full ref only if it still holds the reviewed object.
- **Push tag to a remote** sends the reviewed object to its full tag ref on the chosen remote. Disable followed tags and submodule pushes. Branch pushes never publish tags.
- **Delete tag on a remote** requires the typed remote/tag name and a lease on the reviewed object. With several push URLs, warn that Git updates each one separately and avoid claiming that a failure changed nothing.

## Branches, remotes, and integration

List local branches and group remote-tracking branches by remote. Nest slash-separated branch names under expandable folders. Up and Down move between visible rows. Right expands a folder. Left collapses an open folder or selects the parent of a branch or closed folder. Filtering reveals matching branch paths. Keep names such as `origin/main` and `upstream/main` visible in previews and action labels. Show the current branch, its configured upstream, and ahead/behind counts against the last fetched state.

Keep the checked-out branch and its configured tracking remote in the header across tabs and dialogs. Show **Remote none** when there is no remote and show the commit ID when HEAD is detached. Moving through the branch list changes only the selection. Enter opens checkout for the highlighted branch. F1 opens its action menu.

| Action | Behavior |
| --- | --- |
| Create or switch branch | Create and check out a local branch from the selected commit. Publish it on the first confirmed push to the displayed destination. Check out remote branches through a local tracking branch. Surface Git’s explanation if local edits prevent the switch. |
| Rename local branch | Prefill the selected name in either tree and validate its replacement. Check the reviewed local ref and tip before a non-forcing rename. Keep the renamed row selected, update the header and tracking details, and leave the remote untouched. |
| Delete branch | Confirm the selected local or remote target. Use Git’s merged-branch check locally. On a remote, require the user to type the full remote/branch name and require its tip to match the selected remote-tracking commit. |
| Refresh repository | Reread local status, history, and refs. |
| Manage remotes | List remotes with their effective fetch and push destinations, even when there are none. Add, rename, edit URLs or remove. Preserve an explicit push URL and name any rewritten address. Before removal, list the tracking refs it deletes and the branches it affects. Change only the local repository. |
| Set, change or unset upstream | Pick a fetched remote branch from either tree. Show the old and new upstream, the counts and the resulting push destination. Leave push settings intact and write only after confirmation. |
| Fetch branches | Download from the selected remote or all configured fetch targets. Update remote-tracking refs and refresh the graph. The checked-out branch stays in place. |
| Merge | With `feature/login` checked out, label the action **Merge upstream/main into feature/login**. Preview incoming commits and fast-forward eligibility, then require a clean tracked working tree before running Git’s merge. |
| Rebase | Label the same selection **Rebase feature/login onto upstream/main**. Preview the commits expected to replay and identify that replayed commits get new IDs. |
| Pull | Preselect the configured upstream and pull strategy when available, and otherwise rebase. Show the source and offer merge, rebase, or fast-forward only. A one-time source choice leaves tracking configuration intact. Recheck the checkout, tip, upstream and remote address on confirmation. |
| Push | Show local branch, destination remote, and destination branch. Honor the configured push destination, including when it differs from the pull source. A rejection stays visible with Git’s explanation. |
| Force push with lease | Keep this action separate from Push and Sync. Show the local commit, destination and expected remote commit. Recheck the local source and destination before pushing. Use an explicit lease on that one remote branch. Stop on rejection without retrying or falling back to an unconditional force push. |
| Sync branch | On the checked-out branch, confirm the pull source and push destination. Pull with rebase, then push after a successful pull. With no upstream, publish to the reviewed destination and set tracking. |

If a branch has no upstream, open the source picker for pull. Offer **Set as upstream** as a separate action. Picking a branch or remote only returns the selection and never changes configuration. A fork workflow must support fetching and rebasing onto `upstream/main`, then pushing the feature branch to `origin`.

### Remote URLs

Hide embedded passwords, tokens and secret query parameters in previews, fields, the transcript, forwarded output and errors. Preserve SSH user names and local paths. Pass Git the original value. Cover an unfinished URL while it is typed. If an edit makes a credential indistinguishable from the host or path, keep it covered and refuse to submit until the field is cleared. Warn before Git stores a credential in its configuration.

### Interrupted operations and conflicts

Read Git’s merge, rebase, cherry-pick, revert, or am state on launch, after commands, and on refresh. A paused operation takes precedence over the normal landing view. Identify the operation, conflicted paths, and current replayed commit where applicable. The user can inspect a conflict, open the file in their editor, review the resolution, and stage it. Offer **Continue** when the index has no unresolved entries, **Abort** for every operation, and **Skip** during rebase, cherry-pick, revert or am. Pull with rebase enters this same flow. Reopening GitaRus halfway through must recover the available actions from the worktree.

Resolve the active cherry-pick and revert refs through Git for both files and reftable repositories. Load recovery on unborn branches. Preserve ticket lines starting with `#` in a cherry-pick message. List staged paths that Skip or Abort can discard, including additions Git can delete. Show any remaining sequence and recheck the queue, index and prepared message before execution. Distinguish an empty pick from a series stopped between steps.

## Implementation and delivery

Use Ratatui and Crossterm for the UI and invoke the installed Git executable with argument arrays. Parse machine-readable output such as `git status --porcelain=v2 -z` for repository state. Keep paths and commit IDs separate from their display labels. Use Git’s configured hooks, credential helpers, editor, and signing setup, handing the terminal to interactive prompts when needed.

Keep Git I/O off the input and rendering loop. Page the graph, request patches on selection, and discard stale results when the selection changes. Bound large patch previews and offer to load more. Serialize repository-changing commands issued by this instance, then reread Git state after success or failure. Measure startup to first usable view and idle CPU on a small repo and a large checkout.

| Milestone | Acceptance check |
| --- | --- |
| 1. Read-only review | Launch from a nested directory. Inspect both versions of a partially staged file. Follow a merge lane, inspect a commit against either parent, then find an older edit by changed text. Complete the workflow with arrow navigation and return to the original graph row. |
| 2. Local changes | In a disposable repository, stage a file, edit it again, and commit. Verify that only the staged version entered history. Exercise unstage, first commit, and branch switching with local edits. |
| 3. Remotes and recovery | Use two local bare remotes as origin and upstream. Fetch, pull with rebase, trigger a conflict, close and reopen GitaRus, resolve and continue, then push to the chosen remote. Exercise merge and rebase abort paths and a rejected push. |
| 4. Precise staging and investigation | Stage one line, commit it, compare against the original branch, follow a rename and use blame to locate the new commit. Confirm the remaining edits are unstaged. |
| 5. Forks and releases | Clone a local fork, add its upstream, change tracking, pull from upstream and push a single tag to origin. Verify the remote refs, local tracking and separate branch push destination. |
| 6. Usability and recovery | Filter F1 to find a clean tracked file, open its history and restore an earlier version without staging it. Recover a lost commit to a new branch from the reflog. In a disposable fork, verify that a leased push preserves a competing update even after a background fetch. |

An interactive rebase todo editor remains a later extension.
