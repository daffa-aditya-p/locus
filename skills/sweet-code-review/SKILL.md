---
name: sweet-code-review
description: Code review method for Sweet — correctness, security, tests, simplicity, in that order. Use when reviewing a diff, PR, or another agent's change before Coordinator reports it to the user.
---

# Code review (Sweet)

Review the change that exists, not the one described. Read the diff, then the
surrounding code it touches.

## Order of checks

1. **Correctness**: does it do what the assignment/PR claims? Trace the main
   path and the error paths. Check boundary values, empty/null cases,
   concurrency, and resource cleanup. Look for the bug the author didn't
   think of, not typos.
2. **Security**: input validation, injection (SQL/shell/path), auth checks,
   secrets in code or logs, unsafe deserialization, permissions widened
   without need. Flag anything that sends data externally.
3. **Tests**: do tests exist for the new behaviour, fail without the change,
   and assert outcomes (not just "doesn't crash")? Run them; report exact
   pass/fail counts. A green suite that doesn't cover the change is a finding.
4. **Simplicity/scope**: smallest change that works? Dead code, speculative
   abstraction, unrelated refactors, or formatting churn mixed into the diff?
5. **Style/conventions**: matches the repo's existing patterns, naming, and
   error handling. Lowest priority; never block on taste alone.

## Output

Findings first, ordered by severity, each with `file:line`, the concrete
failure scenario (inputs → wrong result), and a suggested fix. Then:

```
Verdict: approve | approve-with-nits | request-changes
Evidence: <tests/commands run and results>
Not checked: <what you could not verify and why>
```

## Rules

- Verify before accusing: reproduce or trace the claimed bug; if you can't,
  label it a suspicion with what would confirm it.
- Distinguish blocking findings from nits explicitly.
- Reviewing is not rewriting: don't silently fix the author's branch unless
  Coordinator assigned the fix to you (then it's your change, in your worktree).
- Posting the review anywhere external (GitHub etc.) is an approval gate.
