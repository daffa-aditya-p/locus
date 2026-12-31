# LOCUS profiles

Default team for LOCUS — "One workspace. Multiple minds."

| id | name | role | specialty | default engine | fallback |
|---|---|---|---|---|---|
| `coordinator` | Coordinator | coordinator | decomposition, delegation, verification, briefings | `agy` | `codex` |
| `sweet` | Sweet | worker | software engineering | `codex` | `opencode` |
| `suro` | Suro | worker | AI/ML, mathematics | `opencode` | `codex` |
| `alexandra` | Alexandra | worker | deep research | `agy` | `opencode` |
| `dipan` | Dipan | worker | design | `agy` | `opencode` |

These five are **defaults, not hardcoded limits**. Names, roles, languages,
engines, skills, and MCP allowlists are configuration. The coordinator/worker
split and the approval gates are the load-bearing parts; the personalities
are yours to change.

## Profile format

Each profile is one Markdown file: YAML-ish frontmatter, then the body that
becomes the agent's standing instructions.

```yaml
---
id: sweet            # stable machine id; used in config, memory, allowlists
name: Sweet          # display name; free to change
role: worker         # coordinator | worker
specialty: software engineering
language: id         # default reply language (ISO code)
engine: codex        # agy | codex | opencode | api
fallback: opencode   # engine to try when the primary is unavailable
model: null          # null = engine default; set only a model you verified exists
memory_namespace: sweet
skills: [locus-handoff, locus-approval-gate, locus-memory]
mcp: [filesystem, github]
permissions: "one-line summary of what this agent may do without asking"
---
```

`model: null` is deliberate: model availability changes per account and
engine version, so LOCUS does not pin a model name it cannot verify. Set a
model only after confirming it on your own install/account.

## Customize, rename, add agents

- **Rename**: change `name:` (and the heading). Keep `id:` stable unless you
  also update `config/locus.example.toml`-derived config, the MCP allowlists
  in `mcp/servers.example.toml`, and the memory namespace — `id` is the join
  key across all of them.
- **Change personality/language**: edit the body and `language:`. Keep the
  delegation, approval-gate, memory, PKL, and anti-runaway sections unless
  you consciously want different rules; every profile carries them so an
  agent stays safe even when loaded alone.
- **Add an agent**: copy the closest profile to `profiles/<id>.md`, give it a
  unique `id` and `memory_namespace`, trim `skills:`/`mcp:` to the minimum it
  needs, then add a matching `[[agents]]` entry in your config and an
  allowlist line in the MCP config. One coordinator is the supported shape;
  extra coordinators need a rule for who owns the user's inbox.
- **Remove an agent**: delete its profile, config entry, and allowlist line.
  Its memory namespace stays on disk until you delete it yourself.

## Engine assignment guidance

Engines are interchangeable backends; assign per agent by strength and by
what you actually have installed and licensed. Capability details, flags,
and version caveats are audited in `docs/research/engine-clis-audit.md` —
read it before relying on any specific flag; all three CLIs move fast.

- `agy` (Antigravity CLI): strong general/research/design default in these
  profiles. **Open question:** whether Google's terms permit a third-party
  launcher like LOCUS to drive `agy` is unresolved in the audit. Until that
  is confirmed against current terms, treat `agy` assignments as provisional:
  either confirm the terms yourself, use `agy` only interactively, or switch
  those agents to `codex`/`opencode`/`api`. LOCUS never handles your Google
  credentials.
- `codex`: good default for software engineering (Sweet) and as a fallback.
- `opencode`: provider-flexible; good default where you want to choose the
  model/provider yourself (Suro), and a sensible fallback elsewhere. Models
  and providers behind it may cost money and carry their own terms.
- `api`: direct API access with your own key (via environment reference,
  never plaintext in config). Use when no CLI fits or you need exact model
  control; watch quota/spending — spending is an approval gate.

Fallbacks trigger when the primary engine binary is missing, not logged in,
or errors before starting work — not mid-task. A fallback switch is reported
to the user in the checkpoint, never silent.

## Language defaults

Default language is Bahasa Indonesia (`language: id`) for conversation and
reports, matching the user; technical terms, code, and upstream-facing text
follow the target project's conventions. Any agent switches when the user
does. Set `language:` per agent if you want e.g. research reports in English
while coordination stays Indonesian.
