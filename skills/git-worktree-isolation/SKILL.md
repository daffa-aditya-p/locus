---
name: git-worktree-isolation
description: Isolate parallel code work in separate git worktrees so LOCUS workers never collide. Use when two agents may touch the same repo, or when experimenting without disturbing the user's working tree.
---

# Git worktree isolation

One worker, one worktree, one branch. The user's main working tree is never
an agent's scratch space.

## Setup

```bash
git -C <repo> worktree add ../<repo>-wt-<agent>-<task> -b locus/<agent>/<task-slug> <base-ref>
```

- Base ref is explicit (branch or commit Coordinator named), never assumed `HEAD`
  if the user's tree is dirty or mid-work.
- Branch name: `locus/<agent-id>/<task-slug>`. One branch per subtask.
- Check `git status` in the main tree first; if the user has uncommitted
  changes in files you need, stop and ask Coordinator — do not stash or reset
  their work.

## Working rules

- Edit, build, and test only inside your worktree. No two agents share a
  worktree; if a second agent needs the same files, Coordinator re-plans the split.
- Commit locally only if the assignment allows it; message follows repo
  convention. Push, merge, and PR are approval gates
  (`locus-approval-gate`) — always.
- Keep the diff scoped to the assignment. Unrelated fixes get noted in the
  checkpoint, not folded in.
- If the base branch moves and you need it, merge/rebase only as Coordinator
  directs; report conflicts with the exact files instead of resolving
  creatively in code you don't own.

## Handoff and cleanup

- Checkpoint lists: worktree path, branch, base ref, commits made, files
  changed, test evidence, and whether the branch is ready for user review.
- Cleanup (`git worktree remove`, branch deletion) is destructive: only after
  the user has merged or explicitly discarded the work, and with approval.
  Never `git worktree remove --force` a tree with uncommitted changes.
- Experiments that fail still get a checkpoint saying what was tried; the
  worktree can then be discarded by decision, not by silence.
