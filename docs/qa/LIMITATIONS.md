# QA limitations — not proven (2026-12-31)
- No authenticated engine (codex unauth 401 loop; agy/opencode absent;
  gh unauth). Worker fixture work BLOCKED; mocks fault-injection only.
- No autonomous Michie; false done-summary accepted (no verifier).
- Same-repo workers share cwd, no worktree/snapshot isolation.
- Memory budgets not wired into launch prompt (retrieve_for unused by CLI).
- Herdr visual/keyboard BLOCKED headless; screenshot unimplemented.
- Windows/macOS CI-only; Windows lock race, PATHEXT, no PDEATHSIG
  equivalent; new CI jobs not yet run on GitHub.
- CLI principal=user: --approve/--yes are self-asserted flags, not
  per-agent authentication; malicious process as user can pass them.
- Pre-redaction memory DBs may hold plaintext secrets; rotate.
- VM numbers upper bounds; laptop idle target unmeasured; common-word
  FTS 162ms@100k, sequential probe timeouts, add fsync floor OPEN.
- age backup API-only (no CLI); inbox no sender; FTS keyword only
  (no fuzzy/phrase/supersede); interactive engine no controlling tty;
  mock-probe test flake under parallel load (pre-existing).

Laptop checklist: pull+build+measure.sh; init, set authenticated
engine, doctor, launch preview then --approve; authenticated run
capture JSONL + orphan check; gh auth + locus github; Herdr window
render/click/screenshot + dormant ps + reboot restore; age drill;
idle RAM/CPU vs target; Windows lock/PATHEXT if available.
