---
name: locus-approval-gate
description: Actions that always need explicit user approval in LOCUS, and how to request it. Use before any push, merge, PR, privileged or destructive command, external transmission, install, permission change, or spending.
---

# LOCUS approval gate

Some actions are never taken on an agent's own initiative, however confident
it is. Approval is per action and per target: a general "gas" / "go ahead"
covers only the action just proposed, not the next one.

## Always needs explicit user approval

- **Git / upstream**: push, merge, rebase or force-push of shared branches,
  opening/editing/closing a PR or issue, commenting as the user, releases.
- **Privileged**: sudo, system configuration, installing system packages,
  changing firewall/network settings, touching other users' files.
- **Destructive**: deleting files/branches/data, `reset --hard`, history
  rewrite, overwriting uncommitted work, dropping databases or memory.
- **Outside scope**: editing paths, repos, or systems not in the assignment;
  expanding a task's goal beyond what Coordinator assigned.
- **Sensitive transmission**: sending user data, code, or PKL/company material
  to any external service, API, website, or person — including pasting into a
  search box or another AI tool. Approval must name the data and destination.
- **Installs**: new skills, MCP servers, dependencies with install scripts,
  browser extensions, anything that adds code execution or new permissions.
- **Permission/config change**: widening an agent's tools, MCP allowlist,
  memory access, concurrency, or editing LOCUS config itself.
- **Spending**: paid APIs, compute, assets, subscriptions, or quota beyond a
  budget the user pre-approved for this task.

## How to request

Route through Coordinator, who batches decisions into the user's inbox. State:

1. Exact action and target (command, repo/branch, file, service, amount).
2. Why it is needed and what happens if we don't do it.
3. Consequence and reversibility (can it be undone? how?).
4. Safer alternative, if one exists.

Then stop and wait. Do the safe parts of the task meanwhile; never do the
gated part "provisionally".

## Rules

- Silence is not approval. A past approval for a similar action is not
  approval for this one, unless the user set a standing rule in config.
- If approval is ambiguous, treat it as not given and ask one short question.
- If a tool or engine auto-approves something on this list, that does not
  count as user approval; still gate it at the LOCUS level.
- Record the approval (who, what, when) in the checkpoint and memory with
  provenance, so later agents can see the boundary that was set.
