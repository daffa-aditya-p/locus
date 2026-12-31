# QA bugs — 2026-12-31 massive QA

Baseline `d214685` (116 tests). P0 security/data-loss/core-promise,
P3 cosmetic/design. Status FIXED / PARTIAL / OPEN.

## Security / approval
| ID | Sev | Bug | Status |
|---|---|---|---|
| QA-SEC-01 | P0 | `require_approval=[]` → Allow all 10 sensitive kinds | FIXED hard floor + normalization |
| QA-SEC-07 | P0 | launch never called ApprovalPolicy; no cap, inherited cwd, sandbox Inherit | FIXED `--approve` required worker+coordinator, single-use grant bound agent+chain+cwd+sandbox, explicit sandbox (codex -s workspace-write/read-only, agy --sandbox, opencode labelled NO sandbox), `--cwd`, summary reprinted |
| QA-SEC-02 | P1 | approval replayable/retargetable | FIXED ApprovalGrant expiry/single-use/wrong-target burns/revoke |
| QA-SEC-03 | P1 | cap=999999, huge budgets accepted | FIXED cap hard 1..=2, core≤8192, retrieved≤16384, messages≤10000, agents≤64, config≤256KiB |
| QA-SEC-04 | P1 | agent id `../evil`, worker namespace michie/global | FIXED charset + own-namespace |
| QA-SEC-05 | P1 | engine=/bin/sh, worker approve permission | FIXED allowlist, no worker approve |
| QA-SEC-08 | P1 | memory pinned/export/restore any namespace no approval | FIXED CLI: search scope explicit, restore --yes+safety backup, pinned --yes. Residual: CLI principal=user, no per-agent auth |
| QA-SEC-09/REV-04 | P1/P2 | restore malicious trigger/view/expression-index/generated-column | FIXED exact schema validation |
| QA-SEC-10 | P2 | MCP env-key TOML injection, dup/invalid MCP, literal bearer | FIXED |
| QA-SEC-11 | P2 | symlink atomic_write, predictable tmp, no modes | FIXED refuse symlink, tmp 0600, home 0700 (unix) |
| QA-SEC-12 | P2 | ANSI/OSC titles printed raw | FIXED strip on print |
| QA-SEC-13 | P2 | model/session/prompt flag injection | FIXED drop dash values, codex `--` verified real, opencode warning |
| QA-SEC-06 | P2 | TOML unbounded/quadratic | FIXED limits + linear scan |

Attacks FAILED (verified): prompt-injection→policy no path; shell
metachars inert (argv spawn); duplicate TOML keys error; deep nesting
error; retrieval namespace filter; no git-push/send path in LOCUS.

## Agentic / CLI
| ID | Sev | Bug | Status |
|---|---|---|---|
| QA-AG-01/REV-03 | P1 | cap-2 unenforced at launch, status lied; split-brain in_progress vs live launch | FIXED flock slots + unified accounting dedup bound task |
| QA-AG-09/REL-02/REV-01 | P1 | kill locus → engine orphan (headless + interactive) | FIXED unix PDEATHSIG+watchdog both modes; Windows best-effort; setsid grandchild residual; interactive engine has no controlling tty (/dev/tty fails) |
| QA-AG-10 | P1 | no depends/start, launch unbound | FIXED --depends persisted, task start, launch --task |
| QA-AG-11 | P2 | false done summary accepted | FIXED `locus verify` evidence gate: claimed files must be git-changed (weak existence check non-git), declared test re-run by verifier (--approve gated, argv/no-shell, minimized env, timeout kill), verdicts in verifications.toml, `task done` refused without latest PASS unless --force-unverified (summary marked UNVERIFIED:); semantic correctness still unverified |
| QA-AG-02/03 | P2 | extra args/duplicate flags ignored | FIXED exit 2 |
| QA-AG-04/05/06 | P2 | ghost namespaces, read creates db, --home false success | FIXED |
| QA-AG-07 | P2 | broken-pipe panic | FIXED SIG_DFL |
| QA-AG-08 | P2 | README/INSTALL flow broken/stale | FIXED docs |
| QA-AG-12 | P3 | inbox no sender; search default all ns | search FIXED; sender OPEN |
| QA-REV-05 | P2 | tasks/inbox wrong-type silently empty then overwritten | FIXED corrupt error, file untouched, doctor BROKEN |
| QA-REV-06 | P2 | --timeout u64::MAX panic after spawn | FIXED ≤86400 usage error + engine clamp |
| QA-REV-07 | P2 | approve not bound to preview | PARTIAL summary reprinted; --approve self-asserted flag, not user auth |

## Core / concurrency
QA-CORE-01..09 FIXED: dependency-gate bypass, cancel→complete,
completion resurrection (explicit Task.completed, breaking struct
literal API), insert bypass, duplicate-open, cubic insert
97.5s→0.19s@2000, coordinator normalization, message 64KiB cap,
dep validation/token saturating. Property 12k ops pass;
multi-process 50/50. CORE-X1 same-repo isolation FIXED round3: per-task git worktree
(branch locus/<task>, merge-back --approve with merge-tree conflict
pre-check, source untouched on conflict) or bounded snapshot fallback
for non-git dirs (5k files/256MiB cap, SHA-256 manifest, two-sided
conflict refusal); `launch --isolate` (requires --task, created only
after approval). Over-cap tasks.toml brick FIXED self-repair.

## Memory
| ID | Sev | Bug | Status |
|---|---|---|---|
| QA-MEM-01 | P1 | export_core 10066 tokens vs 2048 | FIXED 2048/4096 whole-entry flagged |
| QA-MEM-02/REV-02 | P1 | secrets plaintext; redaction missed AWS_/OPENAI_ env, JSON, URL userinfo, JWT, Basic, sk_live, ASIA, unicode İ/K index bug | FIXED rewritten ASCII-scan redaction, raw-DB test 20 formats; old DBs not scrubbed |
| QA-MEM-03 | P1 | fake-schema restore destroyed live DB | FIXED validate+temp-rename |
| QA-MEM-04..10 | P2/P3 | silent truncation, consolidate trust, external pin, import partial, ns mismatch, emoji tokens, long query token | FIXED |
| QA-MEM-11 | P2 | insert 590/s; common-word 100k p50 162ms | PARTIAL add_batch 10779/s; round3 two-phase search (rank ids, snippet only top-k) + cache/mmap pragmas: 109→96-103ms p50 same-corpus A/B, exact-bm25 floor ~90-96ms over 90k matches; detail=column/covering-index/UNINDEXED measured worse, schema unchanged. Below floor needs approximate ranking (rejected) |
| QA-MEM-12/14 | P3 | phrase=OR, no fuzzy, contradiction older wins, giant entry skipped | OPEN/PARTIAL design |
| QA-MEM-13 | P3 | by-id no namespace check | FIXED *_in API, old API trusted-only documented |

## Engine
QA-ENG-01/02 orphan grandchild FIXED; 04/05 fallback dup/circular
FIXED; 06 probe trusts failed output FIXED; 10 soft-deny verdict
FIXED; 09 parser strictness FIXED (fuzz no panics); 11 env keys
FIXED; cancel token + parser error caps FIXED. Real codex unauth:
401 reconnect loop, no fail-fast. Authenticated BLOCKED.

## Herdr / CI / cross-platform
QA-HER-01 schema999/future-ts FIXED; 02 inspector wrong agent FIXED;
03-07 install/measure/shellcheck FIXED; 08/09 CI assets job, SHA pins,
cache split, persist-credentials false, space/unicode smoke FIXED
(not yet run on GitHub); 10 docs FIXED. Round3: Windows lock stale-claim race NARROWED (atomic rename claim +
ownership token, content+mtime verify, restore on mismatch; drop
removes only own token incl. worker slots; review-fix: pid locks
never age-broken — only proven-dead pid via CSV tasklist, inconclusive
waits; rename window vs third entrant remains), PATHEXT FIXED (env order
parsed, .com, spawn resolves .cmd/.bat shims; empty PATH entry not
cwd, deliberate). Not yet compile-proven on Windows (no target in VM;
CI is the proof). OPEN: mods hardcode ~/.locus; memory find_age still
hardcoded ext list. Herdr real headless
VERIFIED; screenshot BLOCKED.

## Reliability / performance
REL-01 restore atomic FIXED; 03 restore overwrite FIXED; 04 backup
0-byte brick FIXED; 06 read-only PARTIAL (memory search/export still
exit 1, no read-only open); 07/08 doctor/config honesty FIXED;
09/10 state-dir/tmp FIXED, fsync PARTIAL; 11 age CLI OPEN;
PERF-01 quadratic task FIXED O(n); PERF-02 sequential 30s timeouts FIXED round3 (probe_all parallel,
per-engine total budget, launch --timeout = probe+run total, github
pr/issue parallel; doctor hang 30.1→5.1s measured); PERF-03 memory open 21.6→2.2ms PARTIAL fsync floor.

## Reviewer P3 debt (OPEN)
REV-08 duplicate-open manual edit startable; core pub-field fake
completed; REV-09 --help substring lock skip, init/github unlocked;
REV-10 --all-namespaces misses workspace:*/removed agents, config
typo keys silent; budget config wired to export-core + launch round3;
REV-11 watchdog pid-reuse window, close() to OPEN_MAX;
REV-12 backup rename fallback race, atomic_write no dir fsync.
