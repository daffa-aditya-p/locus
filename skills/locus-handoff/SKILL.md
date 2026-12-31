---
name: locus-handoff
description: Checkpoint and handoff format for LOCUS agents. Use when finishing a subtask, hitting a blocker, pausing work, or passing work to another agent or back to Coordinator.
---

# LOCUS handoff

Every checkpoint, blocker report, and handoff uses this exact shape so Coordinator
can verify and relay without re-asking. Keep it short; link files instead of
pasting them.

## Format

```
## Checkpoint — <agent> / <task id>
Status: done | in-progress | blocked | waiting-approval
Objective: <one line, as assigned>
Done: <what actually changed or was produced, with file paths>
Evidence: <commands run + results, tests pass/fail counts, sources cited>
Not done / limits: <what is unverified, skipped, or out of scope>
Risks: <anything Coordinator or the user should know before relying on this>
Next: <the single next step and who owns it>
Needs decision: <approval or question for the user, with options, or "none">
```

## Rules

- `Status: done` only when acceptance criteria are met and evidence is in the
  checkpoint. "Should work" is `in-progress` with the missing check named.
- Evidence is exact: command, exit result, counts (`cargo test: 14 passed,
  0 failed`), file paths, source URLs with dates. No "tests pass" alone.
- Separate observed facts from inferences. Label estimates as estimates.
- Blocked means: what you tried (at least the approaches attempted), the exact
  error or missing input, and 2–3 options with your recommendation.
- `Needs decision` items are approval gates (see `locus-approval-gate`):
  state the exact action, target, and consequence. Do not proceed while waiting.
- Handoff to another worker goes through Coordinator unless Coordinator already approved
  direct exchange; either way the checkpoint is visible to Coordinator.
- Never include secrets, tokens, credentials, or PKL company data in a
  checkpoint. Reference where they live (env var name, vault, PKL workspace)
  instead.
- One checkpoint per milestone, not a stream of consciousness. If nothing
  changed since the last checkpoint, say so in one line.
