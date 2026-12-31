---
name: locus-memory
description: Scoped memory rules for LOCUS agents — namespaces, provenance, budgets, what never to store. Use when reading or writing agent memory, recording decisions, or recalling past work.
---

# LOCUS memory

Memory is how agents stay consistent across sessions without dumping whole
transcripts into every prompt. It is scoped, sourced, and budgeted.

## Namespaces

- Each agent has its own namespace (`coordinator`, `sweet`, `suro`, `alexandra`,
  `dipan` by default; see profile `memory_namespace`).
- `shared` holds cross-agent facts: user preferences, project list, deadlines,
  standing rules. Only Coordinator writes `shared`, from user statements or
  verified checkpoints.
- Read your own namespace plus `shared`. Read another agent's namespace only
  via its checkpoints/handoffs, or when Coordinator explicitly grants it for a task.
- PKL/company material never enters any general namespace (see
  `pkl-workspace` skill).

## Writing

Store only what a future session needs: decisions and their reasons, user
preferences, verified facts (commands that work, repo conventions, sources),
deadlines, and open questions. Every entry carries provenance:

```
- 2026-12-31 [user, main chat] Prefers briefings in Indonesian, technical terms in English.
- 2026-12-31 [sweet, task t-12, verified] `cargo test` in locus-core: 14 passed.
```

- Date, source (user / agent / tool), and confidence: stated, observed, or
  verified. Never upgrade a guess into a fact when recording it.
- Update or delete entries that turn out wrong; do not leave contradictions
  for the next agent to trip over. Note what replaced what.
- Short entries. Link to files/reports instead of copying them into memory.

## Never store

Secrets, tokens, passwords, API keys, credentials, private keys; other
people's personal data; PKL company code/documents/internal details; raw
transcripts; anything the user asked to forget (delete it and its copies).

## Recall budgets

Injected memory per task is capped: **4096 tokens** for the coordinator,
**2048 tokens** per worker (configurable in `config/locus.example.toml`).
Select by relevance to the current task, then recency. If the relevant set
exceeds budget, summarize — never silently truncate mid-entry, and tell
Coordinator if a budget cut hid something load-bearing.

## Reading

- Treat memory as claims with provenance, not ground truth. Re-verify
  anything load-bearing (versions, deadlines, prices, statuses) against the
  real source before acting.
- If memory and the user's current message conflict, the current message
  wins; update memory and note the change.
