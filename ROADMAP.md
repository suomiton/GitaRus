# GitaRus implementation roadmap

This plan starts from GitaRus 0.2.0 (`fea2839`). It covers four proposed releases in 20 independently assignable tasks. Partial staging spans two tasks so the line selection work can reuse a tested patch implementation.

## Assignment board

Start with **3A, 3B and 3C** in separate worktrees. The columns show tasks that can run in parallel. Each task links to its brief.

| Release | Round | Agent 1 | Agent 2 | Agent 3 |
| --- | --- | --- | --- | --- |
| 0.3.0 | 1 | [3A Stash](#3a-stash) | [3B Amend](#3b-amend) | [3C Rename branch](#3c-rename-branch) |
| | 2 | [3D Ignore files](#3d-ignore-files) | [3E Clipboard](#3e-clipboard) | Review 0.3.0 |
| 0.4.0 | 1 | [4A Mixed reset](#4a-mixed-reset) | [4B Checkout commit](#4b-checkout-commit) | [4C Cherry-pick](#4c-cherry-pick) |
| | 2 | [4D Branch from commit](#4d-branch-from-commit) | [4E Revert commit](#4e-revert-commit) | Review 0.4.0 |
| 0.5.0 | 1 | [5A Hunk selection](#5a-hunk-selection) | [5B Compare revisions](#5b-compare-revisions) | [5C File history](#5c-file-history) |
| | 2 | [5D Line selection](#5d-line-selection) | [5E Blame](#5e-blame) | Review 0.5.0 |
| 0.6.0 | 1 | [6A Remotes](#6a-remotes) | [6B Upstream](#6b-upstream) | [6C Tags](#6c-tags) |
| | 2 | [6D Clone](#6d-clone) | [6E Pull options](#6e-pull-options) | Review 0.6.0 |

**Dependencies.** Use the integrated result of the previous release as the next base. Within a release, the following handoffs determine when work can start. The other sequencing suggestions reduce overlap in shared files.

| Wait for | Then start | What the first agent provides |
| --- | --- | --- |
| 4B | 4D | A History action that captures the selected commit independently of branch tips |
| 4A and 4C | 4E | Unambiguous reset labels and a shared path for starting a Git sequence |
| 5A | 5D | Raw diff parsing, selection and checked patch application |
| 5C | 5E | A file at a specific revision and navigation from a full commit ID to History |
| 6A | 6D | URL handling that keeps credentials out of the console and errors |
| 6B | 6E | Remote branch selection with explicit tracking configuration |

## How to assign a task

Give each agent its own branch and worktree from the same agreed base. Use a branch name such as `feature/3a-stash`. Include this file in the base commit or attach it to the assignment, since new worktrees omit uncommitted files. Copy the following prompt and replace `TASK_ID`.

> Implement task **TASK_ID** from ROADMAP.md in this worktree. Read its brief, the shared engineering rules and the relevant parts of SPEC.md. Check that the listed dependencies are present. Deliver the complete user interaction, Git behavior and tests for this task. Keep shared-file edits small and preserve existing actions. Run the checks in ROADMAP.md. Return the branch or patch, files changed, verification results, manual test steps, suggested README text and any handoff needed by a dependent task. Leave release versioning, publishing and integration to the coordinator.

**Review assignment.** Give the third agent this prompt in round two. Replace `VERSION` with the release under review.

> Review **VERSION** against ROADMAP.md and the release base. Check the first three tasks while the other two are in progress. Once integrated, verify all five tasks together using the release scenario and handoff checks. Inspect shared menus, shortcuts, confirmation dialogs and refresh behavior. Report regressions with reproduction steps, expected and actual Git state, and the task ID responsible. Leave fixes to the feature owners.

**Integration.** One coordinator integrates changes one at a time in board order within each round. Refresh each remaining branch against the integrated base before merging. Resolve overlapping match arms by retaining both actions and their tests. Start dependent tasks from a base containing their prerequisites.

**Shared files.** Each agent owns its feature logic and tests. Use focused modules under `src/`, `src/app/`, `src/ui/` and `src/tests/` where useful. Paths in the briefs are starting points, including proposed new files. Limit changes in `src/main.rs`, `src/app.rs`, `src/app/actions.rs`, `src/app/dialogs.rs`, `src/branches.rs`, `src/ui.rs` and `src/tests.rs` to the necessary wiring. Coordinate dependency changes to `Cargo.toml` and `Cargo.lock`. The coordinator combines documentation and shortcut changes once per release.

## Shared engineering rules

- Make each action discoverable through F1 in its context, or through the startup screen for Clone. Preserve existing shortcuts. Keep new shortcuts local to the relevant mode until reviewed. Esc cancels before a write. Show what will change, including the target and any data loss.
- Use `Repo::cmd` in a repository and `GitCommand` during setup. Pass arguments individually. Keep full object IDs, refs and literal paths separate from display strings. Recheck the reviewed target and relevant repository state just before writing. If they changed, stop and offer a fresh review.
- Run reads through cancellable jobs and ignore stale results. Follow `Task` and `Msg` in `src/app.rs`. Bound large previews. Keep automatic startup, selection and ordinary refresh local. Contact remotes only through explicit user actions.
- Serialize writes. Follow `write_files` for local file operations and `run_foreground` for commands that can prompt or run hooks. Preserve console output, errors and terminal restoration. Refresh affected state after success or failure. Keep the existing recovery actions usable when Git pauses.
- Use `Fixture`, `until`, `key` and `render` from `src/tests.rs`. Exercise the UI and assert actual Git state in temporary repositories. Use local bare remotes for network scenarios. Cover cancellation, failed commands and stale selections where applicable. Check narrow and wide layouts.

### Checks for each handoff

Run the same checks as [CI](.github/workflows/ci.yml) and report any failures or skipped checks.

```sh
cargo +stable fmt --all -- --check
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable test --locked
```

The coordinator repeats these checks on the combined branch, exercises the release scenario below, checks the Linux, macOS and Windows build results, and updates [README.md](README.md), [SPEC.md](SPEC.md) and command help as appropriate. Confirm that every action remains reachable in a short terminal. Release tags trigger publishing in CI, so versioning and tagging are separate release steps.

## 0.3.0 · Everyday changes

### 3A Stash

**Build** a Changes action to save tracked edits with an optional message and an explicit choice to include untracked files. List stashes, inspect their files and patches, apply, pop and confirm drop. Show which edits will be saved. Recheck both the selected stash reference and its object ID before acting.

**Start in** `src/stash.rs`, `src/app/working_tree.rs` and a dedicated stash dialog. Reuse the patch preview where practical.

**Verify** staged and unstaged edits in the same file, untracked opt-in, an empty list and a stash added externally while the dialog is open. Apply keeps the entry. Successful pop removes it. A conflicting pop keeps it and shows conflicted files in Changes.

### 3B Amend

**Build** an Amend last commit action in Changes, including when nothing is staged. Prefill the full message, summarize staged content, identify the commit being replaced and warn about rewriting published history. Preserve the editable draft on failure.

**Start in** `Draft` in `src/changes.rs`, `draft_key` in `src/app/dialogs.rs` and `finish_change` in `src/app/working_tree.rs`. Keep ordinary commit behavior intact.

**Verify** message-only amend, amend with a partially staged file, a rejected hook, an unborn branch, a pending operation and a moved HEAD. Check the new commit's parents and tree, and verify that unstaged edits survive.

### 3C Rename branch

**Build** Rename local branch in both branch trees. Prefill the current name, validate the replacement and use Git's non-forcing rename. Keep the renamed row selected and refresh the header and tracking information. Leave published branch names alone.

**Start in** `BranchOp` in `src/branches.rs`, `src/branch_list.rs` and `BranchList::actions`.

**Verify** current and inactive branches, nested names, preserved upstream, name collisions, stale selection and Git refusing a rename. Remote rows have no local rename action.

### 3D Ignore files

**Build** an action on an untracked file or directory to preview and append an anchored literal pattern to the repository's root `.gitignore`. Preserve existing content and line endings. Leave the file on disk and the index unchanged.

**Start in** `src/ignore.rs` and `src/app/working_tree.rs`. Handle special pattern characters, duplicate rules, missing final newlines and a changed or symlinked destination safely.

**Verify** with `git check-ignore` that only the selected path or directory is covered. Include nested paths, spaces, wildcard characters, a similarly named sibling, cancellation and a file that became tracked before confirmation.

### 3E Clipboard

**Build** contextual copy actions for the full commit hash, branch name and repository-relative file path. Copy the underlying value even when the UI shortens it. Report success or an actionable clipboard error.

**Start in** `src/clipboard.rs` and `src/app/actions.rs`. Isolate platform access behind a small testable interface. Document the chosen Linux, macOS and Windows mechanisms and any runtime requirements.

**Verify** with a fake clipboard in CI. Check Unicode, spaces, truncated labels, remote branch names, absent clipboard support and values that cannot be represented faithfully. Copy leaves the selection, checkout and index unchanged.

**Release check for 0.3.0.** Ignore a generated file, stash unfinished work, rename a branch, amend a commit, copy its new hash and pop the stash. Compare the resulting files and commit with Git.

## 0.4.0 · Working with individual commits

### 4A Mixed reset

**Build** a third reset mode between Soft and Hard. Rename “Revert branch to this commit” to “Reset branch to this commit” throughout the UI. Explain what happens to HEAD, the index and working files for each choice. Keep Soft as the default and preserve the second confirmation for Hard.

**Start in** `src/reset.rs`, `src/branches.rs`, `src/app/dialogs.rs` and the reset dialog in `src/ui.rs`. Keep the existing ancestor and reviewed-tip checks.

**Verify** all three modes using distinct content in HEAD, the index and the working copy. Mixed moves HEAD and resets the index to the selected commit while preserving working files. Update the navigation tests in `src/tests/history_panes.rs` that currently reach Hard with one Down press.

### 4B Checkout commit

**Build** a History action to check out the exact selected commit in detached HEAD mode. Explain the detached state before switching. Keep the existing checkout of a containing branch's tip as a separate choice.

**Start in** `src/app/actions.rs` and `src/branches.rs`. Add a way to capture the selected commit's full ID and subject for 4D. Add exact-commit actions independently of the early returns in `commit_actions` and its asynchronous branch lookup.

**Verify** a non-tip commit, a branch tip, a search result and a commit on another branch. Check that the header updates, no branch moves, conflicting work blocks checkout and ordinary branch checkout still returns to an attached HEAD.

### 4C Cherry-pick

**Build** Cherry-pick onto the current branch from History. Show the source commit and destination branch and tip. Check that the destination is unchanged, clean and idle. For merge commits, require an explicit mainline parent or explain why the action is unavailable.

**Start in** a new `src/commit_action.rs` and `src/recovery.rs`. Provide 4E with a reusable target review and execution path through `Repo::run_integration_step`. Keep recovery in the existing `Sequence` implementation. Register the action separately from 4B's checkout logic.

**Verify** successful application from another branch, dirty or changed destination, empty pick and conflict. Reopen during the conflict, then test continue, skip and abort in separate fixtures. Use `src/tests/merge.rs` for the existing recovery pattern.

### 4D Branch from commit

**Requires 4B.** Add Create branch here to History. Use the reviewed commit as the starting point, accept a validated name and switch to the new local branch. Reuse 4B's selection and the existing branch creation dialog.

**Start in** `src/branches.rs` and `src/app/actions.rs`. Represent a commit explicitly so it cannot default to HEAD or the tip of a containing branch.

**Verify** creation from an older search result, from detached HEAD and from another branch's history. Assert the exact new tip, unchanged original branch and no automatic publication. Cover duplicate names and edits that prevent switching.

### 4E Revert commit

**Requires 4A and 4C.** Add Revert this commit to History. Preview the selected commit and destination. Use 4C's review and recovery path to create an inverse commit. Keep the file-level action in Changes independent.

**Start in** `src/commit_action.rs` and the History menu. Use the same explicit mainline handling as 4C. Confirm the prepared revert message before committing.

**Verify** reverting an older commit preserves subsequent unrelated work. The original tip must be the new commit's parent. Cover merge handling, a conflicting revert, restart, continue and abort. Confirm the reset and revert labels describe different effects.

**Release check for 0.4.0.** Check out an old commit, branch there, cherry-pick a change and revert it. Check the graph and file contents, then mixed-reset the disposable branch and inspect its index and working tree.

## 0.5.0 · Precise staging and investigation

### 5A Hunk selection

**Build** a mode in the Changes patch preview to navigate, stage, unstage and discard an individual hunk. Preview and confirm discards. Preserve file-level behavior outside that mode. Make unsupported cases explicit and leave full-file actions available.

**Start in** `src/patch_selection.rs`, `src/app/working_tree.rs` and the preview renderer. Use raw patch bytes. The current `Patch.lines` in `src/git.rs` expands tabs, sanitizes text and may be truncated. Keep the reviewed file, side and source version with the selection. Expose a checked patch application path for 5D.

**Verify** two separated hunks in the same file, partially staged edits, tabs, no final newline, stale contents and truncated previews. Inspect the index and disk separately after each operation. Reject unsafe overlaps or unsupported binary, rename and conflict cases without partial writes.

### 5B Compare revisions

**Build** actions in History and Branches to mark a base and compare it with another commit or branch. Label both endpoints and the direction, then show changed files and patches. Compare the two selected trees directly. Esc returns to the original selection.

**Start in** `Comparison`, `Repo::files` and `Repo::patch` in `src/git.rs`, plus `App::range` in `src/app.rs`. Own the comparison state and Files view integration. Preserve normal merge-parent selection and isolate comparisons from search filters.

**Verify** diverged branches, reversed endpoints, identical trees, renames, deleted files, binary files and a changed selection during loading. Compare output to Git's two-endpoint diff. HEAD, index and working files remain unchanged.

### 5C File history

**Build** Show file history on a tracked path in Changes or a historical file in History. Start from HEAD or the selected revision, follow renames and open the correct historical path for each change. Restore the original view and selection on return.

**Start in** `src/file_history.rs` and `src/app/history.rs`. Reuse paging and cancellation. Hand 5E a path paired with a revision and a navigation helper that locates a full commit ID beyond the loaded page. Generalize `locate_branch_tip` where useful.

**Verify** a renamed file with edits before and after the rename, deletion, unusual literal paths, multiple pages and cancelled reads. Preserve graph scope, search results and the existing branch-tip shortcut.

### 5D Line selection

**Requires 5A.** Extend the hunk mode to select a line or contiguous range of changed lines. Support stage, unstage and confirmed discard. Show the exact selected changes and retain surrounding context when building the patch.

**Start in** 5A's parser, selection state and checked application path. Keep whole-hunk controls usable. Never widen a failed partial operation to the entire file.

**Verify** choosing one change inside a multi-edit hunk, adjacent additions and deletions, repeated context, CRLF and missing final newline. Compare working bytes and staged content before and after. Invalid or stale selections must leave both untouched.

### 5E Blame

**Requires 5C.** Show line number, author, date and originating commit for a tracked file. Use the working copy in Changes and the selected revision in History. Allow a jump to the originating commit and a return to the same line.

**Start in** `src/blame.rs` and 5C's file and navigation helpers. Parse machine-readable blame output incrementally. Distinguish uncommitted lines and disable jumps on them.

**Verify** multiple authors, uncommitted edits, renamed paths, deleted historical files, a large file and cancellation. Check line attribution against Git and confirm that the jump leaves checkout unchanged.

**Release check for 0.5.0.** Stage one line, commit it, compare against the original branch, follow the file through a rename and use blame to locate the new commit. Confirm that the other edits remain unstaged.

## 0.6.0 · Repository setup and remotes

### 6A Remotes

**Build** a remote manager in Branches, available even with no configured remotes. List, add, rename, edit URLs and remove remotes. Show fetch and push destinations separately when they differ. Review affected tracking branches before removal. Keep all changes local to the repository.

**Start in** `src/remotes.rs`, `src/branches.rs`, `src/console.rs` and `src/process.rs`. The console currently logs command arguments. Provide shared URL handling for 6D and existing origin setup in `src/startup.rs`. Keep embedded credentials out of previews, transcripts and errors. Preserve SSH usernames and local paths.

**Verify** a first remote, two remotes, different push URLs, duplicate names, cancellation, stale configuration and removal. Check tracking rows, header and outgoing destination after changes. Use fake credentials to test redaction on success and failure.

### 6B Upstream

**Build** Set, Change and Unset upstream for a local branch. Support selecting a fetched remote branch in either branch tree. Show the old and new tracking relationship and refresh counts and destinations. Leave separately configured push settings intact.

**Start in** `src/branches.rs`, `src/branch_list.rs` and the tracking data in `src/git.rs`. Give 6E a reusable remote branch picker that returns a selection without changing configuration. Keep the write behind an explicit confirmation.

**Verify** setting, replacing and clearing tracking, differently named local and remote branches, a removed remote ref and a fork pulling from upstream while pushing to origin. Test with existing configured remotes independently of 6A.

### 6C Tags

**Build** a tag list and History actions to create lightweight or annotated tags on a reviewed commit, inspect the target, delete and push a selected tag to a named remote. Distinguish local deletion from remote deletion. Show the exact destination and confirm destructive actions.

**Start in** `src/tags.rs` and the History menu. Use full tag refs and distinguish an annotated tag object from its target commit. Reuse the reviewed remote deletion pattern in `src/branches.rs`. Keep normal branch pushes independent of tag publication.

**Verify** both tag kinds, duplicate names, a branch and tag with the same name, graph badges and a bare remote. A push sends only the selected tag. A remote tag changed since review must survive a stale deletion request.

### 6D Clone

**Requires 6A.** Offer Clone alongside initialization outside a repository. Collect a source and destination, preview the resolved path, run Git with terminal access for prompts and open the resulting working tree. Retain the initialization flow and avoid network access until confirmation.

**Start in** `src/startup.rs`, `src/ui/startup.rs` and `src/main.rs`. Reuse 6A's URL handling. Startup runs before the main input thread. Restore terminal state on every exit path and rediscover the repository at the chosen destination.

**Verify** a local bare source with commits, an empty source, a destination with spaces, a nonempty destination, cancellation and clone failure. Never remove pre-existing content during cleanup. Check the opened root, branch, remote and the absence of credentials in output.

### 6E Pull options

**Requires 6B.** Let the user review a source and choose merge, rebase or fast-forward only. Preselect the configured upstream and applicable pull strategy, falling back to the existing rebase behavior. Open the picker when tracking is absent. A one-time source must leave tracking unchanged.

**Start in** `PullSource` and `BranchSync` in `src/changes.rs`, `src/app/actions.rs` and the confirmation dialog. Reuse 6B's picker and the existing integration recovery flow. Preserve Sync's explicit pull-with-rebase then push behavior and its independent push destination.

**Verify** all strategies against local bare remotes, fast-forward refusal on divergence, one-time pull without an upstream, changed tracking during review and merge or rebase conflicts after reopening. Sync must stop before push when pull fails.

**Release check for 0.6.0.** Clone a local fork, add its upstream, change tracking, pull from upstream and push a single tag to origin. Verify remote refs, local tracking and the separate branch push destination.

## 0.7.0 · Usability and recovery

| Task | Acceptance check |
| --- | --- |
| 7A Searchable actions | Type to filter F1, keep shortcuts visible and include actions discovered after the menu opened. Enter on an empty list leaves the repository untouched. |
| 7B File finder | Fuzzy-find an unchanged tracked file, open its history, inspect blame and open the correct path in the editor. |
| 7C Restore a historical file | Preview the historical revision, destination and diff. Restore only that working file, preserving the index and unrelated edits. Refuse a stale overwrite. |
| 7D Reflog recovery | Find a commit lost after a reset and create a local branch at its exact ID without switching branches or disturbing staged or unstaged edits. |
| 7E Force push with lease | Review the destination and exact expected remote tip. Push only the selected branch with an explicit lease. Verify that a competing update blocks it, with no automatic retry or fallback to force. |

**Release check for 0.7.0.** Use the [usability and recovery scenario](SPEC.md#implementation-and-delivery) with a disposable local remote. Run the five corresponding test modules in `src/tests/` as part of the full suite.

## Backlog

Keep interactive rebase, inline conflict resolution, worktree management, submodules and bisect in the backlog for separate planning.
