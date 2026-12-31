# QA limitations — not proven (2026-12-31)
- No authenticated engine (codex unauth 401 loop; agy/opencode absent;
  gh unauth). Worker fixture work BLOCKED; mocks fault-injection only.
- No autonomous coordinator loop (manual assignment). Verifier gate checks evidence consistency
  (files changed, test rerun), not semantic correctness; a worker can
  change the wrong file and declare a weak test.
- Worktree merge needs git >=2.38 (merge-tree) + configured identity;
  snapshot caps 5k files/256MiB, non-UTF8 paths refused.
- Memory injection headless-only; interactive launch injects nothing.
- Herdr visual/keyboard BLOCKED headless; screenshot unimplemented.
- Windows/macOS CI-only; lock race narrowed (rename-claim window vs
  third entrant remains), PATHEXT fixed round3, Windows compile
  unproven until CI; no PDEATHSIG equivalent.
- Verifier has no task-start baseline: pre-existing dirty file +
  trivial test passes; PASS verdicts do not expire.
- Snapshot merge/remove TOCTOU vs active worker narrowed, not
  eliminated; old-format snapshot manifests miss mode-only changes.
- CLI principal=user: --approve/--yes are self-asserted flags, not
  per-agent authentication; malicious process as user can pass them.
- Pre-redaction memory DBs may hold plaintext secrets; rotate.
- VM numbers upper bounds; laptop idle target unmeasured; common-word
  FTS ~96-103ms@100k at exact-bm25 floor, add fsync floor OPEN.
- age backup now in CLI (backup --recipient / restore --identity);
  inbox no sender; MCP/messaging unwired; approval policy enforced
  only at launch, not inside engine runs; API engine text-only
  (no tool loop), provider E2E BLOCKED on credential; FTS keyword only
  (no fuzzy/phrase/supersede); interactive engine no controlling tty;
  mock-probe test flake under parallel load (pre-existing).

Laptop checklist: pull+build+measure.sh; init, set authenticated
engine, doctor, launch preview then --approve; authenticated run
capture JSONL + orphan check; gh auth + locus github; Herdr window
render/click/screenshot + dormant ps + reboot restore; age drill;
idle RAM/CPU vs target; Windows lock/PATHEXT if available.
