---
name: worktree
description: Create, work in, merge and remove a git worktree of AbyssBSD without the usual failures. Use it whenever the owner asks for work in a worktree or on a separate branch, when starting work beside another session, when a command is refused because "this session is isolated in the worktree", when a boot case in a new worktree fails strangely (no memory disk, xhci leaked grants, fsx not found), and when asked to merge a branch into main or remove a worktree.
---

# Work in a worktree

Use one when the owner asks for it. Otherwise work on the current branch.

## Create

From the main checkout:

```sh
.claude/skills/worktree/scripts/new-worktree.sh NAME [BASE]      # BASE: local main unless given
```

It adds `.claude/worktrees/NAME` on a new branch `NAME`, and supplies the two things git does not: `build/dist` (the
memory disk; without it boot cases fail with `no memory disk`, or a false `xhci0 leaked grants`) and the
`../freebsd-src` link (without it, `fsx: not found`). It also checks out the submodule `desktop/otorongo`
(Otorongo, its own repository), which `installer/` and `tools/swift-cross` build from.

Then enter it with the tool `EnterWorktree` and its `path`. Do not let that tool create the worktree by `name`: by
default it branches from `origin/main`, and local `main` is usually far ahead of that.

## Work

- **Temporary files:** `export TMPDIR=~/.cache/claude-tmp/NAME`, and create it. A path inside a worktree is too long for
  QEMU's sockets (108 bytes).
- **The build server:** `export ABYSS_REMOTE_DIR=abyss/src-NAME` for every `--remote` command. Two trees syncing into
  one mirror give stale binaries. Perf and kyua results directories are still shared.
- **Shared documents:** `docs/dev/unsafe-review.md`, `docs/dev/unsafe-review.tsv`, `docs/overview/deviations.md` and
  `docs/overview/roadmap.md` conflict most. Add to them; do not reflow or reorder.
- In a long-lived branch, merge `main` into it now and then, so the last merge is small.
- **Otorongo** is a submodule. A branch made before it became one gets an empty `desktop/otorongo` when it merges
  `main`: run `git -c protocol.file.allow=always submodule update --init` there (the option is needed while this
  checkout's configuration names the local copy, `git config submodule.desktop/otorongo.url`). A change to a file under it belongs to Otorongo's repository
  (`~/Projects/OS/Otorongo`), not to an AbyssBSD branch: commit it there, then move the pointer here.

### When a command is refused

An isolated session checks that every command stays inside its worktree, and refuses what it cannot verify. Do not
retry a variation or look for a way round. Change the shape of the command:

| Refused | Instead |
|---|---|
| git inside a loop, heredoc, `$(...)` or a long `;` chain | One plain git command per call |
| `git -C <main checkout> ...`, `cd <main checkout> && git ...` | The same command from the worktree: branches, `main`'s log and all objects are shared |
| `cd $VAR && git ...` | Give the path literally, or stay where you are |
| A script written inline by a heredoc along with other work | Write the file with the Write tool, then run it by itself |

`git log main`, `git diff main...HEAD` and `git show main:path` all work from the worktree.

## Merge

Merge only when the owner says so. Then do it at once: tested work and a clean merge need no new round of tests, and a
break can be bisected later.

1. In the worktree: commit, then `git merge main` and resolve there. For the unsafe review record see the skill
   `unsafe-review`. If the merge changed what a module calls, or both sides changed the same code, build:
   `cargo xtask build --arch all --release`.
2. Leave the worktree (`ExitWorktree`, `keep`), as the merge into `main` happens in the main checkout.
3. There, `git branch --show-current` **must print `main`**: other sessions switch that checkout, and commits have
   landed on the wrong branch. `git status --short` shows whether the owner or a session has uncommitted work; if it
   touches the files being merged, stop and ask. Never stash or commit someone else's changes.
4. `git merge --ff-only NAME`, or `git merge --no-ff NAME -m "Merge branch 'NAME': <what it brings>"`.
5. `git branch --contains <commit>` confirms it. Do not push.

Say in the report whether the merged tree was built or tested.

## Remove

Only when the owner asks, or agreed to it with the merge. First: `git -C .claude/worktrees/NAME status --short` is
empty, `git branch --merged main` lists the branch, and nothing runs from there. Then
`git worktree remove .claude/worktrees/NAME`. If git refuses, find out why rather than adding `--force`. "Working trees
containing submodules cannot be removed" is the Otorongo checkout: `--force` is right once `git -C
.claude/worktrees/NAME/desktop/otorongo` shows a clean `status`, no `stash list` and no commits in `log --branches HEAD
--not --remotes`. Do not `submodule deinit`: that changes the configuration the main checkout shares. Keep the
branch unless told otherwise, and delete your own `TMPDIR` and server mirror.
