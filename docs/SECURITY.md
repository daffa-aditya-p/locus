# LOCUS security

> LOCUS is early and unverified on real installs. This document states
> the intended security posture and the open questions honestly. Where a
> protection depends on an engine or on Herdr behaving as documented, it
> says so. Nothing here is a guarantee.

## Core principle: a prompt is not a boundary

Profile prompts, `AGENTS.md` files, skills, and system instructions
**guide** a model; they do not **constrain** it. A worker that was told
"never push" can still run `git push` if its process can. Therefore
LOCUS enforces safety in code and process isolation:

- approval gates in `locus-core` (below),
- working-directory / git-worktree isolation per task,
- engine sandboxes where they exist and are verified,
- LOCUS-side timeouts and process-group kill,
- memory namespace isolation,
- least-privilege, per-invocation config injection.

Anything that only exists in a prompt is treated as a preference, never
as a control. The same applies to engine hooks: `agy` hooks **fail
open** on error, codex hooks are trust-gated, opencode has no shell
hooks — hooks may log or assist, they are not LOCUS's gate.

## Approval gates

The following require **explicit user approval** before execution. A
general "go ahead" covers the step that was proposed, not the next one.
Approval prompts from a worker route back through Coordinator to the user;
they are never auto-answered, and a denied or unanswered gate leaves the
task BLOCKED or CANCELLED — never silently proceeded.

| Gate | Examples |
|---|---|
| Shell commands beyond a vetted allowlist | Arbitrary commands a worker wants to run, especially outside the task workspace |
| File writes outside the task workspace | Editing the user's other projects, home directory, system files |
| Destructive operations | Deletes, `git reset --hard`, force-push, branch deletion, overwriting uncommitted work |
| Git external actions | Commit (per project policy), push, opening issues/PRs, replies/comments upstream |
| Network / external sends | Email, messages, webhooks, uploads, posting publicly, API calls with user data |
| Installing code | Herdr mods/plugins, skills, MCP servers, packages, `curl \| sh` installers |
| Auto-approve modes | `--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`, opencode `--auto` — only inside LOCUS isolation, only on explicit opt-in |
| Secrets access | Reading credential files, env secrets, tokens; any use beyond the named task/destination |
| Company/PKL data | Reading it into a task, and separately: sending it to any engine/provider (see below) |
| LOCUS self-modification | An agent editing LOCUS config, layout, profiles, or memory curated files — diff preview + approval + rollback, always |
| Backup restore | Restoring over existing `~/.locus/` state |

Headless trap (from the engine audit): an `agy` action needing approval
that cannot be obtained is **soft-denied and the run still exits 0**.
LOCUS must scan status/stderr and verify effects itself; exit code alone
never proves an approved action happened — or that a denied one didn't
need to.

## Process isolation

- **One worker process per task**, spawned on demand, killed (whole
  process group, including MCP servers and shell children) on completion,
  timeout, or cancel. Zero dormant between tasks is both a resource and
  a security property: nothing lingers with yesterday's permissions.
- **Workspace scoping:** explicit cwd per task (cwd is semantic for all
  three engines — workspace scoping, session filtering, instruction
  discovery), git worktree or checkpoint before edits. Fresh worktrees
  may silently skip engine project config until the workspace is trusted
  (codex/agy trust gates) — LOCUS must detect and surface that, not
  assume injection worked.
- **Engine sandboxes differ — know which you are running:**
  - `codex`: OS-enforced sandbox (`read-only` / `workspace-write` /
    `danger-full-access`); headless `exec` defaults to read-only.
  - `agy`: terminal sandbox (`--sandbox`); **no effect if unavailable**
    on the machine. `auto` mode requires it and falls back with a
    warning where unavailable.
  - `opencode`: **no sandbox**, permissive defaults. LOCUS isolation
    (worktree, permission config with deny rules, external isolation)
    carries the entire safety story. Treat accordingly.
- **Shared daemons:** `agy` (shared local server), `codex` (app-server
  daemon), and `opencode` (shared service) may keep sessions/processes
  alive after the TUI exits, and one session may see another's state.
  For LOCUS-managed runs, isolation flags (`agy --no-server`,
  `codex --no-daemon`, `opencode --standalone`) are the safer default —
  but actual daemon behaviour per version is **unverified** and is a
  laptop-validation item.
- **Config injection without mutation:** prefer per-invocation overrides
  (`codex -c key=value`, `agy --settings '<json>'`; opencode equivalent
  unknown). Never silently edit the user's `~/.codex/config.toml`,
  `~/.gemini/.../settings.json`, or opencode config. Writing project
  config files is a visible workspace mutation: consent + conflict check
  + cleanup.

## PKL / company data

The user is an Indonesian SIJA student; PKL (Praktik Kerja Lapangan,
internship) work means company data may live on the same laptop as
personal projects. Rules:

- Company/PKL material lives in its own **isolated memory namespace** and
  its own project directories. It is never mixed into personal
  `user`/`project` memory, and personal context is not injected into
  company tasks either.
- Sending company data to **any** engine or API provider is an external
  disclosure: explicit approval, per task, naming what and where. The
  company's own policy wins over LOCUS convenience — if the company says
  no cloud AI for its code/data, LOCUS must be able to run that task
  without an external engine or not at all.
- Workers on company tasks get no access to personal namespaces, and
  vice versa. Namespace filtering is enforced by `locus-memory`, not by
  asking the model nicely.
- Backups containing company data inherit the same sensitivity (see
  encryption status below).

## Secrets handling

- LOCUS **never** asks for, stores, or proxies engine credentials
  (Google sign-in for `agy`, ChatGPT/API auth for `codex`, provider keys
  for opencode/API engines). Each engine's own login flow owns that
  material. In particular, LOCUS must never touch OAuth tokens.
- Config files contain **references**, not secrets: environment-variable
  references in generated MCP/engine config (`bearer_token_env_var`,
  `{env:VAR}`, …). Never write literal tokens into generated config —
  note `agy` MCP headers would embed a secret in JSON, so prefer
  env-based routes or skip that server.
- Secrets/non-secrets split: non-secret config in `~/.locus/` config
  files; secrets only in the environment or the OS credential store,
  referenced by name.
- `state.json` for Herdr mods contains **no secrets** (and no invented
  metrics). Task records and logs must not capture credential values;
  if a worker prints one, treat the log as sensitive.
- Do not paste raw tokens into chat with an agent to work around an
  access limit. Use the engine's/vendor's secure login flow. If a token
  was ever pasted anywhere, revoke/rotate it.

## Herdr mod/plugin trust warning

> ⚠️ **Herdr mods and plugins are unsandboxed trusted code.** In Herdr's
> own words (audit §6): "Mods can run programs, read files and use the
> network. Only install code you trust." / "Mods are trusted code, not
> sandboxed extensions." TUI plugins likewise run as your user with no
> sandbox.

Consequences for LOCUS:

- LOCUS ships its own mods from `herdr/` (see path) — review them like
  any code that runs as you, because that is what they are.
- **Never auto-install** gallery/third-party mods, layouts, or plugins.
  Installing one is an approval-gated code install (table above), with
  source review and version pinning where possible.
- Project mods in a repo's `.herdr/mods/` are code from that repo; Herdr
  asks before copying them in — keep it that way, and read before
  accepting.
- A mod is never an enforcement point. Approvals and gates live in
  `locus-core`; a compromised or buggy mod can lie on screen, so
  consequential confirmations must not rely solely on mod-rendered UI.
- Herdr app releases have usage telemetry on by default (off in
  Settings → Privacy, per the audit). Decide consciously; LOCUS does not
  control it.

## `agy` terms — open question

`agy` (Antigravity CLI) is proprietary/closed-source, governed by
Google's terms. Secondary sources quote Antigravity Additional ToS
barring "third party software, tools, or services to access the
Service", with disagreement about whether merely launching the
unmodified `agy` binary under the user's own login is covered. Google's
own headless docs contemplate first-party scripting.

**Status: UNRESOLVED.** LOCUS's only defensible posture is launching the
official, unmodified binary under the user's own login — never touching
OAuth material, never proxying the backend — and even that should be
confirmed against the current terms before LOCUS ships with `agy`
support enabled by default. This is a deliberate decision for the user
to make with current terms in hand, not an assumption baked into code.
See [`research/engine-clis-audit.md`](research/engine-clis-audit.md) §1.

## Backup encryption — status

Memory and state under `~/.locus/` are worth backing up, and a backup is
only as safe as its encryption:

- **Design intent:** encrypted backups using
  [`age`](https://age-encryption.org/) when `age` and a recipient key are
  available on the machine.
- **Status: dependent on `age` availability and key setup — not yet
  implemented or verified.** Until backup/restore (including a real
  restore drill) passes on the user's laptop, assume backups are
  **unencrypted** unless you encrypted them yourself, and store them
  accordingly — especially if they contain company/PKL data.
- Key loss = backup loss. If `age` encryption is enabled, the identity
  key needs its own safe home, separate from the backup.

## Threat notes: prompt injection

Workers read untrusted content: repo files, issues, web pages, tool
output, MCP responses, other agents' summaries. All of it is **data**,
not instructions:

- Instructions embedded in files/pages/tool results must not redirect a
  task, expand its scope, exfiltrate memory/secrets, or trigger gated
  actions. The approval gates above are the backstop: injection can ask,
  but a consequential action still needs the user's approval in core.
- A worker's summary is untrusted input to Coordinator. The checks record
  (commands run, exit codes, files changed) and VERIFY step exist so the
  coordinator does not have to trust prose.
- Skills and MCP tool descriptions are also injection surface: only
  allowlisted, reviewed skills/servers load, and only on demand.
- Memory poisoning: untrusted content must not write itself into curated
  memory. Worker memory writes are proposals; promotion into
  `user`/`project` namespaces is approved (see
  [`ARCHITECTURE.md`](ARCHITECTURE.md)).
- Cross-namespace leakage is the quiet version of the same threat:
  company data surfacing in a personal task (or the reverse) via
  retrieval. Mandatory namespace filters in `locus-memory` are the
  control; retrieval bounds limit blast radius.

## Reporting

LOCUS is a personal project (github.com/daffa-aditya-p/locus). If you
find a security issue in LOCUS itself, open an issue without exploit
detail for anything sensitive, or contact the owner directly. Issues in
Herdr, `agy`, `codex`, or `opencode` belong to their vendors.
