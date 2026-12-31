# Threat model (STRIDE + OWASP) — 2026-12-31

Assets: files/repos, memory.db, credentials, approvals,
verification records. Boundary honesty: engine with
workspace-write can do anything the user can in cwd; LOCUS gates
launch + completion recording, not engine syscalls. Native
terminal is the engine's.

| Threat | Mitigation | Residual |
|---|---|---|
| Spoofing | id charset, display-name control-char refusal, state derived from config | state.json forgeable by local writer; mods read-only |
| Tampering | home lock, atomic write, integrity check, restore safety backup, fake-schema rejection | home write access out of scope |
| Repudiation | verdict records, UNVERIFIED marking | unsigned records |
| Disclosure | namespace isolation, redaction, counts-not-content summary, prompt echo omission, API key stdin-only | provider sees injected memory by design |
| DoS | cap-2/budget/message/output caps, probe budgets, timeouts + group kill | FTS ~100ms@100k |
| Elevation | hard floor, single-use target grants, workers cannot hold approve, flag validation, no skip-permissions | 9/10 kinds no in-run enforcement |

OWASP: SQL bound params + FTS sanitizer; argv arrays (verify
test command explicit --approve); bounded TOML parser; terminal
escape cleaning; memory as delimited reference data, identity
delimiter unclosable by config; malicious skill = installed code
(no sandbox, stated); MCP not spawned (zero surface, zero
function); traversal/symlink fixes round 3, snapshot TOCTOU
narrowed; probe env allowlist drops secrets; grant replay/
race mutation-tested; PKL containment is convention not OS
boundary; external requests only engines/gh/configured HTTPS API;
supply chain SHA-pinned + audit + SBOM; coordinator launch also
needs --approve.

Open: in-run approval hooks, MCP sandbox, signed records,
Windows lock elimination, real-tokenizer budget check.
