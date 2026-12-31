# Engine CLIs audit — `agy`, `codex`, `opencode`

Date: 2026-12-31 (Asia/Jakarta)
Scope: research notes for LOCUS adapters. No agent CLI was run interactively,
no credentials were used, nothing was committed or pushed.

## Method and honesty rules

- Local check: `which agy codex opencode` → only
  `/opt/hatch-image/bin/codex` was found. `agy` and `opencode` are **absent
  locally**, so every `agy`/`opencode` claim below is documentation-only and
  **not locally verified**.
- Codex local binary: `codex-cli 0.164.0-alpha.9`. Only `--version` and
  `--help` (top-level and subcommands `exec`, `exec resume`, `resume`,
  `fork`, `mcp`, `mcp add`, `login`, `sandbox`, `features`) were run.
  Local help is authoritative for *that alpha build*; it is older than the
  public docs (which already describe 0.175/0.176 behaviour), so docs and
  local help are labelled separately where they differ.
- Sources are official vendor docs/repos unless explicitly marked
  "secondary". URLs are cited inline.
- **UNKNOWN** means: not found in official docs consulted, or docs conflict.
  Do not code against an UNKNOWN without a live probe on a real install.
- All three products move fast and have changed flag surfaces within 2026
  (see version notes per CLI). Treat every flag below as version-scoped.

---

## 1. Antigravity CLI — `agy` (Google)

Docs hub: https://antigravity.google/llms.txt ·
CLI reference: https://antigravity.google/docs/cli/reference/ ·
Headless: https://antigravity.google/docs/cli/headless/

### Install

- macOS/Linux/ChromeOS/Googlebook:
  `curl -fsSL https://antigravity.google/cli/install.sh | bash`
  → binary at `~/.local/bin/agy`.
  (https://antigravity.google/docs/getting-started/)
- Windows PowerShell: `irm https://antigravity.google/cli/install.ps1 | iex`
  (CMD variant also documented on the download page:
  https://antigravity.google/download/). Default Windows location per
  secondary guides: `%LOCALAPPDATA%\agy\bin` — **not confirmed on an
  official page read here; UNKNOWN/unverified**.
- Verify: `agy --version`. Update: `agy update`. `agy install` reconfigures
  PATH/shell settings. (CLI reference, above)
- No Homebrew/npm route found in official docs. UNKNOWN whether any
  package-manager route is officially supported.
- Auth (context only, not exercised): first interactive launch does Google
  sign-in (browser, or printed URL + pasted code over SSH);
  `agy login --no-browser`, `agy login --status` (exit 0 signed in / 1 not).
  A Gemini API-key route exists via `"modelProvider": "gemini"` in
  settings + `GEMINI_API_KEY` env (CLI reference settings table).
  LOCUS must never handle this material itself.

### Interactive TUI behaviour

- Bare `agy` launches the TUI in the current directory (workspace = launch
  folder + `--add-dir` additions). First launch asks colour scheme,
  rendering mode (alt-screen vs inline), and workspace trust.
  (getting-started, above)
- `-i` / `--prompt-interactive "<prompt>"`: run an initial prompt, then stay
  interactive. (CLI reference)
- Slash commands include `/plan`, `/resume`, `/fork`, `/compact`,
  `/rewind`, `/diff`, `/model`, `/config` (=`/settings`), `/permissions`,
  `/mcp`, `/skills`, `/hooks`, `/agents`, `/effort`, `/exit`.
  `Shift+Tab` cycles execution modes. `!` prefix runs a terminal command,
  `@` completes paths, `Esc Esc` opens transcript/rewind.
  (https://antigravity.google/docs/cli/using/ and CLI reference)
- Rendering: `altScreenMode` setting: `"default"` (inline conversation,
  full-screen views in alt screen), `"always"`, `"never"` (settings only).
- Newer surfaces (docs say `v1.6.0+`): `agy agentview` (parallel-session
  triage), `agy --hub` (local web UI, default port 4400), shared local CLI
  server (`agy server`, `--server`/`--no-server`, `/detach`).
  Adapter relevance: a plain `agy` launch may attach to a shared background
  server; `--no-server` forces an embedded server. Behaviour when LOCUS
  spawns many `agy` processes: **UNKNOWN, needs live test**.
- On exit the CLI prints the exact resume command for the session.
- `agy acp` starts an Agent Client Protocol stdio server for ACP editors.
  (CLI reference) — a possible structured-integration path, **unverified**.

### Non-interactive / headless mode

- `agy -p "<prompt>"` (aliases `--print`, `--prompt`): single prompt, print
  response to stdout, diagnostics to stderr, exit. (headless doc)
- `--output-format text|json|stream-json` (default `text`):
  - `json`: one envelope `{conversation_id, status, response, error?,
    duration_seconds, num_turns, structured_output?, json_schema?, usage{...}}`.
  - `stream-json`: NDJSON events `init` → `step_update`* → `result`;
    step types include `user_input`, `agent_response`, `tool`,
    `checkpoint`; tool steps carry `tool_info{name,parameters,output,error?}`.
- `--json-schema <schema-string|file.json|primitive>`: structured output;
  parsed value in `structured_output`.
- `--input-format stream-json` (+ `--output-format stream-json`): long-lived
  process; feed NDJSON `{"event":"user","message":{"content":"..."}}` lines
  on stdin, one `result` event per turn, close stdin to end. Slash commands
  the CLI answers itself (e.g. `/model`) are rejected in this mode (exit 2).
  This is the closest thing to a programmatic multi-turn API.
- `--print-timeout <dur>` (default `0s` = no limit). Note: early versions
  (v1.0.3, secondary report) defaulted to `5m0s`; current docs say no limit.
  Version-scope this.
- `--disable-slash-commands`: disable slash/skill expansion in print mode.
- `--settings '<json>'|<path>`: per-session settings override, never saved.
  Very useful for LOCUS: inject policy without mutating user config.

### Session resume / continue

- Interactive: `/resume` picker (workspace-scoped), `/resume <id-or-prefix>`.
- CLI: `agy -c` / `agy --continue` (most recent in workspace),
  `agy --conversation <id>`, also `agy -r <id>` mentioned in conversations
  doc. Headless: `agy -p "..." --continue` or `--conversation <id>` using
  `conversation_id` from a previous JSON envelope.
  (https://antigravity.google/docs/cli/conversations/ , headless doc)
- `/fork [project_id]` branches history into a new session (same workspace);
  `/compact` summarises into a checkpoint; `/rewind` (`/undo`) rolls back
  conversation (and, per using doc, files) to an earlier message.
- `agy conversations list|clean|compact` manages saved conversations from
  the shell (list is read-only; clean needs `--yes` non-interactively).
  Conversations are stored on disk (SQLite mentioned for compact).
  Exact storage path: **UNKNOWN** (hook payloads expose a `transcriptPath`
  under `~/.gemini/antigravity-cli/brain/<conversationId>/...`, see Hooks).

### Model selection

- `--model <slug>` per session/run; list slugs with `agy models`;
  `/model` in TUI persists a default; `/model <model> <prompt>` one-shot.
- `--effort low|medium|high|xhigh|max` (model-dependent).
- `--agent <name>` selects a custom agent (`agy agents` lists them).
- Headless unknown model: exits non-zero with `ERROR` envelope (no silent
  fallback). Interactive fallback behaviour differs.
- History warning: v1.0.3 (May 2026, secondary) had **no** `--model` flag.
  Current docs have it. Capability-detect, never assume.

### Permission / approval modes

- Execution modes (`--mode`, `Shift+Tab`, `agentMode` setting):
  - `default` (internal name `request-review`): diff review before file
    writes, ask before terminal commands.
  - `accept-edits`: auto-approve workspace file edits, still ask for shell.
  - `auto` (default where available; personal accounts; requires terminal
    sandbox): auto-approve workspace edits, outside-workspace reads, safe
    outside edits, sandboxed commands; safety-evaluates unsandboxed
    commands; irreversible actions still prompt. If unavailable,
    `--mode=auto` warns and falls back to `default` (headless included).
  - `plan`: prepends `/plan`, research/outline before editing.
  (https://antigravity.google/docs/cli/modes/)
- `--sandbox` / `enableTerminalSandbox`: OS terminal sandbox
  (sandbox-exec macOS, kernel namespaces Linux, process security env
  Windows). No effect if sandbox unavailable on the machine.
- `--dangerously-skip-permissions`: auto-approve all tool requests.
- `toolPermission` setting: `"request-review"` (default),
  `"proceed-in-sandbox"`, `"always-proceed"`, `"strict"` (ask before every
  tool incl. reads). Fine-grained `permissions.allow/ask/deny` rules with
  `action(target)` syntax, e.g. `command(git)`,
  `command(regex:npm run (build|lint|test))`, `write_file(/tmp/out)`,
  `mcp(server/tool)`. Managed via `/permissions`.
- **Headless trap:** an action needing approval that cannot be obtained is
  *soft-denied*: run continues, **exits 0**, notice on stderr. Exit code
  alone does not prove the work happened; LOCUS must scan stderr/status
  and verify effects (e.g. git diff) itself.

### MCP support + config

- Yes: local stdio + remote Streamable HTTP, OAuth (DCR/CIMD, PKCE),
  Google ADC (`authProviderType: "google_credentials"`), custom headers.
- Config: `mcp_config.json` with root `mcpServers` map; entry has
  `command`+`args`+`env`+`cwd` (stdio) **or** `serverUrl` (alias `url`)
  + `headers` (remote); plus `disabled`, `enabledTools`, `disabledTools`,
  per-tool `tools.<name>.eager/background`, `timeoutSeconds`
  (default 180s/tool call, 300s connect).
  (https://antigravity.google/docs/mcp/)
- Locations: global `~/.gemini/config/mcp_config.json`; workspace
  `.agents/mcp_config.json`; plugins bundle their own. Repo-level MCP is
  blocked in Restricted Mode until workspace is trusted.
- CLI: `agy mcp add|remove|list|enable|disable`; TUI `/mcp` (incl. OAuth
  authenticate). Lazy tool loading by default (schemas cached under
  `~/.gemini/antigravity-cli/mcp/<server>/`), eager opt-in per tool.

### Skills / custom instructions

- Rules: workspace `AGENTS.md` and `GEMINI.md`, `.agents/rules/*.md`;
  personal `~/.gemini/AGENTS.md`, `~/.gemini/GEMINI.md`,
  `~/.gemini/config/rules/`. All rules load (no replacement); workspace +
  parents up to repo root are scanned, subfolders below workspace are not.
- Skills: `.agents/skills/<name>/SKILL.md` (workspace),
  `~/.gemini/config/skills/`, `~/.agents/skills/` (cross-tool, lower
  priority), plus CLI-only `~/.gemini/antigravity-cli/skills/` and
  `~/.gemini/skills/` (highest priority in CLI). Versioned packages
  `skills/<pkg>/<semver>/SKILL.md` supported. Discovery manifests
  (`skills.json`, `rules.json`, `agents.json`, `plugins.json`) can point
  outside standard folders. Rules/skills are re-read before each turn.
  (https://antigravity.google/docs/customization-discovery/)
- Custom agents: `.agents/agents/<name>.md` or `<name>/agent.md`.
- Hooks: `hooks.json` (workspace `.agents/hooks.json`, global
  `~/.gemini/config/hooks.json`, plugin-bundled). Events: `SessionStart`,
  `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`.
  JSON on stdin → JSON on stdout; `PreToolUse` can deny/overwrite;
  **execution failures fail open** (logged, ignored) — a LOCUS gate hook
  that crashes does not block the tool. (https://antigravity.google/docs/hooks/)

### Config file location / format

- `~/.gemini/antigravity-cli/settings.json` (JSON; `$schema`:
  `https://antigravity.google/schemas/v1/settings.json`).
  Key examples: `agentMode`, `toolPermission`, `enableTerminalSandbox`,
  `allowNonWorkspaceAccess`, `model`, `modelProvider`, `altScreenMode`,
  `permissions{allow,ask,deny}`, `trustedWorkspaces`.
  Project-level settings file: modes doc mentions "user or project
  configuration file" for `agentMode` but the exact project path was not
  confirmed — **UNKNOWN**.
- Keybindings: `~/.gemini/antigravity-cli/keybindings.json`.
- Per-session override without touching disk: `--settings` (above).

### Exit codes / structured output

- Documented: success `0`; failure-to-respond non-zero with reason on
  stderr and `status`/`error` in JSON modes; unknown model `1`;
  `agy login --status` `0`/`1`; stream-input errors: malformed JSON /
  missing `event` / non-text block → `1`, `control_request`/
  `control_response` / CLI slash command → `2`, unrecognized `event`
  skipped with warning. `status` values: `SUCCESS`, `ERROR`, `CANCELED`,
  `INTERRUPTED`, `INVALID`, `WAITING`, `RUNNING`.
- Not documented: a complete exit-code table (auth failure, quota,
  timeout, sandbox-unavailable). **UNKNOWN** — parse `status` + stderr,
  not just `$?`. Remember soft-deny exits 0.

### License

- **Proprietary / closed source** (secondary consensus; no official
  open-source license found). Public repo `google-antigravity/antigravity-cli`
  reportedly holds README/changelog/examples/issues, no source, no LICENSE.
  Use governed by Google Terms: https://antigravity.google/terms/
- **Adapter risk flag:** secondary sources quote Antigravity Additional
  ToS barring "third party software, tools, or services to access the
  Service" (example: OpenClaw with Antigravity OAuth), with disagreement
  about whether merely launching the unmodified `agy` binary under the
  user's own login is covered. Google's own headless docs clearly
  contemplate first-party scripting. Status for a LOCUS-style launcher:
  **UNRESOLVED — needs a deliberate decision, not an assumption.**
  LOCUS must never touch OAuth material or proxy the backend; launching
  the official binary is the only defensible posture, and even that
  should be confirmed against current terms before shipping.

---

## 2. Muse CLI — `codex`

Docs: https://learn.chatgpt.com/docs/non-interactive-mode ·
https://learn.chatgpt.com/docs/agent-approvals-security ·
https://learn.chatgpt.com/docs/cli/reference ·
Repo: https://github.com/openai/codex/
Local: `/opt/hatch-image/bin/codex`, `codex-cli 0.164.0-alpha.9` (help only).

### Install

- macOS/Linux: `curl -fsSL https://chatgpt.com/codex/install.sh | sh`
  (rerun to update). Windows PowerShell:
  `powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"`.
- Package managers: `npm install -g @openai/codex`,
  `brew install --cask codex`. Binaries on GitHub Releases.
  (openai/codex README)
- `codex update` (present in local help), `codex doctor` (diagnose
  install/config/auth — **not run here; may touch auth state**).
- Auth: ChatGPT sign-in or API key (`codex login`, `--with-api-key` /
  `--with-access-token` read from stdin, `--device-auth`; local help).
  LOCUS must not drive login or read stored credentials.

### Interactive TUI behaviour

- Bare `codex [PROMPT]` starts the interactive TUI; options are forwarded
  to it when no subcommand is given (local help). `-C/--cd <DIR>` sets
  working root, `--add-dir` adds writable dirs, `-i/--image` attaches
  images, `--search` enables live web search tool.
- `--no-alt-screen`: inline TUI preserving terminal scrollback — important
  for LOCUS embedding/logging choices.
- `--worktree`: run session in a new managed Git worktree (local help;
  also on `exec`/`resume`/`fork`).
- `--remote <ws://|wss://|unix://...>` attaches TUI to a remote app-server;
  `app-server` and `remote-control` subcommands are marked experimental.
  `--no-daemon` avoids the shared background server (local help) — same
  shared-daemon caveat as `agy`.
- Slash commands (docs): `/model`, `/permissions`, `/config`, `/hooks`,
  `/skills`, `/mcp`, `/status`, `/goal`, `/plan`, `/import`, etc.
  (https://learn.chatgpt.com/docs/cli/slash-commands)

### Non-interactive / headless mode

- `codex exec [PROMPT]` (alias `codex e`): prompt as argument, or stdin
  (`-`, or piped stdin appended as `<stdin>` block when a prompt is also
  given). Progress → stderr, final message → stdout (docs).
- `--json`: JSONL event stream on stdout (`thread.started`,
  `turn.started/completed/failed`, `item.*`, `error`; items include agent
  messages, reasoning, command executions, file changes, MCP calls, web
  searches, plan updates).
- `-o/--output-last-message <FILE>`: write final message to file.
  `--output-schema <FILE>`: JSON Schema for final response shape.
- `--ephemeral`: don't persist session files. `--skip-git-repo-check`:
  allow running outside a Git repo. `--ignore-user-config`,
  `--ignore-rules` (skip execpolicy `.rules`). `--color always|never|auto`.
  (all in local `exec --help`)
- Default sandbox for `exec` is **read-only** (docs); pass
  `--sandbox workspace-write` for edits. Docs (0.174+) say exec honours
  configured approvals and declines requests needing interactive approval
  with a warning — exact behaviour on 0.164 alpha: **UNKNOWN**.
- No documented stdin NDJSON multi-turn protocol equivalent to `agy`'s
  stream-json input. Multi-turn = `exec resume` per turn, or app-server
  (experimental). 

### Session resume / continue

- `codex resume [SESSION_ID] [PROMPT]`: picker by default; `--last` most
  recent; `--all` disables cwd filtering; `--include-non-interactive`
  includes exec sessions. Session id is a UUID or session name.
- `codex fork [SESSION_ID] [PROMPT]` (`--last`, `--all`): fork a session.
- `codex exec resume [SESSION_ID] [PROMPT]` (`--last`, `--all`, `--json`,
  `-o`, `--output-schema`, `--ephemeral`): non-interactive continuation.
  `codex exec fork` also exists (local help).
- Session management: `archive`, `unarchive`, `delete`, `queue`
  (queue a message for an existing session), `agents` (browse sessions on
  shared daemon). Rollout files: `rollout-*.jsonl` under
  `$CODEX_HOME/sessions/` (docs, NFS page). Exact on-disk layout beyond
  that: **do not depend on it; UNKNOWN/stable-API-wise**.

### Model selection

- `-m/--model <MODEL>` on TUI, `exec`, `resume`, `fork`; `model` key in
  config; `-c model="..."` override; `/model` in TUI.
- `--oss` + `--local-provider lmstudio|ollama` for open-source/local
  providers (local help). Custom providers via config (docs sample).
- No `codex models` list command in local help. Model availability depends
  on account; unknown-model failure mode in exec: **UNKNOWN**.

### Permission / approval modes

Two independent knobs (docs + local help):

- Sandbox (`-s/--sandbox`): `read-only` | `workspace-write` |
  `danger-full-access`. OS-enforced (Seatbelt macOS; Landlock/seccomp or
  bwrap-class on Linux per docs/secondary — mechanism detail
  **version-dependent, verify if LOCUS relies on it**). Network off by
  default in workspace-write (`[sandbox_workspace_write] network_access`).
  `codex sandbox` runs an arbitrary command under the Codex sandbox
  (local help: `-P/--permission-profile`, `--sandbox-state-json`, …).
- Approval (`-a/--ask-for-approval`): local 0.164 help lists only
  `on-request` | `never`. Older `untrusted` and `--full-auto` are gone
  (docs/secondary agree). Config also supports granular table:
  `approval_policy = { granular = { sandbox_approval, rules,
  mcp_elicitations, request_permissions, skill_approval } }`.
- `--approve-for-me`: route approval requests through automatic review
  (reviewer agent) with workspace-write sandbox. Docs also list alias
  `--not-so-yolo`; **alias not shown in local 0.164 help — probe before use**.
- `--dangerously-bypass-approvals-and-sandbox`: no prompts, no sandbox.
  Docs list alias `--yolo`; **not shown in local help — probe before use**.
- `--dangerously-bypass-hook-trust`: run hooks without persisted trust
  (automation that vets hook sources itself).
- Execpolicy `.rules` files (user/project) gate commands;
  `--ignore-rules` skips them. `codex execpolicy check` exists per docs
  (preview); **not in local top-level help list — UNKNOWN on 0.164**.

### MCP support + config

- Yes: STDIO + Streamable HTTP, OAuth (CIMD/DCR), bearer token via env var.
  Shared between CLI/IDE/desktop on same host.
  (https://learn.chatgpt.com/docs/extend/mcp)
- Config: `[mcp_servers.<name>]` tables in `config.toml` (TOML, not JSON).
  STDIO: `command` (required), `args`, `env`, `env_vars`, `cwd`.
  HTTP: `url` (required), `bearer_token_env_var`, `http_headers`,
  `env_http_headers`, `http_headers_helper`. Common: `enabled`,
  `required`, `startup_timeout_sec`, `tool_timeout_sec`, `enabled_tools`,
  per-tool `[mcp_servers.<name>.tools.<tool>]`.
- CLI: `codex mcp list|get|add|remove|login|logout` (local help);
  `codex mcp add <name> -- <command...>` or `--url <URL>`, `--env K=V`,
  `--bearer-token-env-var`, OAuth client options on `add`.
- Project `.codex/config.toml` MCP entries load only in trusted projects.

### Skills / custom instructions

- `AGENTS.md` chain: global `$CODEX_HOME/AGENTS.override.md` else
  `AGENTS.md` (first non-empty only); then per-directory from project root
  down to cwd, one file per directory (`AGENTS.override.md` >
  `AGENTS.md` > `project_doc_fallback_filenames`); concatenated root-first
  so closer files win; capped by `project_doc_max_bytes` (32 KiB default).
  Rebuilt every run/TUI launch. `/init` scaffolds one.
  (https://learn.chatgpt.com/docs/agent-configuration/agents-md)
  Note: `CLAUDE.md`/`GEMINI.md` are **not** read unless added as fallbacks.
- Skills: `<name>/SKILL.md` (frontmatter `name`+`description` required)
  + optional `scripts/`, `references/`, `assets/`, `agents/openai.yaml`.
  Locations: repo `.agents/skills` (scanned cwd→repo root), user
  `~/.agents/skills`, plus admin/system locations. Invoke via `/skills`
  or `$skill-name`; implicit selection by description. Docs note 0.176+
  omits skill descriptions from the initial list by default
  (`omit_skill_descriptions` feature key) — version-scope this.
  (https://learn.chatgpt.com/docs/build-skills)
- Hooks: `hooks.json` at `/etc/codex/hooks.json` (system),
  `$CODEX_HOME/hooks.json` (user), `.codex/hooks.json` (trusted project),
  or inline `[hooks]` in `config.toml`; plugin-bundled hooks too.
  Events: `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`,
  `PermissionRequest`, `PostToolUse`, `PreCompact`, `PostCompact`,
  `SubagentStart`, `SubagentStop`, `Stop`, `Interrupt`,
  `PreModelRequest`, `PostModelRequest`. Handlers: `command` and
  `mcp_tool` (`prompt`/`agent` parsed but skipped). **Non-managed hooks
  must be reviewed/trusted (hash-pinned) before they run** — a LOCUS-
  injected hook will be skipped until the user trusts it via `/hooks`,
  unless `--dangerously-bypass-hook-trust` is passed.
  (https://learn.chatgpt.com/docs/hooks)
- Custom agents: `.codex/agents/<name>.toml` (secondary/docs sample);
  exact schema **not verified here — UNKNOWN**.

### Config file location / format

- User: `~/.codex/config.toml` (or `$CODEX_HOME/config.toml`); project:
  `.codex/config.toml` (trusted projects only, closest to cwd wins);
  profiles: `$CODEX_HOME/<name>.config.toml` via `-p/--profile`
  (old `[profiles.*]` tables no longer read, per secondary/docs);
  system/managed: `/etc/codex/config.toml`, `requirements.toml`.
  Precedence (secondary summary of docs): CLI flags/`-c` > project >
  profile > user > managed defaults > system. Verify before relying.
- `-c key=value` dotted-path TOML overrides per invocation — LOCUS's clean
  injection point (no user-config mutation). `--strict-config` errors on
  unknown fields. `--enable/--disable <FEATURE>` toggles feature flags.
- Sample: https://learn.chatgpt.com/docs/config-file/config-sample

### Exit codes / structured output

- Structured: `--json` JSONL (above), `--output-schema`, `-o` file.
- Exit codes: **no official table found — UNKNOWN.** Assume only
  0 = success-ish, non-zero = failure; verify task effects externally
  (git status/diff, tests). Whether a declined-approval exec run exits 0
  (like `agy` soft-deny) is **UNKNOWN** and must be live-tested.

### License

- **Apache-2.0** (`openai/codex` repo, LICENSE file; README states it).
  The CLI is open source; the hosted models/service are not.

---

## 3. OpenCode — `opencode` (Anomaly)

Docs: https://opencode.ai/docs/cli/commands · https://opencode.ai/docs/config ·
https://opencode.ai/docs/permissions · https://opencode.ai/docs/mcp-servers
Repo: https://github.com/anomalyco/opencode
**Version split is the headline:** current is **OpenCode v2** (docs/changelog
show v2.7.0, 2026-12-29). V1 and V2 share the `opencode` command and are no
longer installed side by side by default. Install commands, npm package,
config shapes, permission format, MCP shape, and plugin API all differ
between V1 and V2; V2 normalizes supported V1 config in memory.
(https://opencode.ai/docs/migrate-v1) LOCUS must detect major version first
and treat V1 vs V2 as two adapters sharing a name.

### Install

- V2: `curl -fsSL https://opencode.ai/v2/install | bash` (installs to
  `$HOME/.opencode/bin` per README), `npm install -g @opencode/cli`
  (also bun/pnpm/yarn), `brew install anomalyco/tap/opencode-v2`
  (`brew install opencode` = official formula, updated less often),
  plus pacman/mise/nix routes in README.
- V1 (legacy, do not use for new installs): `https://opencode.ai/install`,
  npm `opencode-ai`, `brew install anomalyco/tap/opencode`.
- Auth: `opencode auth login` per provider (models.dev provider list),
  API keys or provider OAuth; credentials stored outside project config
  (exact path version-dependent — **UNKNOWN, do not read**). Provider-
  agnostic: many hosted providers + local (Ollama/LM Studio/vLLM).

### Interactive TUI behaviour

- Bare `opencode [project]` starts the full-screen TUI. `opencode mini`
  starts a minimal/scrollback interactive interface (V2).
- Built-in primary agents Build and Plan (switch with Tab/Shift+Tab per
  docs versions), subagents (General/Explore in V1 docs), `/models`,
  `/sessions`, `/mcps`, command palette (`Ctrl+P`), leader key `Ctrl+X`
  (secondary cheat-sheet; verify live).
- Architecture (V2): shared background service + clients (TUI, mini, web,
  desktop). `opencode serve` (headless HTTP server), `opencode web`,
  `opencode attach [url]`, `--standalone` (private server),
  `--server <url>` on supported commands. Adapter implication: a plain
  launch may reuse a shared server holding sessions/credentials/plugins;
  `--standalone` isolates. Exact flag placement is command-specific —
  probe `--help` per subcommand.
- `opencode acp` starts an ACP stdio server (V1 docs; V2 changelog shows
  ACP fixes, so it exists in V2 too — surface **unverified**).

### Non-interactive / headless mode

- `opencode run [message...]`: send one message, print reply, exit —
  no TUI. Flags (V2 docs): `--model provider/model[#variant]`,
  `--agent <name>`, `--continue`, `--session <id>`, `--format json`
  (NDJSON raw events; default is formatted text), `--file <path>`
  (repeatable attachments), `--auto` (auto-approve permissions not
  explicitly denied), `--archived` (keep scripted session out of lists),
  `--standalone`/`--server`, `-w/--worktree[=<name>]` (changelog).
  V1 `run` additionally documented `--fork`, `--title`, `--attach <url>`,
  `--command`; **which of these survive in V2 is UNKNOWN — probe help**.
- Caveat (V2 changelog): `run` waits for background shell commands,
  subagents, and image jobs its prompt started, with **no time limit**;
  a dev server/watcher keeps the run open until Ctrl+C/SIGTERM.
  LOCUS must impose its own timeout + process-group kill.
- No documented stdin NDJSON multi-turn protocol. Multi-turn = repeated
  `run --continue/--session`, or the server API/SDK (`serve`), or ACP.
  Server API contract changed in V2 (migration doc) — version-pin it.

### Session resume / continue

- TUI: `-c/--continue` last session, `-s/--session <id>` specific
  (V1 flags; V2 `mini` documents `--continue`, `--session <id>`;
  bare-TUI V2 flags **probe to confirm**). `--fork` forks when continuing
  (V1 documented; V2 **UNKNOWN**).
- `run --continue`, `run --session ses_...` (session ids look like
  `ses_<...>`).
- `opencode session list [--format json]`, `session export <id>` (JSON),
  `session import <file|url>` (V2 CLI docs). Sessions live in the shared
  server's database (secondary); exact storage path **UNKNOWN — use the
  CLI/API, never the DB file directly**.

### Model selection

- `--model provider/model` (e.g. `anthropic/claude-sonnet-5-5`), optional
  `#variant` suffix for reasoning-effort/token variants
  (`openai/gpt-6.1-sol#high`). `opencode models` lists available models.
  `/models` picker for current session (doesn't rewrite config).
  Default via `model` key in `opencode.json(c)`; agents/commands can pin
  their own model. If configured model/provider unavailable, falls back
  to newest available supported model (docs) — silent-fallback risk for
  pinned pipelines; verify effective model from `--format json` events
  if exposed (**field name UNKNOWN**).
  (https://opencode.ai/docs/models)

### Permission / approval modes

- **No OS sandbox.** OpenCode's own SECURITY.md (quoted by secondary
  sources): "OpenCode does not sandbox the agent… permission system is a
  UX feature… If you need true isolation, run OpenCode inside a Docker
  container or VM." Shell runs with host user's filesystem/process/network
  authority. Isolation must come from LOCUS (container/VM/worktree +
  external sandbox) if required.
- Permissions are config rules, evaluated per tool call:
  - V2: ordered `permissions` array of `{action, resource, effect}`
    (`allow|ask|deny`, last match wins, unmatched → `ask` by the rule
    engine, but shipped defaults allow almost everything except `.env`
    reads). Actions: `read`, `edit`, `glob`, `grep`, `shell`,
    `external_directory`, `subagent`, `skill`, `webfetch`, `websearch`,
    MCP tools as `<server>_<tool>`, etc. Agent rules
    (`agents.<id>.permissions`) append after global rules.
    (https://opencode.ai/docs/permissions)
  - V1: `permission` object grouped by tool (`bash`, `edit`, `task`, …),
    shorthand or per-pattern maps. V2 renames `bash`→`shell`,
    `task`→`subagent`, `write/patch`→`edit`; V1 config still loads.
  - Defaults are permissive in both versions (secondary live checks:
    shell + edits + outside-project writes run without asking in V2
    default config; `.env` read asks). LOCUS must not present OpenCode
    defaults as "safe mode"; if LOCUS wants ask/deny posture it must
    supply config rules and verify them (`opencode debug config` /
    agent debug commands exist per secondary/docs — probe).
- `--auto`: auto-approve anything not explicitly denied (TUI and `run`).
  Given permissive defaults, `--auto` mainly suppresses the remaining
  `ask`s. There is no `--dangerously-*` equivalent documented.
- Managed `policies` in system config can hard-deny providers/MCP/skills/
  plugins and outrank user/project config (docs) — relevant only for
  managed deployments.

### MCP support + config

- Yes: local stdio + remote Streamable HTTP, OAuth by default for remote
  (PKCE, discovery; `oauth: false` for header-only auth), tools/prompts/
  resources/instructions.
- V2 config shape: under `mcp.servers.<name>` in `opencode.json(c)`:
  local = `command` (array: executable + args), remote = `url`;
  `disabled: true` keeps configured-but-disconnected (V1 used inverse
  `enabled`); `protocol: auto|legacy|2026-07-28`; timeouts via
  `mcp.timeout` global + per-server override; env/headers support
  `{env:VAR}` / `{file:path}` substitution (config docs).
  V1 shape: `mcp.<name>` with `type: "local"|"remote"`. V2 reads both.
- CLI: `opencode mcp list`, `mcp add <name> --url <url> [--global]
  [--header K=V]`, `mcp add <name> [--env K=V] -- <command...>`,
  `mcp auth <name>`, `mcp logout <name>`. TUI `/mcps`.
  (https://opencode.ai/docs/mcp-servers , CLI commands doc)

### Skills / custom instructions

- Instructions: `AGENTS.md` discovered from cwd up to home (V2 migration
  doc) + global `~/.config/opencode/AGENTS.md`; `CLAUDE.md` fallback per
  directory, `~/.claude/CLAUDE.md` as global fallback. Extra instruction
  files/globs/URLs via `instructions` config key.
- Skills: `.opencode/skills/<skill-id>/SKILL.md` (project; V2 also reads
  `.opencode/skill/`), `~/.config/opencode/skills/` (global); V1 also
  scanned `.claude/skills/` and `.agents/skills/` (project + global) —
  **whether V2 still scans `.agents/skills` is UNKNOWN from pages read**.
  Frontmatter: `name` (display), `description` (advertising/trigger),
  `metadata.opencode/autoinvoke: false` / `disable-model-invocation: true`
  to hide from model. Extra skill dirs/HTTP catalogs via `skills` config
  array. (https://opencode.ai/docs/skills)
- Agents: `.opencode/agents/<name>.md` (Markdown, body = system prompt,
  frontmatter for model/mode/permissions) or `agents` config map;
  built-ins Build/Plan (+ subagents). Commands: `.opencode/commands/`.
- Plugins/hooks: JS/TS modules in `.opencode/plugins/` (project) or
  `~/.config/opencode/plugins/` (global), or npm packages via `plugins`
  config. **V2 plugin API is new; V1 plugins do not run in V2**
  (migration doc). V2 plugins (`@opencode/plugin`, Effect variant) expose
  transforms + hooks intercepting live operations (session context,
  compaction, etc.). There is no shell-command `hooks.json` equivalent
  documented — a LOCUS checkpoint hook would be a TS plugin, version-pinned.
  Exact V2 hook event list: **not fully enumerated here — UNKNOWN**.

### Config file location / format

- JSON/JSONC (`$schema: https://opencode.ai/config.json`):
  - Global: `~/.config/opencode/opencode.json(c)`
  - Project: `opencode.json(c)` in project root, and
    `.opencode/opencode.json(c)` (overrides direct config)
  - System/managed: `/etc/opencode/` (Linux),
    `/Library/Application Support/opencode` (macOS),
    `%ProgramData%\opencode` (Windows) — highest precedence; also loads
    `agents/`, `commands/`, `skills/`, `plugins/` for all users.
  - TUI settings (V2): single global `~/.config/opencode/cli.json`
    (V1 layered `tui.json(c)` auto-migrated).
  (https://opencode.ai/docs/config , migrate-v1)
- Per-invocation config override flag/env (equivalent of codex `-c` /
  agy `--settings`): **UNKNOWN from docs read — do not invent
  `OPENCODE_CONFIG` etc. without probing a real install's `--help`.**
  Until confirmed, LOCUS injection = project `.opencode/opencode.jsonc`
  file (mutates workspace; needs consent/cleanup) or server API.

### Exit codes / structured output

- Structured: `run --format json` NDJSON events; `session list/export`
  JSON; `auth list --format json` (CLI doc). Event schema for
  `run --format json`: **not documented on pages read — UNKNOWN**;
  treat as unstable, parse defensively, capture fixtures per version.
- Exit codes: **no official table found — UNKNOWN.** Same rule as codex:
  verify effects externally; impose LOCUS timeout (background-job wait).

### License

- **MIT** (`anomalyco/opencode` repo; README/llms.txt state MIT).
  Models/providers are separate and may cost money / have own terms.

---

## 4. Side-by-side (adapter-relevant)

| Capability | `agy` | `codex` | `opencode` |
|---|---|---|---|
| Locally present | No | Yes, 0.164.0-alpha.9 | No |
| License | Proprietary (ToS risk flag) | Apache-2.0 | MIT |
| Interactive launch | `agy`, `-i <prompt>` | `codex [PROMPT]` | `opencode [project]`, `mini` |
| Headless one-shot | `-p/--print/--prompt` | `exec [PROMPT]` (stdin ok) | `run <msg>` |
| Headless JSON | `--output-format json` envelope; `stream-json` NDJSON; `--json-schema` | `--json` JSONL; `--output-schema`; `-o` file | `--format json` NDJSON (schema UNKNOWN) |
| Multi-turn programmatic | `--input-format stream-json` stdin NDJSON | `exec resume` per turn; app-server (experimental) | `run --continue/--session`; serve API/SDK; ACP |
| Resume | `-c/--continue`, `--conversation <id>`, `/resume` picker | `resume [id] --last`, `exec resume`, `fork` | `--continue`, `--session ses_…`, session list/export/import |
| Model flag | `--model <slug>` (`agy models`), `--effort`, `--agent` | `-m/--model`, `--oss/--local-provider` | `--model provider/model[#variant]` (`opencode models`) |
| Approval modes | `--mode default/accept-edits/auto/plan`, `toolPermission`, rules | `-a on-request/never` (+granular config), `--approve-for-me` | config `permissions` allow/ask/deny, `--auto` |
| Auto-approve all | `--dangerously-skip-permissions` | `--dangerously-bypass-approvals-and-sandbox` (alias `--yolo` in docs, not local help) | `--auto` (defaults already permissive) |
| OS sandbox | `--sandbox` terminal sandbox; `auto` mode requires it | `-s read-only/workspace-write/danger-full-access`, OS-enforced; exec defaults read-only | **None** — external isolation only |
| Headless approval-denied behaviour | Soft-deny, **exit 0**, stderr notice | Declines + warns (0.174+ docs); exit code UNKNOWN | `ask` with no client: behaviour UNKNOWN; `--auto`/deny rules avoid it |
| MCP config | `mcp_config.json`, `mcpServers` map, `command`/`serverUrl` | `config.toml`, `[mcp_servers.*]`, `command`/`url` | `opencode.jsonc`, V2 `mcp.servers.*`, `command` array/`url` |
| MCP locations | `~/.gemini/config/`, `.agents/`, plugins | `~/.codex/config.toml`, trusted `.codex/config.toml` | global/project/system `opencode.json(c)` |
| Instructions | `AGENTS.md` + `GEMINI.md`, `.agents/rules/*.md` | `AGENTS.md` chain (+override/fallbacks, 32 KiB cap) | `AGENTS.md` (+`CLAUDE.md` fallback), `instructions` key |
| Skills | `.agents/skills/*/SKILL.md` + several global dirs | `.agents/skills`, `~/.agents/skills` | `.opencode/skills/*/SKILL.md`, `~/.config/opencode/skills` |
| Hooks | `hooks.json`, 6 events, **fail-open** | `hooks.json`/`[hooks]`, ~13 events, **trust-gated** | TS plugins only; V2 API ≠ V1 |
| Config | `~/.gemini/antigravity-cli/settings.json` (JSON) | `~/.codex/config.toml` (TOML) + profiles | `opencode.json(c)` layers + `cli.json` (TUI) |
| Per-run config injection | `--settings <json|path>` | `-c key=value` (repeatable) | UNKNOWN — probe |
| Shared daemon/server | Shared local CLI server, `--no-server`, `--hub`, agentview | Shared app-server daemon, `--no-daemon`, `--remote` | Shared service, `--standalone`, `serve/attach/web` |
| ACP | `agy acp` | Not documented (app-server instead) | `opencode acp` (surface unverified) |
| Exit-code documentation | Partial (0/1/2 cases + status enum) | UNKNOWN | UNKNOWN |
| Worktree isolation | UNKNOWN (App has worktree mode; CLI flag not found) | `--worktree` managed Git worktree | `run -w/--worktree` (changelog); TUI UNKNOWN |

Common ground LOCUS can rely on (with probing): bare command = native TUI;
one-shot headless subcommand/flag; continue-last + resume-by-id; `--model`;
JSON-ish event stream in headless mode; MCP stdio+HTTP; `AGENTS.md`;
`SKILL.md` skills; `--version`/`--help` on every command.

---

## 5. Adapter design implications for LOCUS

### 5.1 Capability detection (never trust version alone)

All three changed surfaces inside a year: `agy` gained `--model` and
stream-json input after v1.0.3; codex dropped `--full-auto`/`untrusted`,
moved profiles to files, docs already ahead of local 0.164 alpha;
OpenCode V1→V2 changed package name, config, permissions, MCP shape, and
plugin API while keeping the same binary name. Therefore:

1. Locate: `which`-equivalent + known fallback paths
   (`~/.local/bin/agy`, `~/.opencode/bin/opencode`) — report path found.
2. Probe (no auth, no model calls, short timeout, capture stdout+stderr):
   `<cli> --version`, `<cli> --help`, and per-subcommand `--help`
   (`codex exec/resume/mcp`, `agy` subcommands, `opencode run/session/mcp`).
   Parse flags from help text with anchored matching; build a capability
   matrix `{headless, json_events, json_schema, resume_id, continue_last,
   fork, model_flag, sandbox, auto_approve, config_inject, acp, ...}`.
3. Cache probe results keyed by (resolved path, version string, binary
   mtime/size); re-probe on change. Never probe with commands that may
   need auth/network or mutate state (`agy models`, `opencode models`,
   `codex doctor`, any `login`) as part of detection.
4. Version parse is a hint for known-bad ranges (e.g. opencode major
   1 vs 2 selects config dialect; codex <0.17x lacks documented exec
   approval behaviour), but the help-derived matrix decides what LOCUS
   actually invokes. If a needed flag is absent, degrade explicitly:
   interactive-only mode, or refuse the headless task with a clear reason.
   Never pass a flag "because docs say so" to an unprobed binary.
5. Record probed version + matrix in LOCUS session metadata so bug
   reports and fallbacks are reproducible.

### 5.2 Preserving the native interactive terminal

- Interactive mode must be a faithful PTY passthrough: spawn with inherited
  TTY (or a real PTY pair), forward stdin bytes, SIGWINCH/resize,
  SIGINT/SIGTERM/SIGTSTP, and exit code; restore terminal modes on exit.
  Do not pipe interactive stdout through LOCUS formatting, and do not
  intercept keys except an explicit LOCUS prefix/escape the user opted into.
  All three TUIs use alt-screen, mouse, bracketed paste, and custom
  keybindings (`Shift+Tab` mode cycling in agy/codex agents, leader keys
  in opencode) — any filtering breaks them.
- Offer inline/no-alt-screen where supported for scrollback/logging:
  `codex --no-alt-screen`, agy `altScreenMode: "never"` (via `--settings`,
  not by editing user settings), `opencode mini`. Default: native default;
  let the user choose. Note logging a TUI transcript is not a reliable
  record of actions — use headless JSON events or hooks for that.
- Shared-daemon caveat: agy (shared local server), codex (app-server
  daemon), opencode (shared service) may keep sessions/processes alive
  after the TUI exits, and one LOCUS session may see another's state.
  Decide per engine: attach (native behaviour, `/detach`, resume across
  terminals) vs isolate (`agy --no-server`, `codex --no-daemon`,
  `opencode --standalone`). For LOCUS-managed parallel/checkpointed runs,
  isolation is the safer default; for "open my usual session", attach.
  Verify daemon behaviour live per version — currently UNKNOWN in detail.
- Initial-prompt-then-interactive differs: agy `-i`, codex positional
  `PROMPT`, opencode `--prompt` (mini documented; bare TUI probe).
  Capability-detect each.
- Working directory is semantic (workspace scoping, session filtering,
  instruction discovery): always spawn with explicit cwd, and use
  engine flags (`codex -C`, agy `--add-dir`) rather than relying on
  inherited cwd. Resume-by-`--last/--continue` is cwd-scoped in agy/codex
  (codex `--all` widens); prefer resume-by-id captured from JSON output
  (`conversation_id`, thread/session id) over "most recent".

### 5.3 Headless execution contract

- Prefer, in order: (a) structured event stream (`agy --output-format
  stream-json`, `codex exec --json`, `opencode run --format json`),
  (b) JSON envelope/final-message file (`agy --output-format json`,
  `codex -o`), (c) plain text. Parse defensively: ignore unknown event
  types/fields (agy explicitly skips unknown input events; assume the
  same tolerance needed on output), tolerate partial last lines on kill.
- Success = exit code **and** terminal status **and** verified effect.
  agy soft-denies approval-needing tools with exit 0; codex/opencode
  exit semantics are UNKNOWN. LOCUS must check `status`/stderr and then
  verify the workspace (git diff/status, expected files, tests) before
  reporting success or advancing a checkpoint.
- Impose LOCUS-side timeout + process-group termination for every headless
  run: agy `--print-timeout` defaults to no limit in current docs;
  opencode `run` waits indefinitely on background jobs; codex has no
  documented exec timeout flag. Kill must reap MCP servers and shell
  children the engine spawned.
- Pin model explicitly for scripted runs and fail loudly on mismatch:
  agy does this natively in headless; opencode silently falls back if the
  configured model is unavailable; codex behaviour UNKNOWN. Where the
  event stream exposes the effective model, assert it; otherwise treat
  model identity as unverified.
- Approval posture for headless must be chosen, never inherited silently:
  defaults differ wildly (codex exec read-only sandbox; agy auto/default
  by account; opencode permissive, no sandbox). LOCUS profiles should map
  to explicit flags: e.g. read-only review = `codex exec -s read-only`,
  `agy -p --mode=plan --sandbox` (verify plan+sandbox interaction live),
  opencode with deny-rules config + external isolation. Auto-approve
  flags (`--dangerously-*`, `--auto`) only inside LOCUS-provided
  isolation (worktree/container/VM) and only on explicit user opt-in.

### 5.4 Checkpoint / fallback hooks — what each CLI does and doesn't offer

No engine offers a documented, stable "checkpoint the workspace and roll
back on demand" API for an external orchestrator. LOCUS must own
checkpointing itself (git commit/stash/worktree snapshot before launch,
diff after) and treat engine features as complements:

- **agy**: richest native story — `/rewind` (conversation + files per
  docs), `/fork`, `/compact` checkpoint, `checkpoint` step events in
  stream-json, `agy conversations list/clean/compact`. Hooks
  (`PreToolUse` deny/overwrite, `Stop`, `SessionStart`, …) can gate and
  log, but **fail open** on hook errors and workspace hooks are blocked
  until the workspace is trusted. No documented external API to trigger
  rewind/fork from outside the TUI (headless fork: UNKNOWN). Fallback:
  resume-by-`conversation_id` + LOCUS git snapshot.
- **codex**: `resume`/`fork` (interactive and exec), `--worktree` managed
  worktree, `--ephemeral` for throwaway runs, rollout JSONL on disk
  (not a stable API). Hooks are the broadest (`PreCompact/PostCompact`,
  `PermissionRequest`, `Stop`, `SessionEnd`, …) but **trust-gated**:
  LOCUS-injected hooks won't run until user trusts them, or LOCUS passes
  `--dangerously-bypass-hook-trust` (only if LOCUS vets the hook source —
  it would be LOCUS's own hook, so this is defensible, but surface it).
  No documented file-rewind; compaction hooks are context events, not
  workspace checkpoints. Fallback: worktree + git snapshot + exec resume.
- **opencode**: session list/export/import (JSON) is the portability
  story; `--fork` documented in V1, UNKNOWN in V2; `run --worktree`
  per changelog. No shell hooks — checkpoint/gate logic means a
  version-pinned TS plugin (V1 plugins don't run in V2), loaded from
  `.opencode/plugins/` (workspace mutation) or global config. No sandbox,
  permissive defaults: LOCUS isolation + permission config carry the
  whole safety story. Fallback: git snapshot + session export before/after.
- Cross-engine rule: before any engine run that may edit, LOCUS creates
  its own checkpoint (clean-tree check → snapshot commit/stash or fresh
  worktree), records engine session id from structured output, and after
  the run presents diff + engine status together. Engine-native
  rewind/fork/compact are user conveniences inside the TUI, not LOCUS
  rollback primitives.

### 5.5 Config / MCP / skills injection without mutating user setup

- Prefer per-invocation injection: `codex -c key=value`,
  `agy --settings '<json>'`. OpenCode equivalent UNKNOWN — until probed,
  options are a LOCUS-written project `.opencode/opencode.jsonc`
  (visible workspace mutation; needs consent + cleanup + conflict check)
  or driving `opencode serve` with its API. Do not silently edit
  `~/.codex/config.toml`, `~/.gemini/.../settings.json`, or
  `~/.config/opencode/opencode.jsonc`.
- MCP: one LOCUS server definition must render into three dialects
  (agy `mcpServers`/`serverUrl`, codex `[mcp_servers.*]` TOML,
  opencode V1 `mcp.*.type` vs V2 `mcp.servers.*`/`disabled`).
  Secrets via env-var references only (`bearer_token_env_var`,
  `{env:VAR}`, agy `env`/`headers` — note agy headers would embed the
  secret in JSON; prefer env-based routes where they exist, else skip).
  Never write literal tokens into generated config.
- Instructions/skills: `AGENTS.md` is the common denominator (codex and
  agy and opencode all read it; agy also reads `GEMINI.md`, opencode
  falls back to `CLAUDE.md`, codex ignores both by default). Skills:
  `.agents/skills/*/SKILL.md` covers codex + agy; opencode wants
  `.opencode/skills/` (V2 `.agents/skills` support UNKNOWN). LOCUS should
  generate/symlink per-engine views from one source, and verify discovery
  live (`/skills` listings) rather than assuming.
- Trust gates: codex project config/hooks and agy workspace
  MCP/hooks/customizations load only in trusted workspaces. A fresh
  LOCUS worktree may silently skip LOCUS's injected project config.
  Detect this (engine diagnostics/list commands) and tell the user,
  instead of assuming injection worked.

### 5.6 Open questions requiring live installs (do not guess)

1. `agy`: current `--help` surface vs docs; shared-server attach/isolate
   behaviour; headless exit codes for auth/quota/timeout; project-level
   settings path; Windows install location; ToS position on third-party
   launchers; ACP surface.
2. `codex`: behaviour differences 0.164-alpha → current release
   (`--yolo`/`--not-so-yolo` aliases, exec approval-decline exit code,
   `execpolicy`); unknown-model exec failure; effective-model reporting
   in `--json`.
3. `opencode`: V2 bare-TUI flags (`--continue/--session/--fork/--prompt`),
   `run --format json` event schema + exit codes, per-invocation config
   override, `.agents/skills` discovery in V2, V2 plugin hook catalogue,
   `ask`-permission behaviour in headless `run` without `--auto`.
4. All: signal handling and orphaned MCP/shell children on LOCUS kill;
   daemon persistence after TUI exit; concurrent sessions in one workspace.

## Sources (official unless noted)

- Antigravity: https://antigravity.google/llms.txt ·
  https://antigravity.google/docs/getting-started/ ·
  https://antigravity.google/docs/cli/using/ ·
  https://antigravity.google/docs/cli/headless/ ·
  https://antigravity.google/docs/cli/modes/ ·
  https://antigravity.google/docs/cli/conversations/ ·
  https://antigravity.google/docs/cli/reference/ ·
  https://antigravity.google/docs/mcp/ ·
  https://antigravity.google/docs/customization-discovery/ ·
  https://antigravity.google/docs/hooks/ ·
  https://antigravity.google/terms/
- Codex: https://github.com/openai/codex/ ·
  https://learn.chatgpt.com/docs/non-interactive-mode ·
  https://learn.chatgpt.com/docs/agent-approvals-security ·
  https://learn.chatgpt.com/docs/cli/reference ·
  https://learn.chatgpt.com/docs/cli/slash-commands ·
  https://learn.chatgpt.com/docs/extend/mcp ·
  https://learn.chatgpt.com/docs/agent-configuration/agents-md ·
  https://learn.chatgpt.com/docs/build-skills ·
  https://learn.chatgpt.com/docs/hooks ·
  https://learn.chatgpt.com/docs/config-file/config-sample ·
  plus local `codex --help` / subcommand `--help` (0.164.0-alpha.9)
- OpenCode: https://opencode.ai/docs/cli/commands ·
  https://opencode.ai/docs/config · https://opencode.ai/docs/permissions ·
  https://opencode.ai/docs/mcp-servers · https://opencode.ai/docs/models ·
  https://opencode.ai/docs/skills · https://opencode.ai/docs/migrate-v1 ·
  https://opencode.ai/v1/docs/cli/ (V1) ·
  https://github.com/anomalyco/opencode
- Secondary (labelled in text where used): third-party guides/reviews
  checked Dec 2026 for agy license/ToS, codex flag removals, opencode
  default-permission live checks and SECURITY.md quotes. Where secondary
  and official docs conflict, official docs win and the conflict is noted.
