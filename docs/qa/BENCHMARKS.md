# QA benchmarks — 2026-12-31 (VM upper bounds, not laptop)
VM Ubuntu 24.04.5, ~1.5 vCPU shared, parallel agents during some runs.
CLI numbers are NOT app/Herdr RSS; idle 30-100MB/<1% target UNMEASURED.

CLI release median20 wait4: binary 2,996,728B; version 1.61ms;
status 3.61ms; doctor 3.72ms PATH-empty / 36.9ms real (probes codex);
peak RSS clean ~10.7MiB (doctor 24.6 incl probe child); soak 60s
6073 status+state pairs 0 errors RSS 14.9-15.0MiB; FDs 4->4.

Task scaling: before status 7.1s@10k add 21.5s@10k; after O(n)
debug fixture status 3.33->0.55s add 9.37->0.56s (linear TOML parse
remainder). state.json 130KB@1k, 1.31MB@10k tasks.

Memory corpus release: 100/1k/10k/100k correctness 200/200 each;
insert ~590-658/s single, add_batch 10,779/s; DB 632B/entry@100k
(63.2MB); unique search p50 0.11/0.13/0.14/2.16ms; common-word p50
0.30/1.08/10.9/161.9ms (bm25 worst case, OPEN); retrieve_for@100k
272ms. Memory open 21.6->2.2ms.

Core: 2000 chain insert 97.5s->0.19s; property 12k ops; flood 10k
ordered; lifecycle 1000 cycles dormant 0 slots.
Timeouts round3 FIXED: parallel probe_all, per-engine total budget,
launch --timeout = probe+run. Measured fake-hang: doctor 30.06→5.11s,
launch --timeout 5: 15→5.09s, github 30→15.02s.
FTS round3: two-phase search; same-corpus 100k common-word p50
109.3→96-103ms (old-SQL A/B in-process 101-110ms), retrieve_for
109.7→96-103ms; exact bm25 floor ~90-96ms over 90k matches.
