# LOCUS MCP design

MCP servers give agents tools (files, GitHub, web fetch). In LOCUS they are
**on-demand only**: spawned for a task, torn down after it. There are no
permanent MCP processes, no always-on tool servers idling in the background.

## Lifecycle (wired: `locus launch --mcp`, `locus mcp list|render`)

Definitions live in `<home>/mcp-servers.toml` (copy `servers.example.toml`
there). Injection per run: codex `-c mcp_servers.*` overrides, agy
`<cwd>/.agents/mcp_config.json`, opencode `<cwd>/.opencode/opencode.jsonc`
(workspace files refused if they already exist, removed after the run);
the engine spawns the stdio servers, locus never runs them permanently.

1. Coordinator assigns a task; the agent's profile/config lists its MCP allowlist.
2. At task start, LOCUS spawns only the allowlisted servers that task needs
   (stdio transport by default), scoped as narrowly as the server allows
   (e.g. filesystem rooted at the task workspace, not the home directory).
3. At task end — done, blocked, or failed — every spawned server is
   terminated and its session state discarded. A crashed or hung server is
   killed and reported in the checkpoint, never left running.
4. The next task spawns fresh servers. Nothing carries over except what was
   written to files/memory through normal, visible channels.

## Allowlists (least privilege)

Each agent gets only the servers its specialty needs. The allowlist lives in
three places that must agree: profile `mcp:` frontmatter,
`config/locus.example.toml` `[[agents]] mcp`, and `[allowlists]` in
`servers.example.toml`. Defaults:

| agent | servers | why |
|---|---|---|
| coordinator | filesystem, github | read plans/results, check repo/PR status |
| sweet | filesystem, github, fetch | code work, repo status, docs lookup |
| suro | filesystem, fetch | data/results, papers and docs |
| alexandra | fetch, filesystem | web research, notes |
| dipan | filesystem, fetch | design files, references |

An agent cannot use a server outside its allowlist even if the server is
defined. Widening an allowlist is a permission change: approval gate
(`locus-approval-gate` skill). Installing a new MCP server is likewise gated,
and its code/source is audited and version-pinned before first run.

## Secrets

- Secrets are referenced by environment variable name only
  (`env_refs = ["GITHUB_TOKEN"]`). Values never appear in config files,
  profiles, checkpoints, or memory — no plaintext, ever.
- LOCUS passes the referenced variables to the spawned server process only,
  for that task's lifetime, and only the variables that server declared.
- Prefer the narrowest credential the service offers (read-only, single-repo)
  and rotate anything that was ever pasted into chat or a file.

## Rendering to engines

This directory defines servers once, in LOCUS's own TOML shape.
`locus-engine` is responsible for rendering that definition into each
engine's dialect (the MCP config format `agy`, `codex`, `opencode`, or an
API client expects) at spawn time, and for capability differences: if an
engine cannot scope a server the way LOCUS requires, the server is not
offered to agents on that engine, and Coordinator is told. Engine flag/format
details come from `docs/research/engine-clis-audit.md`; do not hardcode a
dialect here.

## Files

- `servers.example.toml` — commented example definitions + allowlists.
  Copy to your real config location and edit; examples are disabled
  (`enabled = false`) until you deliberately turn them on.
