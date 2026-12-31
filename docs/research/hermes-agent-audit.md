# Hermes Agent audit — lessons for LOCUS

Date: 2026-12-31 (Asia/Jakarta)
Subject: `NousResearch/hermes-agent`, public repo, default branch `main`
Snapshot observed: commit `eb074000f6e38ba8a63833bee622e30f9499abff` on the
GitHub repo page; `pyproject.toml` version `1.0.6` in the shallow clone
(root `package.json` says `1.0.0` — the two version fields disagree).
Repo: https://github.com/NousResearch/hermes-agent
Docs: https://hermesagent.com/docs/

## Method and honesty limits

- Read the README, `LICENSE`, `AGENTS.md`, `pyproject.toml`, and
  `package.json` as plain text from a shallow, sparse, blob-filtered clone in
  `/tmp/hermes-agent` (root files only), plus the GitHub repo page and the
  official docs pages cited below.
- The clone was flagged by an execution-risk check, so nothing from it was
  run, installed, built, or checked out further. No Hermes code was executed;
  all behaviour claims below are **documentation claims**, not verified
  runtime behaviour.
- `UNKNOWN` marks anything not verified from the sources above. In
  particular: actual idle RAM / install size of the current version,
  language-percentage breakdown, per-file licenses of bundled
  skills/plugins/dependencies, and the full security model were **not**
  audited.

## TL;DR for LOCUS

Hermes is the opposite end of the spectrum from LOCUS: a huge, general,
self-improving personal-agent platform (CLI + TUI + desktop + mobile +
25+ messaging gateways + cron + browser + voice + plugin marketplace),
where LOCUS is a lightweight Rust harness on Herdr with one coordinator
(Michie), 4 on-demand workers, max 2 concurrent, Markdown + SQLite FTS5
memory, and skills/MCP loaded on demand.

The transferable value is not its surface area; it is a handful of
well-worked-out mechanisms that map almost 1:1 onto LOCUS's existing plan:

1. **Bounded curated Markdown memory** (`MEMORY.md`/`USER.md` with hard
   char limits, frozen snapshot per session) + **SQLite FTS5 session
   search** returning real messages, no LLM in the retrieval path.
2. **Progressive-disclosure skills**: tiny index in the prompt, full
   `SKILL.md` only when invoked, reference files only when needed;
   usage tracking and archive-don't-delete curation.
3. **Delegation contract**: fresh-context child, explicit goal+context,
   only a summary returns, optional JSON-Schema output contract, and a
   machine-built `checks` record (commands run, exit codes, files changed)
   so the parent doesn't have to trust the child's prose.
4. **Durable task rows** (their Kanban): state machine + comment thread as
   the inter-agent protocol, in SQLite — LOCUS can take a slim version.
5. **Prompt-stability discipline** (never mutate the cached prefix
   mid-session) and a **"footprint ladder"** for deciding whether a
   capability deserves to be a core tool, a skill, an MCP server, or
   nothing.

Explicitly do **not** replicate: the gateway/messaging zoo, desktop/mobile
apps, 70+ core tools, provider/OAuth zoo, external memory providers,
autonomous skill creation + LLM curator, cloud terminal backends,
Chromium browser automation, and its defaults of 10 concurrent subagents
with no iteration limit.

License: MIT (with an appended fork/OAuth-credential notice — see below).
Copying code is legally allowed with the copyright notice retained, but
LOCUS is Rust and Hermes is Python/TypeScript, so in practice LOCUS would
borrow concepts and maybe small formats (skill frontmatter, memory file
conventions), not code.

---

## 1. What it is

- "The self-improving AI agent from Nous Research": remembers preferences,
  searches past conversations, turns complex tasks into reusable skills;
  run on a laptop/server, continue from phone/messaging.
  Evidence: `README.md`; https://github.com/NousResearch/hermes-agent
- Positioning: a general-purpose, always-on personal agent you leave
  running — terminal interface, messaging gateway (Telegram, Discord,
  Slack, WhatsApp, Signal, email, …), scheduled automations, subagent
  delegation, many terminal backends, batch trajectory generation for
  training tool-calling models. Evidence: `README.md` feature table.
- Scale signals at snapshot: ~278k stars, ~64k forks, 101,637 commits,
  85 releases (GitHub repo page, crawled 2026-12-31). Docs claim
  ~70,000 tests across ~9,400 test files and 70+ registered tools in
  ~28 toolsets. Evidence:
  https://hermesagent.com/docs/developer-guide/architecture
- Root tree shows the breadth: `agent/`, `gateway/`, `hermes_cli/`,
  `tools/`, `plugins/`, `plugin-catalog/`, `skills/`, `optional-skills/`,
  `providers/`, `terminal_backends/`, `browser/`, `speech/`, `cron/`,
  `acp_adapter/`, `tui_gateway/`, `ui-tui/`, `web/`, `apps/`, `bots/`,
  `persistence/`, `evals/`, plus large root modules (`run_agent.py`,
  `cli.py`, `hermes_constants.py`, `cli-config.yaml.example`, …).
  Evidence: GitHub repo page root listing; `AGENTS.md` routing table.

## 2. License and implications for LOCUS

- `LICENSE` is the MIT License, "Copyright (c) 2025 Nous Research",
  followed by a "Third-Party Credentials and Fork Notice": forks and
  redistributions must register their **own** Google Cloud OAuth client
  and must not reuse Nous Research's Client ID; the MIT grant covers the
  source code and does not grant permission to reuse Nous's registered
  client credentials. Evidence: `LICENSE`; `README.md` License section.
- GitHub displays the repo license as "Other (NOASSERTION)", consistent
  with the appended notice making the file not a verbatim MIT text.
  Evidence: GitHub repo page.
- `pyproject.toml` and `package.json` both declare `license = "MIT"`.
- Implications:
  - Copying/adapting Hermes **code** into LOCUS is permitted under MIT
    provided the copyright and permission notices are included in copies
    or substantial portions. Practically irrelevant: Python/TS → Rust is a
    rewrite, and a rewrite of an idea/format is not a copy of code.
  - Borrowing **concepts, schemas, and file-format conventions** (skill
    frontmatter, bounded memory files, delegation contract) carries no
    MIT obligation, but crediting Hermes in LOCUS docs is good practice.
  - Do **not** reuse Nous's OAuth client credentials, Nous Portal
    identity, or branding. If LOCUS ever ships a Google/Gemini OAuth flow,
    it needs its own client registration.
  - `UNKNOWN`: licenses of bundled skills, catalog plugins, and
    third-party dependencies were not audited per-file. Before vendoring
    any specific skill/plugin asset, check its own license header.

## 3. Language / stack

- Core: **Python**. `pyproject.toml`: `requires-python = ">=3.11,<3.15"`,
  with a comment that only Python 3.14 is really supported and older
  versions are allowed through the update path; the source installer
  provisions Python 3.14. Evidence: `pyproject.toml`; `README.md`.
- UI: **TypeScript/Node** for the modern TUI (`ui-tui/`), desktop app
  (`apps/desktop/`), docs site (`apps/docs/`), and the deprecated web
  dashboard (`web/`). Root `package.json` requires Node `>=26` and
  pnpm `^12`; the TUI docs say Node.js ≥ 20 suffices to run the TUI —
  treat ≥20 as the runtime floor and ≥26 as the repo-development floor
  (`UNKNOWN` which one a packaged install actually bundles).
  Evidence: `package.json`;
  https://hermesagent.com/docs/user-guide/tui
- Package management is bespoke and heavy: their own "PM" provisions
  Python, Node, npm, pnpm, ripgrep, FFmpeg and Python dependencies;
  direct dependencies are exact-pinned (`==X.Y.Z`) for supply-chain
  reasons. Evidence: `README.md`; `pyproject.toml` comments; `AGENTS.md`.
- Notable core dependencies (from `pyproject.toml`): `openai`,
  `httpx`, `rich`, `prompt_toolkit`, `pydantic`, `fastapi`, `uvicorn`,
  `croniter`, `ruamel.yaml`, `websockets`, a browser-harness package,
  `cryptography`, `psutil`. Provider-specific packages are pushed into
  extras prepared on demand — a deliberate "smaller core, smaller blast
  radius" rule worth noting.
- Storage: SQLite (sessions/state, FTS5), JSON (cron jobs, OAuth state),
  YAML config, Markdown memory/skills. See §5 and §9.

## 4. Architecture

### Entry points and the one-core rule

- Many entry points, one agent core: CLI (`cli.py`), messaging gateway
  (`gateway/run.py`), ACP editor adapter (`acp_adapter/`), batch runner,
  API server, Python library, plus TUI, desktop, webapp, and mobile.
  `AGENTS.md` states the rule explicitly: "One core serves CLI, TUI,
  Desktop, the Webapp, ACP and messaging. One gateway per host serves
  every profile and client."
  Evidence: https://hermesagent.com/docs/developer-guide/architecture ;
  `AGENTS.md`.
- **Profiles** (also called agents): isolated homes under
  `~/.hermes/profiles/<name>/` with their own config, memory, skills and
  secrets, multiplexed by the single gateway process. Memory docs warn:
  don't point two agent processes at the same home; shared memory needs
  an external provider. Evidence:
  https://hermesagent.com/docs/user-guide/features/memory

### Agent loop

- Synchronous orchestration: `AIAgent` facade in `run_agent.py`, loop in
  `agent/conversation_loop.py` + `agent/turn_*.py`. Flow: build system
  prompt → resolve provider → API call → if tool calls, dispatch and loop
  → final response → persist to session store. Handles retries, fallback,
  callbacks, compression, persistence.
  Evidence: architecture doc (above); `AGENTS.md`.
- **Prompt assembly in tiers**: `stable` (identity, tool guidance,
  skills index) → `context` (project context files) → `volatile`
  (memory/profile/timestamp). **Per-conversation prompt caching is
  "sacred"**: mutating past context, swapping toolsets, or reloading
  memory mid-conversation breaks the cached prefix and multiplies cost;
  the one exception is context compression. Slash commands that change
  system-prompt state defer to the next session (opt-in `--now`).
  Evidence: architecture doc; `AGENTS.md`.
- **Context compression**: a pluggable `ContextEngine`; the default
  summarises middle turns when context exceeds thresholds. Sessions have
  lineage tracking (parent/child across compressions).
  Evidence: architecture doc.
- **Tool registry**: central registry (`tools/registry.py`), tools
  self-register at import, organised into toolsets that can be enabled
  per platform (`hermes tools`). Their stated bar for a new core tool is
  high because every tool schema is sent on every API call — the
  "footprint ladder": extend existing code → CLI command + skill →
  service-gated tool → plugin (may bundle an MCP server) → new core tool
  only if fundamental and unreachable otherwise.
  Evidence: architecture doc; `AGENTS.md`.
- **Approval/observability**: dangerous-command detection and approval
  gate (`approval/`), every tool call visible via callbacks.
  Evidence: architecture doc.
- **Terminal backends** (where shell/file tools execute): local, Docker,
  SSH, Modal, Daytona, Vercel Sandbox built in; Singularity/Apptainer via
  plugin. (Architecture diagram counts 7 including a managed-Modal
  variant.) Evidence: `README.md`; architecture doc.

## 5. Memory system

Three layers, and the first two are directly LOCUS-shaped:

1. **Bounded curated Markdown** — `~/.hermes/memories/MEMORY.md`
   (agent's notes, 2,200 chars ≈ 800 tokens) and `USER.md` (user profile,
   1,375 chars ≈ 500 tokens). Injected into the system prompt as a
   **frozen snapshot at session start** (prefix-cache friendly); writes
   during a session hit disk immediately but only appear in the prompt
   next session/compaction, with a one-time "saved memory changed" note
   if another chat edited it. The `memory` tool supports
   add/patch/remove (substring-matched), batched operations judged on the
   batch's final size, and **hard overflow errors** — no silent
   truncation or auto-compaction; the agent must consolidate itself.
   Optional write-approval staging (`/memory pending`, `/memory approve`).
   Evidence: https://hermesagent.com/docs/user-guide/features/memory
2. **Session store + FTS5 recall** — all CLI/messaging sessions in SQLite
   (`~/.hermes/state.db`) with FTS5 full-text search. `session_search`
   returns actual messages from the DB (discovery / scroll / read /
   browse shapes, time bounds) — current docs say **no LLM calls** in
   retrieval, though the README still advertises "FTS5 session search
   with LLM summarization"; treat the README line as stale marketing.
   Evidence: memory doc (above);
   https://hermesagent.com/docs/reference/tools-reference ;
   architecture doc ("Session Storage").
3. **External memory providers** (optional, plugin catalog, one active at
   a time, built-in memory stays on alongside): Honcho (dialectic user
   modelling), Hindsight, Supermemory, Mem0, OpenViking, Holographic
   (local SQLite), plus unsupported ByteRover/RetainDB. These add
   semantic search / server-side extraction and their own tools.
   Evidence: https://hermesagent.com/docs/user-guide/features/memory-providers

Self-improvement loop: periodic "nudges" prompt the agent to persist
learnings; a background review fork can write memory/skills after a turn.
Evidence: `README.md`; https://hermesagent.com/docs/user-guide/features/curator

## 6. Skills

- Skills are on-demand Markdown knowledge documents (`SKILL.md` with YAML
  frontmatter: name, description, version, optional platforms, tags,
  category, conditional-activation fields), compatible with the
  agentskills.io open standard. All live in `~/.hermes/skills/` (bundled
  skills copied on install; hub-installed and agent-created skills land
  in the same place), plus optional external skill directories.
  Evidence: https://hermesagent.com/docs/user-guide/features/skills
- **Progressive disclosure**: Level 0 index (name/description/category,
  ~3k tokens; per-skill description capped, default 60 chars) → Level 1
  full skill on invoke → Level 2 specific reference file on demand.
  Every installed skill is also a slash command; several can chain.
  Skills can hide/show themselves based on available toolsets/tools
  (`fallback_for_toolsets`, `requires_toolsets`, …) and OS platform.
  Evidence: skills doc (above).
- **Autonomous creation**: after complex tasks the agent writes new
  skills (`skill_manage`), skills "self-improve during use", and `/learn`
  distils a source (docs, URL, book) into a lean `SKILL.md` + `references/`
  knowledge-base skill. Evidence: `README.md`; skills doc.
- **Curator**: background maintenance over agent-created skills — usage
  tracking (view/use/patch counts), deterministic aging
  (stale after 14 days unused, archived after 30; **never auto-deletes**,
  archive is recoverable), pinned/cron-referenced skills exempt, optional
  LLM consolidation pass (off by default; a sweep can take 50–100 API
  calls). Triggered by inactivity (default: 7 days since last run + 2h
  idle), not a cron daemon. Evidence:
  https://hermesagent.com/docs/user-guide/features/curator
- Distribution: Skills Hub / marketplace with security scan on install,
  install links, opt-out of bundled-skill seeding.
  Evidence: skills doc.

## 7. MCP

- First-class MCP client: local **stdio** servers and remote **HTTP**
  servers in one config (`mcp_servers:` in `~/.hermes/config.yaml`),
  automatic tool discovery/registration at startup, utility wrappers for
  MCP resources/prompts, per-server tool filtering
  (`tools.include` allowlist / `tools.exclude` glob blocklist).
  Evidence: https://hermesagent.com/docs/user-guide/features/mcp
- Auth: bearer headers, or OAuth 2.1 (discovery, PKCE, refresh, dynamic
  client registration / client-ID metadata) via the MCP Python SDK;
  secrets kept in `~/.hermes/.env` and referenced as `${VAR}` in config;
  OAuth state cached per profile under `$HERMES_HOME/mcp-tokens/`
  (mode `0600` on Unix). Evidence: MCP doc (above).
- Management UX: `hermes mcp add` connects, lists tools, lets the user
  pick which the agent sees, saves to config; `/reload mcp` loads a new
  server into a running session; the agent itself can add/remove plain
  servers via a tool, but every change asks the user first and API keys
  never pass through chat. The old reviewed-server catalog was removed.
  Evidence: MCP doc.
- Plugins can bundle MCP servers; those are managed through the plugin,
  not as plain servers. Evidence: MCP doc; `AGENTS.md` footprint ladder.
- Note for LOCUS: discovery happens **at startup** for configured servers.
  LOCUS's "MCP on demand" (spawn when a worker needs it, tear down after)
  is stricter than Hermes' model — Hermes gives the allowlist and reload
  mechanics, not a lazy lifecycle. `UNKNOWN`: whether a configured but
  unused server stays connected/idle for the whole session.

## 8. Multi-agent / coordinator features

Two distinct primitives, plus profiles (§4):

### `delegate_task` — in-session subagents

- Spawns child `AIAgent` instances with **isolated, fresh context**,
  inherited tool access, own terminal sessions; only the final summary
  enters the parent's context. The child knows nothing except the
  `goal` + `context` the parent passes (plus workspace project-context
  files). Evidence: https://hermesagent.com/docs/user-guide/features/delegation
- **Defaults are the anti-LOCUS**: up to **10 concurrent** subagents by
  default, configurable with **no hard ceiling**; no iteration limit by
  default. Nested delegation is opt-in (`max_spawn_depth` default 1);
  leaf children cannot call `delegate_task`, `clarify`, `memory`,
  `send_message`, or cron tools. Summary returned to parent is capped
  (default 24,000 chars). Evidence: delegation doc;
  https://hermesagent.com/docs/reference/settings
- Good contract details: optional per-task `output_schema` (JSON Schema)
  validated by the parent with exactly one bounded correction turn, raw
  text preserved on schema failure; a machine-built **`checks` record**
  (test/lint/build commands actually run, exit codes, verdict lines,
  whether the check is still "current" after later edits, files changed)
  so the parent need not trust the child's summary; background completion
  delivered as a later message where the surface supports it; approval
  prompts from background children route back to the originating chat.
  Evidence: delegation doc.
- Subagents can be routed to a different provider/model/limits
  (Desktop settings; `delegation.*` config). Evidence: `README.md`;
  configuration doc.

### Kanban — durable multi-agent board

- A shared SQLite board (`~/.hermes/kanban.db`): every task is a row,
  every handoff a comment row, every worker a full OS process with a
  named identity and persistent memory. States:
  `triage | todo | ready | running | blocked | review | done | archived`;
  parent→child dependency links gate promotion to `ready`; workspaces
  are `scratch` (ephemeral), `dir:<path>`, or git `worktree`.
  Agents drive it via a `kanban_*` toolset; humans via CLI/slash/dashboard.
  Evidence: https://hermesagent.com/docs/user-guide/features/kanban
- Their own distinction: `delegate_task` = child agents inside one
  conversation returning summaries; Kanban = work queue surviving
  restarts, human-in-the-loop, discoverable after the fact.
  Evidence: kanban doc (above).
- It also grew heavy extras, e.g. a PR completion-contract gate that
  verifies GitHub required checks before a card can complete.
  Evidence: kanban doc.

### Scheduling

- Built-in cron: first-class agent tasks (not shell), JSON job store,
  skills/scripts attachable, delivery to any messaging platform.
  Evidence: architecture doc; `README.md`.

## 9. Terminal UI and other surfaces

- **Classic CLI** (`hermes`): Python REPL (`cli.py` + `hermes_cli/`
  mixins; `prompt_toolkit` per `pyproject.toml`) with multiline editing,
  slash-command autocomplete, interrupt-and-redirect, streaming tool
  output. **Modern TUI** (`hermes --tui`): TypeScript/Node subprocess
  (`ui-tui/`) talking to the Python runtime via `tui_gateway` JSON-RPC;
  alternate-screen differential rendering, modal overlays (model/session
  pickers, approvals), non-blocking queued input, live subagent dock
  (`/agents` roster with steer/stop), transcript rewind/fork. Node
  dependencies install into `ui-tui/node_modules` on first launch.
  Evidence: https://hermesagent.com/docs/user-guide/tui ; `AGENTS.md`.
- Same core also ships as: desktop app (macOS/Windows/Linux), iOS/Android
  apps, messaging gateway, ACP server for editors (VS Code/Zed/JetBrains),
  API server, deprecated web dashboard. Evidence: `README.md`;
  architecture doc.
- LOCUS contrast: Herdr already provides the terminal workspace/panes;
  LOCUS needs none of Hermes' surface machinery, only (at most) the
  interaction ideas: queued input while busy, approval overlays,
  live worker roster with steer/stop, session resume/rewind.

## 10. Providers / engines supported

- A shared runtime resolver maps `(provider, model)` → API mode +
  credentials + base URL, used by CLI, gateway, cron, ACP and auxiliary
  calls; **18+ providers**, OAuth flows, credential pools, alias
  resolution. Five API modes: `chat_completions` (OpenAI-compatible),
  `codex_responses`, `anthropic_messages`, `bedrock_converse`,
  `codex_app_server`. Evidence: architecture doc.
- Provider list (docs table, abridged): Nous Portal (300+ models, one
  subscription, also a Tool Gateway for web search/image/TTS/browser),
  OpenAI Codex (ChatGPT OAuth) and OpenAI API direct, Anthropic
  (OAuth/API key), OpenRouter, Google Gemini / Vertex AI, AWS Bedrock,
  Azure AI Foundry, NVIDIA NIM, DeepSeek, xAI Grok, Kimi/Moonshot,
  MiniMax, Qwen/Alibaba, z.ai/GLM, Hugging Face, Fireworks, NovitaAI,
  Kilo Code, OpenCode Zen/Go, Xiaomi MiMo, Tencent, StepFun, Arcee,
  GMI, Nebius, Ramp Router, AI Gateway, Ollama Cloud, LM Studio, and
  arbitrary **custom endpoints**. Self-hosted Ollama/vLLM are supported
  via the local-model guides. Evidence:
  https://hermesagent.com/docs/integrations/providers ; `README.md`.
- **Auxiliary models**: side tasks (vision, compression, titles,
  approval checks) route to the main model by default, overridable per
  task to a cheaper/faster model. Evidence: providers doc (above).
- Local-model floor: their Ollama guide states Hermes requires a model
  context of at least **64,000 tokens** for agentic work with tools.
  Evidence: https://hermesagent.com/docs/guides/local-ollama-setup

## 11. Config format

- Home directory `~/.hermes/` (profile-aware): `config.yaml` (all
  non-secret settings), `.env` (**secrets only**), `auth.json` (OAuth
  credentials), `SOUL.md` (identity, slot #1 in system prompt),
  `memories/`, `skills/`, `cron/`, `sessions/`, `logs/`.
  Evidence: https://hermesagent.com/docs/user-guide/configuration
- Resolution order: CLI args > `config.yaml` > `.env` > built-in
  defaults. `${VAR}` references in YAML resolve from the environment /
  `.env`, with type coercion when the reference is the whole value.
  `hermes config set/get/unset/check/migrate` edits safely and routes
  secrets to `.env`, storing only a reference in YAML.
  Evidence: configuration doc (above).
- The surface is enormous: `cli-config.yaml.example` at repo root is a
  ~140 KB annotated example, and the configuration doc runs to thousands
  of lines (runtime limits, database journal modes, delegation, curator,
  display, gateway, providers, …). Their own rule: new config keys must
  ship with docs, enforced by a drift test. Evidence: repo root listing;
  configuration doc; `AGENTS.md`.
- LOCUS contrast: take the **secrets/non-secrets split, `${VAR}`
  references, and precedence order**; reject the config sprawl. A LOCUS
  config should fit on one screen (coordinator + 4 workers, concurrency
  cap, memory paths, skill/MCP allowlists, provider endpoints).

## 12. Resource footprint claims

All figures below are **claims from Hermes docs/README**, not measured
in this audit (`UNKNOWN`: real idle RSS and installed size at 1.0.6).

- README: "Run it on a $5 VPS or a GPU cluster"; Modal/Daytona backends
  hibernate when idle. Evidence: `README.md`.
- Docker guide minimums: **1 GB memory, 1 CPU core, 500 MB data-volume
  disk**; recommended 2–4 GB, 2 cores, 2+ GB disk (grows with
  sessions/skills). Browser automation (Playwright/Chromium) is the most
  memory-hungry feature: allocate **at least 2 GB** with browser tools.
  Evidence: https://hermesagent.com/docs/user-guide/docker
- Installer footprint is not tiny: it provisions Python 3.14, Node.js,
  npm, pnpm, ripgrep, FFmpeg, Python dependencies, and (for browser
  tools) a Chromium download of about 200 MB on some platforms.
  Evidence: `README.md`;
  https://hermesagent.com/docs/user-guide/features/browser
- Container terminal-backend defaults (sandbox sizing, not host needs):
  1 CPU, 5 GB memory, 50 GB disk per container. Evidence:
  https://hermesagent.com/docs/user-guide/features/tools
- Local-model guidance (Ollama): 8 GB RAM / 4 cores / 5 GB storage
  minimum for ~3B models; 32+ GB RAM recommended for 27B+ models.
  Evidence: https://hermesagent.com/docs/guides/local-ollama-setup
- No general (non-Docker) minimum RAM/disk figure for the agent itself
  was found in the official docs read: `UNKNOWN`.

## 13. Concepts worth borrowing for LOCUS

Ranked by fit to LOCUS (Rust, Herdr, Michie + 4 on-demand workers,
max 2 concurrent, Markdown + SQLite FTS5, skills/MCP on demand):

### P0 — adopt the mechanism, sized for LOCUS

1. **Bounded curated memory + frozen snapshot.** Hard char/token budget
   for always-loaded Markdown memory; overflow is an explicit error
   forcing consolidation, never silent truncation; snapshot frozen at
   session start for prefix-cache stability; one-time diff note when
   another worker/session changed memory. Directly validates LOCUS's
   Markdown memory choice. (Memory doc, §5.)
2. **FTS5 session search with no LLM in retrieval.** Discovery / scroll /
   read / browse shapes over the SQLite store, returning real messages
   with time bounds. This is exactly LOCUS's planned FTS5 layer; Hermes'
   tool shape is a proven interface to copy. (§5.)
3. **Progressive-disclosure skills.** Capped-description index in the
   prompt → full `SKILL.md` on invoke → reference files on demand;
   frontmatter with platform/toolset conditional activation so a worker
   only sees skills it can actually use. Keeps Michie's prompt small
   while skills stay Markdown files. (§6.)
4. **Delegation contract.** Fresh context; parent must pass goal +
   context explicitly; only a capped summary returns; optional JSON
   output schema with one bounded correction turn; machine-built checks
   record (commands, exit codes, currency after edits, files changed);
   leaf workers cannot delegate further or write shared memory. This is
   the Michie→worker interface, with LOCUS's hard cap of 2 concurrent
   instead of Hermes' default 10. (§8.)
5. **Prompt-stability + footprint ladder as design rules.** Never mutate
   the cached prefix mid-session (compression is the only exception);
   new capability must justify its rung: extend → skill → MCP server →
   core tool. Both are cheap to adopt as LOCUS invariants and expensive
   to retrofit. (§4.)

### P1 — adopt a slim version

6. **Durable task rows.** A minimal SQLite state machine
   (`todo → running → blocked/review → done`) with an append-only
   comment/handoff log, so worker state survives restarts and Michie (or
   the user, in a Herdr pane) can inspect/steer. Skip boards, tenants,
   PR gates, dashboard. (§8.)
7. **MCP allowlists + secret references.** Per-server
   include/exclude tool filtering decided at add-time, `${VAR}` secret
   references, keys never through chat, explicit user approval for
   agent-initiated server changes. LOCUS adds what Hermes lacks: spawn
   on demand, tear down with the worker. (§7.)
8. **Toolsets per worker.** Enable/disable tool groups per role/platform
   rather than one global tool list; children inherit but can never
   exceed the parent's capabilities. (§4, §8.)
9. **Config discipline.** YAML/TOML non-secrets + env-only secrets +
   documented precedence + `config check`-style validation. One screen,
   not 140 KB. (§11.)
10. **Skill usage tracking, archive-don't-delete.** Deterministic aging
    (stale → archived, recoverable, pinned exempt) without the LLM
    consolidation pass; a periodic human/Michie review instead of
    autonomous rewriting. (§6.)
11. **Approval gate + observable tool calls.** Dangerous-command
    approval routed to the originating surface; every tool call visible.
    In LOCUS terms: approval prompts land in Michie's Herdr pane even
    when the worker raised them. (§4, §8.)
12. **Auxiliary-model routing.** Cheap model for compression/titles/
    checks, main model for the coordinator — cost control that fits a
    2-concurrent budget. (§10.)

## 14. Explicitly NOT replicate (heavy parts)

- **Surface zoo**: 25+ messaging platform adapters, single multiplexed
  gateway, desktop/mobile/web apps, ACP server, API server, batch
  trajectory generation. LOCUS lives in Herdr; every extra surface is
  permanent maintenance and attack surface. (§4, §9.)
- **70+ core tools / 28 toolsets** shipped by default, plugin catalog and
  marketplace, bundled-skill seeding. LOCUS: minimal core, skills/MCP
  pulled in on demand only. (§4, §6.)
- **Provider/OAuth zoo**: 18+ providers, credential pools, subscription
  OAuth flows, Nous Portal Tool Gateway. LOCUS needs a small resolver
  (OpenAI-compatible + Anthropic-style + local endpoint) and env keys.
  (§10.)
- **External memory providers** (Honcho/Mem0/…): cloud extraction,
  dialectic user modelling, semantic stores. LOCUS memory is Markdown +
  FTS5, local and inspectable, by design. (§5.)
- **Autonomous skill creation + LLM curator consolidation** running
  unattended (50–100 API calls per sweep). Unbounded self-modification
  is the opposite of LOCUS's deterministic, reviewable posture; keep
  skill authoring human/Michie-approved. (§6.)
- **Cloud terminal backends** (Modal/Daytona/Vercel/SSH/Docker
  orchestration) and **Chromium browser automation / computer use /
  voice / image generation** as core features. If ever needed, they
  arrive as an MCP server in a worker, not in the harness. (§4, §12.)
- **Cron with delivery to every platform.** At most a local scheduler
  that wakes Michie; no outbound messaging fan-out. (§8.)
- **Unsafe-by-default delegation defaults**: 10 concurrent children, no
  hard ceiling, no iteration limit. LOCUS keeps max 2 concurrent, finite
  budgets, depth 1. (§8.)
- **Dual Python+Node runtime and bespoke package manager** provisioning
  interpreters, FFmpeg, Chromium, etc. LOCUS is one Rust binary; that
  footprint difference is the point. (§3, §12.)
- **Config sprawl** and profile multiplexing (many named agents in one
  process). LOCUS has exactly 5 roles; hard-code the shape, configure
  the details. (§11.)

## 15. Gaps Hermes doesn't cover (LOCUS must design itself)

"No evidence in the docs audited" below means exactly that — not proof
of absence in the full codebase.

- **Herdr-native operation**: no evidence of integration with a terminal
  workspace manager (panes as worker homes, pane lifecycle = worker
  lifecycle, coordinator pane as approval/steering surface). Hermes
  builds its own TUI/desktop instead. This is LOCUS's core
  differentiator and is entirely LOCUS's to design.
- **Fixed small team with a hard concurrency cap**: Hermes delegation is
  generic and effectively unbounded by default; Kanban named agents are
  generic too. A named Michie + 4 specialist workers with max 2
  concurrent, deterministic routing, and per-worker cost/iteration
  budgets as invariants (not settings) is not an out-of-the-box Hermes
  shape.
- **Single-binary, low-idle footprint**: Hermes' own Docker floor is
  1 GB RAM / 1 core with a Python+Node install; a Rust harness idling in
  a Herdr pane should target orders of magnitude less. Hermes offers no
  model for that.
- **Markdown as the canonical, human-editable memory** beyond a
  2,200-char note file: Hermes' long-term recall is the SQLite session
  DB or an external provider; a larger curated Markdown vault indexed by
  FTS5 (files as source of truth, DB as index) is a LOCUS design choice
  Hermes doesn't validate either way.
- **On-demand MCP/skill lifecycle**: Hermes discovers MCP tools at
  startup for configured servers (§7); spawning a server only for the
  worker/task that needs it and killing it after — with the tool schema
  never entering Michie's prompt — is stricter than anything documented
  there. `UNKNOWN`: Hermes' idle behaviour for unused MCP servers.
- **Small local models**: Hermes requires ≥64k context for agentic work
  (§10). If LOCUS ever targets small local models (cf. APEX-2B), Hermes'
  prompt/tool surface assumptions do not transfer.
- **Deterministic, auditable operation**: Hermes leans into autonomous
  memory writes, skill creation, and background review forks. LOCUS's
  evidence/approval posture needs explicit gates where Hermes defaults
  to autonomy (memory write approval exists but is opt-in staging;
  skill creation is a headline feature, not a gated one).

## 16. Open questions / UNKNOWN

- Real idle RSS, cold-start time, and installed size of Hermes 1.0.6 —
  not measured; docs give Docker minimums only (§12).
- Language-percentage breakdown of the repo — not verified; core is
  Python, TUI/desktop/docs are TypeScript (§3).
- Whether Kanban's dispatcher has a default concurrency cap, and how it
  interacts with `delegation.max_concurrent_children` in practice —
  not verified from the pages read.
- Default state of memory write-approval and background-review in a
  fresh install — docs describe the mechanisms, defaults `UNKNOWN`.
- Per-asset licenses for bundled skills/plugins — check before any
  vendoring (§2).
- Security model depth (sandboxing claims, prompt-injection posture) —
  `SECURITY.md` exists at repo root but was not audited here.

## Sources

- Repo: https://github.com/NousResearch/hermes-agent
  (README, `LICENSE`, `AGENTS.md`, `pyproject.toml`, `package.json` read
  as plain text from a shallow sparse clone at the snapshot above)
- Architecture: https://hermesagent.com/docs/developer-guide/architecture
- Memory: https://hermesagent.com/docs/user-guide/features/memory
- Memory providers: https://hermesagent.com/docs/user-guide/features/memory-providers
- Skills: https://hermesagent.com/docs/user-guide/features/skills
- Curator: https://hermesagent.com/docs/user-guide/features/curator
- MCP: https://hermesagent.com/docs/user-guide/features/mcp
- Delegation: https://hermesagent.com/docs/user-guide/features/delegation
- Kanban: https://hermesagent.com/docs/user-guide/features/kanban
- TUI: https://hermesagent.com/docs/user-guide/tui
- Providers: https://hermesagent.com/docs/integrations/providers
- Configuration: https://hermesagent.com/docs/user-guide/configuration
- Docker / footprint: https://hermesagent.com/docs/user-guide/docker
- Tools: https://hermesagent.com/docs/user-guide/features/tools
- Tools reference: https://hermesagent.com/docs/reference/tools-reference
- Settings reference: https://hermesagent.com/docs/reference/settings
- Browser: https://hermesagent.com/docs/user-guide/features/browser
- Local Ollama: https://hermesagent.com/docs/guides/local-ollama-setup
