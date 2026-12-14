# GitaRus

GitaRus is a lightweight Git TUI client written in Rust, with an interface inspired by btop and Neovim. Open it in a repository to see what you’re about to commit, browse the history, or find out who changed a line and when.

## Run

With Rust and Git installed, build the binary from this checkout:

```sh
cargo install --path . --locked
```

Open an existing Git working tree or any of its subdirectories and run:

```sh
gitarus
```

The header shows your checked-out branch and its tracking remote on every tab. A branch without a configured remote shows **Remote none**. A detached HEAD shows its commit ID.

## Review a change

**Changes** opens with staged and unstaged files listed separately. Select either entry for a partially staged file to see the corresponding patch. Untracked text files show their contents as additions. Conflicted files have their own section.

**History** shows the branch and merge graph. Select a commit to preview its metadata and message. Open it to inspect individual files and patches. For a merge, choose a comparison parent from **Actions**. **Show all branches** includes other local and remote refs.

**Search history** finds literal text in changed lines or commit messages, with optional author, date, and repository-relative path filters. A changed-lines result opens at a matching patch. Return to the graph to cancel the search and restore your original selection.

## Work with branches

The **Branches** tab lists local branches first, then fetched branches grouped by remote. The asterisk marks your checked-out branch. Press `s` to filter by branch name or by a name such as `upstream/feature`. Press `Enter` to keep the filter and navigate the results. `Esc` clears an applied filter.

- Press `n` to create a local branch from the selected branch. Before the first commit, the dialog lets you name and check out the initial branch.
- To create a branch on a server, choose **Create branch on** with the destination remote in its name. The new remote branch starts at the selected commit. Your working tree stays on its current branch.
- Select a branch and press `Enter` for its actions. **Check out branch** switches the working tree. For a remote branch, you can choose the local tracking branch name.
- **Delete branch** names the target before you confirm. Local deletion uses Git’s merged-branch check. Remote deletion checks that the server’s branch still points to the commit you reviewed.
- **Fetch branches** updates the selected remote. From a local branch it fetches all configured fetch targets. You can also reach these actions with `F1`.

| Key | Action |
| --- | --- |
| ↑ / ↓ | Select a row or scroll the focused preview |
| → | Focus the preview when it is visible beside the list |
| Enter | Open the selected commit or file, or run the highlighted menu action |
| ← | Focus the list when it is visible beside the preview |
| Esc | Close a popup or go back one level |
| Tab / Shift + Tab | Cycle through Changes, History, and Branches |
| F1 | Open or close the Actions popup |
| s | Search commits in History or filter the branch list in Branches |
| n | Create a local branch from the Branches tab |
| Page Up / Page Down | Move by several rows |
| Shift + ← / → | Pan a focused preview horizontally |
| q | Quit |

The [implementation spec](SPEC.md) covers the planned staging, commit, and integration workflows.
