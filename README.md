# GitaRus

GitaRus is a lightweight Git TUI client written in Rust, with an interface inspired by btop and Neovim. Open it in a repository to see what you’re about to commit, browse the history, or find out who changed a line and when.

## Run

Install Git and download the executable for your platform from [GitHub Releases](https://github.com/suomiton/GitaRus/releases/latest). Choose `arm64` for Apple silicon or ARM Linux and `x86_64` for Intel or AMD. Each release includes a `SHA256SUMS` file for checking downloads.

On Linux or macOS, rename the download to `gitarus`, run `chmod +x gitarus`, and put it on your `PATH`. On Windows, rename the download to `gitarus.exe` and place it in a folder on your `PATH`.

With Rust and Git installed, build the binary from this checkout:

```sh
cargo install --path . --locked
```

In the folder you want to work in, run:

```sh
gitarus
```

GitaRus opens the existing Git working tree from any subdirectory. If it finds no repository, press `Enter` to set one up in the displayed folder, `c` to clone one, or `Esc` to quit.

The initial branch defaults to Git’s `init.defaultBranch`, or `main` if unset. You can also set an author name and email for this repository and add a URL for `origin`. Leave these fields blank to keep your usual Git identity and skip adding a remote. If you add `origin`, the header still shows **Remote none** until the branch starts tracking a remote branch, usually on its first push.

Use `Tab` or ↑ and ↓ to move between fields. Press `Enter` on **Create repository** to initialize the folder and open **Changes**. Setup leaves existing files untouched and unstaged. It does not create a commit or contact a remote. Press `Esc` before creating to return to the opening screen.

To clone, enter a URL or local path as the source. GitaRus suggests a folder name, which you can replace with any new or empty folder. A relative path starts from the displayed folder and `~/` from your home folder. Review the full destination, then press `Enter` to clone. Git connects only at this point and can ask for credentials or a host key in the terminal. When it finishes, GitaRus opens the new repository. If the clone fails, your entries stay in the form and existing files stay in place.

GitaRus uses your terminal’s palette and background. Set `NO_COLOR=1` for monochrome output. A double border identifies the focused pane.

GitaRus needs a terminal at least **500 pixels wide**. If your terminal doesn’t report pixel dimensions, the minimum is **60 columns**. Widen the window to resume where you left off.

The header shows your checked-out branch and its tracking remote on every tab. A branch without a configured remote shows **Remote none**. During a rebase, the header identifies the branch being rebased. A detached HEAD outside a rebase shows its commit ID.

## Find an action or file

Press `F1` to see the actions for the current selection. Type a few words to narrow the list. For example, type `find file` to find **Find tracked file**. The list shows shortcuts alongside the actions. Use ↑ and ↓ to select a match, `Enter` to open it and `Esc` to cancel.

**Find tracked file** includes files with no pending changes. Type letters from the path in order, even if they’re separated. For example, `scfg` matches `src/config.rs`. Press `Enter` or `F1` on a file to choose **Show file history**, **Blame file** or **Open file in editor**. Press `Esc` to return to the list and again to close it.

## Review a change

**Changes** opens with staged and unstaged files listed separately. Select either entry for a partially staged file to see the corresponding patch. Press `Enter` on an untracked folder to list its files. Select an untracked text file to preview it as additions. Conflicted files have their own section with Git’s two-letter status codes. When Git’s diff check finds conflict markers or whitespace errors in a resolution, GitaRus asks before staging it.

Press `e` on a file to open its working copy in your editor. This also works from the patch preview and through **F1 → Open file in editor**. Editing a staged file leaves the staged snapshot intact. Close the terminal editor or switch back from a graphical editor to review your changes.

GitaRus checks `VISUAL`, `EDITOR`, and `GIT_EDITOR` in that order, then your global and system Git `core.editor`. Omarchy’s editor launcher follows your chosen editor, including Neovim. On Windows, the fallback is the registered text-file editor. To use VS Code and have GitaRus wait until you close the file, set your editor command to `code --wait`.

Press `Space` to stage the highlighted file or unstage it from the Staged section. To work with several files, mark them with `x` or tap `x` twice quickly to mark the whole section. Marks apply to the cursor’s section. Tap `Shift` to jump to the next section with files. `F4` does the same in terminals that don’t report Shift on its own.

Press `r` to revert the highlighted file or all marked files. Review the paths, then press `Enter` to confirm or `Esc` to cancel. In **Unstaged**, tracked files return to their indexed versions. Untracked files are marked **Delete** and are permanently deleted on confirmation. Selecting an untracked folder lists its individual non-ignored files for review. In **Staged**, GitaRus discards the staged edits and preserves separate working-copy edits. Staged additions become untracked. If Git cannot separate overlapping edits, the batch stays intact.

### Stage or discard part of a file

Press `h` on a modified text file or its preview, or choose **F1 → Select hunks or lines**. This mode works on the highlighted file and ignores file marks. Use ↑ and ↓ to select a hunk. The highlighted lines are the changes the next action will affect. A `⇥` marks a tab and `␍` marks a carriage return.

- Press `l` to select one changed line. Move with ↑ and ↓. Press `x` to anchor a range, then move to its other end. Press `x` again to clear the anchor. To select a replacement, include both its removed and added lines.
- Press `h` to select the whole hunk again. Use `[` and `]` to select the previous or next hunk. Use Page Up and Page Down to scroll and ← and → to pan.
- Press `Space` to stage the selection in **Unstaged** or unstage it in **Staged**. Both leave the working file intact.
- Press `r` to review a discard. In **Unstaged**, this permanently removes the selected edits from disk. In **Staged**, it removes them from the index and disk. Scroll with ↑ and ↓, then press `Enter` to confirm or `Esc` to cancel.

GitaRus refuses a partial discard if Git would change line endings or other bytes outside the selection. If you deleted the working file after staging edits, you can still unstage hunks or lines with `Space`. The file stays deleted.

Press `Esc` to return to file actions. For a truncated patch, choose **F1 → Load more of this patch** until the preview is complete. Use file actions for additions, deletions, renames, conflicts, binary files and mode changes. If either copy changes during review or Git cannot safely separate edits, review the refreshed file before trying again.

### Prepare a commit

On an untracked file or folder, choose **F1 → Ignore in root .gitignore**. Review the exact rule, using ← and → to see a long path. Press `Enter` to append it or `Esc` to cancel. The rule starts at the repository root and escapes wildcard characters. The selected path stays on disk and the index stays unchanged. Open a folder first to ignore just one file inside it.

Once you have staged changes, press `c` to write a commit message. `F3` inserts a newline for a longer message. You can also paste a multiline message and use ↑ or ↓ to edit another line. Press `Enter` to commit. If you press `Esc` or `Ctrl+C` with a draft open, confirm with `Enter` to discard the message or press `Esc` to keep editing. If Git rejects the commit, you can edit the draft and retry.

Choose **F1 → Amend last commit** to edit the full message of the current commit. Review its ID and staged files before pressing `Enter`. With nothing staged, only the message changes. Unstaged edits stay on disk. Amending rewrites history, so avoid amending a published commit.

If a hook stages corrections and the commit fails, GitaRus keeps your message and updates the staged file summary. Review it before pressing `Enter` again. If HEAD or the branch changed, reopen Amend to review the new commit. GitaRus writes new and amended messages as UTF-8 without changing your repository’s encoding settings.

**Unpushed** sits above the file list and shows commit subjects alongside their short hashes. It compares your branch with the local record of its push destination. Open **F1 → View unpushed commits** to scroll the full list. Once the destination has loaded, press `p` to review the local branch and destination. Press `Enter` to push or `Esc` to cancel. A first push sets upstream tracking when the branch has none.

### Publish rewritten history

After amending or rebasing a published branch, choose **F1 → Force push … with lease** in Changes. You can also select a local branch in Branches. Check the destination, the last fetched commit, the replacement commit and the commits the remote branch will lose. Type the full destination, such as `origin/topic`, to confirm. If there’s no fetched tip, fetch first. If the branch can advance normally, use Push.

Git rejects the push if someone else updated the remote branch since the reviewed commit. Fetch and inspect their changes before deciding how to proceed. If the remote has several push URLs, check each one after a failure, since some may have changed.

### Pull changes

Press `s` in Changes to review a pull. The configured upstream is preselected. Choose how to integrate it with ↑ and ↓, then press `Enter`.

- **Rebase** replays your local commits onto the source. The replayed commits get new IDs.
- **Merge** creates a merge commit if the branches diverged.
- **Fast-forward only** moves the branch if it has no local commits missing from the source, and stops otherwise.

GitaRus preselects the strategy from your Git settings `branch.<name>.rebase`, `pull.rebase` and `pull.ff`, and rebases if none are set. Press `Tab` to pull once from another fetched branch without changing the upstream. If the branch has no upstream, this list opens first.

Commit or stash tracked changes before pulling. Unrelated untracked files can stay in place. If an incoming change would overwrite one, Git stops and identifies the path. If a pull pauses on conflicts, continue or abort it from `F1` in Changes.

## Explore history

**History** shows the branch and merge graph with badges before each commit subject. `HEAD→main` marks the checked-out branch, `origin/main` marks a remote branch, and `#v1` marks a tag. When space is tight, names shorten and a badge such as `+2` counts additional refs. Wider panes also show the author, date, and short commit hash.

Select a commit to preview its metadata and message. Open it to inspect individual files and patches. For a merge, choose a comparison parent from **Actions**. Choose **F1 → Fetch all remotes** to update remote-tracking branches and refresh the graph in its current scope. **Show all branches** includes local branches and fetched remote branches, including ones you’ve never checked out.

Press `1` to focus the branch tree on the left, `2` for the graph, or `3` for commit details. Press `b` to hide or show the tree and `d` to hide or show details. The layout stays in place during the session. On a narrow terminal, the focused pane fills the screen.

In the tree, use the arrows to navigate, `s` to filter, `Enter` for checkout, and `F1` for branch actions. Press `g` on a local or remote branch to select its tip in the graph and move focus there. GitaRus leaves search results and opens the all-branches graph if the tip is outside the loaded rows. The checked-out branch stays in place.

**Search history** finds literal text in changed lines or commit messages, with optional author, date, and repository-relative path filters. Date fields accept calendar dates such as `2026-03-15` and Git expressions such as `2 weeks ago`. Press `Enter` on any field to search. A changed-lines result opens at a matching patch. Return to the graph to cancel the search and restore your original selection.

### Compare commits or branches

Choose **F1 → Mark comparison base** on a commit, search result or branch in either tree. Select a second commit or branch and choose **F1 → Compare**. The arrow shows the direction from the saved commit to the second selection. GitaRus compares those two trees directly, even on diverged branches. Search filters stay out of the comparison. Changing branches in the list leaves your checkout in place.

Select a file to see its patch. Press `Esc` from the Files list to return to the second selection. Mark another base to change the starting point.

### Follow a file and find who changed a line

Choose **F1 → Show file history** on a tracked file in Changes or a file in History. The list starts at HEAD for a working file or at the selected revision for a historical file. Git follows detected renames. Open a commit to inspect the patch under the name the file had at the time.

Choose **F1 → Blame file** to see line numbers, author names, dates, commit IDs and text. Changes uses the working copy, including unstaged edits. History uses the selected revision. For a historical deletion, **Blame before deletion** shows the version on the earlier side of the comparison. In a narrow terminal, the author and commit details appear above the selected line.

Move with ↑, ↓, Page Up and Page Down. Press `Enter` on a committed line to locate its commit in History. Uncommitted lines have no jump. Press `Esc` to return to the same line, then again to return to the file. You can also use `Esc` to cancel a read.

### Restore an earlier version of one file

Open a commit in **History**, select a file and choose **F1 → Restore this version**. For a deletion, use **Restore version before deletion**. Review the source commit, destination and diff against the file on disk. Press `Enter` to replace the working copy or `Esc` to cancel. Check the preview carefully, since restoring overwrites unstaged edits to that file. Staged content and other files stay intact. If the file changes while you review it, open a fresh preview.

### Recover a lost commit

If a reset or rebase removed a commit from the graph, choose **F1 → Browse reflog** in History or Branches. This shows past positions of HEAD in the current working tree. Select an entry and press `Enter` to inspect it. Press `n`, type a new branch name and confirm to keep that commit. Your current branch, staged changes and working files stay in place. The reflog is local and older entries can expire.

## Work with individual commits

Select a commit in the History graph or search results and press `F1`. Review the commit ID and subject before pressing `Enter`. Press `Esc` to cancel.

- **Check out this commit** switches to the selected commit with a detached HEAD. No branch moves. If you commit while detached, use **Create branch here** on your new tip before switching away. GitaRus warns when leaving commits that would disappear from History.
- **Create branch here** starts a local branch at the selected commit and switches to it. Enter a new name. Publishing requires a separate push.
- **Checkout branch** switches to a branch’s tip. This choice appears at other branch tips and, in the all-branches graph, for branches containing a commit outside the current branch’s history.
- **Cherry-pick onto current branch** applies the selected change as a new commit. Use **Show all branches** to pick a change from another branch.
- **Revert this commit** stages the inverse change on the current branch. Review Git’s prepared message and staged files, then press `Enter` to commit and stay in History. Pressing `Esc` at this second step leaves the revert staged and opens Changes. An empty revert leaves no pending operation.

Cherry-pick and revert require a clean local branch with no operation in progress. Commit, stash or move any untracked files first. If an ignored file blocks a switch, cherry-pick or revert, move it aside before retrying. For a merge commit, use Git directly to specify the mainline parent. At the boundary of a shallow clone, fetch the missing history before applying or reverting the commit.

Choose **Reset branch to this commit** on an earlier commit to move the current local branch and HEAD back to it. This rewrites local history without creating a new commit. Check the branch name and both commit IDs. Use ↑ and ↓ to select the mode or `Esc` to cancel.

- **Soft reset** is the default. It keeps the index and working tree intact. Changes from later commits normally appear as staged changes.
- **Mixed reset** replaces the index with the selected commit and keeps working files intact. Changes present only in the index are lost.
- **Hard reset** replaces the index and tracked files with the selected commit. It discards staged and unstaged tracked edits and may delete untracked files that obstruct the reset. Press `Enter` again to confirm.

## Tag a commit

Select a commit in **History** and choose **F1 → Create tag here**. Enter a name. Leave the message blank for a lightweight tag or add one for an annotated tag, using `F3` for a new line. The tag stays local until you push it. GitaRus never replaces an existing tag.

Choose **F1 → View tags** to list tags, newest first. Press `Enter` to see the full ref, target commit, tagger and message. An annotated tag has its own object ID, separate from the commit it points to. Open `F1` or use a shortcut on the selected tag.

- **Show target in history** (`g`) selects the tagged commit in the graph.
- **Push tag to a remote** (`p`) sends only this tag after you choose a remote and review its destination. Pushing a branch never sends tags.
- **Delete local tag** (`d`) leaves copies on remotes in place.
- **Delete tag on a remote** asks you to type the full name, such as `origin/v1.0`. Git deletes the tag only if it still matches your local copy.

If a remote has several push URLs, Git updates them one by one. After a failure, check each destination, since some may have changed.

## Stash unfinished work

In **Changes**, choose **F1 → Stash changes**. Type an optional message and review the listed staged and unstaged edits with ↑ and ↓. This covers the whole working tree, regardless of marks. Press `Tab` to include untracked files or leave them out. Edits inside submodules stay in their own working trees. Press `Enter` to save and clear the listed changes, or `Esc` to cancel.

After `git rm --cached`, Git can save the working file and restore the committed version on disk even with untracked files excluded. The review labels these paths **Replaced**. If a folder has replaced a tracked file or a file blocks a tracked folder, move it aside before stashing. GitaRus stops the save to protect its contents.

Choose **F1 → View stashes**. Press `Enter` on a stash to inspect its files, then `Enter` again for a patch. A partially staged file has two entries. Use ↑ and ↓ to scroll, ← and → to pan, and `m` to load more of a long patch. Press `Esc` to go back one level.

In the stash list, open `F1` or use a shortcut. Review the entry and confirm with `Enter`.

- **Apply** (`a`) restores the edits and keeps the stash.
- **Pop** (`p`) restores the edits and removes the stash on success. If Git reports conflicts, the stash remains available. Review the conflicted files in Changes.
- **Drop** (`d`) permanently removes the stash without applying it.

Apply and Pop use Git’s `--index` option to restore staged and unstaged edits separately. If a saved untracked path already exists, GitaRus stops before applying any edits. Move the existing path aside and retry. If Git cannot restore the index, the stash stays available. Inspect Changes before trying again.

## Copy a hash, branch name, or path

Open `F1` on a commit in **History**, a branch in either tree, or a file in **Changes** or a commit’s file list. Choose **Copy commit hash**, **Copy branch name**, or **Copy file path**. You get the full value, including any remote prefix or repository-relative directories. For a rename, the copied path is the destination. GitaRus reports an error if it cannot represent the name exactly as UTF-8.

| Platform | Clipboard requirement |
| --- | --- |
| Linux | A graphical session with `wl-copy` from `wl-clipboard` on Wayland, or `xclip` or `xsel` on X11. The helper must be on `PATH`. |
| macOS | The built-in `pbcopy` command and a desktop session. |
| Windows | Windows PowerShell 5.1 with `Set-Clipboard` and access to the desktop clipboard. |

The clipboard belongs to the machine running GitaRus. In a remote shell, the helper needs access to a graphical session there.

## See what Git is doing

Press `v` on any tab to open **Console output** across the bottom of the terminal. The panel shows commands that update the working tree, index, history, or refs, along with their output and errors. This includes staging, committing, switching branches, fetching, pulling, and pushing. Each command and its output share a number. Git hooks and credential prompts can still use the terminal.

Use `Shift + Page Up` or `Shift + Page Down` to scroll through recent output and `End` to follow it live again. Press `v` to hide the panel. The most recent 1,024 transcript rows stay in memory until you quit.

## Manage remotes

Choose **F1 → Manage remotes** in **Branches** or the History branch tree. It’s available before you’ve added any. Each remote shows its fetch address, and its push destination if that differs.

- **Add** (`a`) takes a name, a fetch URL and an optional push URL. Leave the push URL blank to let Git choose, normally the fetch URL. The review names the address if your Git settings rewrite it.
- **Edit URLs** (`e`) changes either address. Fetched branches stay as they are until the next fetch.
- **Rename** (`r`) also renames the fetched branches and updates the branches that track this remote.
- **Remove** (`d`) lists the fetched branches it deletes and the branches that lose their upstream. The server stays unchanged.

These actions change only this repository’s configuration and don’t contact a server. To edit a remote with several URLs or one defined outside `.git/config`, use Git directly.

GitaRus hides passwords and tokens in URLs on screen, in Console output and in errors. Git still stores them as plain text in `.git/config`, so use a credential helper instead where you can.

If you do put credentials in a URL, percent-encode special characters, such as `%40` for `@` and `%2F` for `/`. Otherwise GitaRus may mistake part of a password for the host and show it. If an edit makes a hidden credential hard to tell from the rest of the URL, clear the field and enter the URL again.

## Work with branches

The **Branches** tab shows local branches and each remote in separate trees. It splits branch names at each slash. For example, `feature/ui/buttons` appears as the branch `buttons` inside the folders `feature` and `ui`. The current branch is marked with an asterisk and its folders open on entry.

In **Branches** and the **History** branch tree, `main ↓2 ↑1` means the upstream has two commits missing locally and the local branch has one commit missing from its push destination. The counts use local tracking refs. Choose **F1 → Fetch branches** to update them. Zero counts and unavailable comparisons stay hidden.

Use ↑ and ↓ to move between visible rows. Press → to expand a folder or ← to collapse it. On a branch or a closed folder, ← selects its parent. Press `Enter` on a branch to open checkout, or `F1` for its actions. Press `s` to search full branch names, including names such as `upstream/feature/ui/buttons`. Search opens matching paths. Press `Enter` to keep the results and `Esc` to clear the filter and restore your folder layout.

- Press `n` or choose **Create branch** to create and check out a local branch at the selected commit. Before the first commit, this names the initial branch. To publish it, choose **Sync branch** on the current branch or press `p` in **Changes**. Confirm the displayed remote and branch. A remote can have any name, such as `team` or `fork`.
- In either tree, choose **F1 → Rename local branch** on a local branch. Edit the existing name and press `Enter` to confirm or `Esc` to cancel. Git preserves upstream tracking and refuses to overwrite an existing branch. Published names stay unchanged.
- Choose **F1 → Set upstream** or **Change upstream** on a local branch, then pick a fetched remote branch. Type to filter the list. Or select the remote branch and choose **Set as upstream of …** for the checked-out branch. Review the old and new upstream and where pushes will go before pressing `Enter`. A separately configured push destination stays the same. **Unset upstream** stops tracking.
- To switch branches, highlight a branch, press `Enter` to review the checkout, then press `Enter` to confirm. For a remote branch, you can edit the suggested local tracking branch name before confirming.
- To merge, commit or stash tracked changes, check out the destination branch, highlight a local or fetched source branch, then press `F1` and choose **Merge … into …**. Review the incoming commits and fast-forward status, then press `Enter` to merge or `Esc` to cancel. A remote-tracking source uses its last fetched commit.
- To rebase, check out the branch whose commits you want to replay, highlight the local or fetched branch to use as its new base, and press `F1`. For example, choose **Rebase feature/login onto upstream/main**. The preview lists the commits Git expects to replay. Press `Enter` to confirm or `Esc` to cancel. Replayed commits get new IDs.
- If a rebase pauses, resolve conflicts and stage the files with `Space` in **Changes**. Press `F1` in Changes or Branches and choose **Continue rebase**, **Skip this commit**, or **Abort rebase**. These actions also work after a pull with rebase or after reopening GitaRus.
- If a merge pauses on conflicts, resolve the files in your editor and stage them with `Space` in **Changes**. Open `F1` in Changes or Branches and choose **Continue merge** to use the prepared merge message, or **Abort merge** to abandon the merge. These actions are also available after reopening the repository.
- For an interrupted cherry-pick, revert, or `git am`, open `F1` in Changes or Branches to continue, skip the current step, or abort. Stage resolved files before continuing. Use ↑ and ↓ to review the paths and any remaining series. **Abort and Skip can discard unrelated staged edits and delete newly staged files.** Save that work separately first.
- Continue can commit the remaining steps in a series started outside GitaRus. If Git stopped between steps without an active commit, GitaRus blocks Continue because Git could drop the first queued commit. Save local edits and inspect the series with Git. For a single empty cherry-pick, use Skip to leave the branch unchanged.
- **Delete branch** names the target before you confirm. For a remote branch, type the full name shown, such as `origin/topic`. Local deletion uses Git’s merged-branch check. Remote deletion checks that the server’s branch still points to the commit you reviewed.
- **Refresh repository** rereads the working tree, index, history, and refs from the local repository.
- **Fetch branches** downloads commits and updates remote-tracking branches. Select a remote or one of its branches to fetch from it. From a local branch, Fetch contacts all configured fetch targets. Your checked-out branch stays in place.
- **Sync branch** is available under `F1` in **Changes** or with the checked-out branch selected in **Branches**. Review the pull source and push destination, which can be different remotes. Sync pulls with rebase, then pushes if the pull succeeds. For a branch with no upstream, Sync publishes it directly and sets tracking for future syncs.

| Key | Action |
| --- | --- |
| ↑ / ↓ | Select a row or scroll the focused preview |
| → / ← in the branch tree | Expand a folder / collapse it or select its parent |
| Enter | Open checkout on a branch, inspect the selected commit or file, or activate a menu action |
| Esc | Return from the preview to the list, close a popup, or go back one level |
| Tab / Shift + Tab | Cycle through Changes, History, and Branches |
| F1 | Open or close Actions. Type to filter the list |
| v | Show or hide Console output |
| e in Changes | Open the highlighted working-tree file in your editor |
| Space / x / x x in Changes | Stage or unstage files / mark one file / mark the whole section |
| h in Changes | Select hunks or lines in the current patch |
| l / x / h in a hunk | Select a line / start or clear a range / select the whole hunk |
| Space / r in a hunk | Stage or unstage the selection / review a discard |
| r in Changes | Review and revert the marked files or the highlighted file |
| Shift / F4 in Changes | Jump to the next file section |
| c / p in Changes | Commit staged changes / push the current branch |
| s | Review a pull in Changes, search History, or filter Branches |
| n | Create and check out a branch from the Branches tab |
| Page Up / Page Down | Move by several rows |
| Shift + ← / → | Pan a focused preview horizontally |
| q | Quit |

The [implementation spec](SPEC.md) describes the workflows and remaining integration milestones.
