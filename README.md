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

## Review a change

**Changes** opens with staged and unstaged files listed separately. Select either entry for a partially staged file to see the corresponding patch. Untracked text files show their contents as additions. Conflicted files have their own section.

**History** shows the branch and merge graph. Select a commit to preview its metadata and message. Open it to inspect individual files and patches. For a merge, choose a comparison parent from **Actions**. **Show all branches** includes other local and remote refs.

**Search history** finds literal text in changed lines or commit messages, with optional author, date, and repository-relative path filters. A changed-lines result opens at a matching patch. Return to the graph to cancel the search and restore your original selection.

| Key | Action |
| --- | --- |
| ↑ / ↓ | Select a row or scroll the focused preview |
| → | Focus the preview when it is visible beside the list |
| Enter | Open the selected commit or file, or run the highlighted menu action |
| ← | Focus the list when it is visible beside the preview |
| Esc | Close a popup or go back one level |
| Tab / Shift + Tab | Switch between Changes and History |
| F1 | Open or close the Actions popup |
| s | Open the search form on the History tab |
| Page Up / Page Down | Move by several rows |
| Shift + ← / → | Pan a focused preview horizontally |
| q | Quit |

Staging, committing, branch management, and remote operations are planned in the [implementation spec](SPEC.md).
