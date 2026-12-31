# LOCUS state file schema (`~/.locus/state.json`)

This schema is LOCUS's own contract between the `locus` CLI (writer) and the
Herdr mods in `app/mods/` (readers). It is not a Herdr format. Verified
2026-12-31: the CLI's real `state.json` (init/task/inbox/state) matches
these fields, and all 8 mods read them against herdr-app 0.1.21
(`docs/research/herdr-wave2.md` §9). Mods reject any `schema_version`
other than 1 as unsupported rather than rendering it as v1.

## Rules

- The `locus` CLI writes `~/.locus/state.json`; mods only read it.
- Write atomically: write `~/.locus/state.json.tmp`, then rename over
  `state.json`, so a mod never reads a half-written file.
- `schema_version` and `updated_at` are required. Everything else is
  optional; **missing or `null` means "unavailable"** and mods render it as
  unavailable — never as `0`, `idle`, or an empty-but-healthy value.
  A real measured `0` is written as `0` and rendered as `0`.
- `updated_at` is ISO 8601 with timezone (e.g. `2026-12-31T09:52:04+07:00`).
  Mods label state older than 120 seconds **STALE** (with the timestamp)
  and still show its contents under that label; missing/unparseable state
  renders "state unavailable" with no numbers at all.
- Unknown fields are ignored by mods, so the CLI may add fields freely.
  Renaming/removing a field below is a breaking change: bump
  `schema_version`.
- No secrets in this file: no API keys, tokens, or credentials. Mods are
  trusted unsandboxed code, but state.json is plain text on disk.
- `github` is an **additive** field in `schema_version` 1 (added
  2026-12-31): per the unknown-fields rule above, existing mods ignore
  it, and no field was renamed or removed, so no version bump. Its
  data comes from the `<home>/github.json` cache written by
  `locus github`; writing state.json never touches the network.

UI preferences (theme, inspector expanded) live in `~/.locus/ui.json`,
owned by the mods and never written by the CLI; they are not part of
this schema. Do not put them in `config.toml` (rename rewrites it).

## Fields

| Field | Type | Meaning |
|---|---|---|
| `schema_version` | number (required) | Currently `1` |
| `updated_at` | string ISO 8601 (required) | When the CLI wrote this snapshot |
| `workspace` | object, optional | `{ "name": string }` — shown in top bar if Herdr `spaces()` gives nothing |
| `selected_agent_id` | string, optional | Agent shown in inspector (mod `props()` selection wins if present) |
| `agents` | array, optional | See below |
| `tasks` | array, optional | See below |
| `inbox` | array, optional | Decision items, see below |
| `usage` | object, optional | Aggregate numbers, see below |
| `github` | object, optional | Cached PR/issue snapshot, see below. Absent (older CLI) = unavailable |

### `agents[]`

| Field | Type | Notes |
|---|---|---|
| `id` | string | Stable id, e.g. `"coordinator"` |
| `name` | string | Display name; roster mods match Coordinator/Sweet/Suro/Alexandra/Dipan by name or lowercase id |
| `role` | string, optional | Free text |
| `status` | string | `working` \| `assigned` \| `idle` are what the CLI actually writes (assigned = active task, no live process; idle shows as dormant in UI). `blocked`/`done`/`unknown` are accepted by mods if a future writer emits them |
| `engine` | string, optional | e.g. engine/provider name; absent = unavailable in inspector |
| `model` | string, optional | Model id; absent = unavailable |
| `context` | object, optional | `{ "used_tokens": number, "limit_tokens": number }`, either may be absent |
| `tokens` | object, optional | `{ "input": number, "output": number, "total": number }`, any may be absent |
| `memory` | object or string, optional | `{ "summary": string, "entries": number, "status": string }`, any may be absent |
| `mcp` | array, optional | `[{ "name": string, "status": string }]` |
| `current_task_id` | string, optional | Id into `tasks[]` |
| `current_task_title` | string, optional | Denormalized title so mods need no join |

### `tasks[]`

| Field | Type | Notes |
|---|---|---|
| `id` | string | Stable id |
| `title` | string | Display title |
| `state` | string | `backlog` \| `todo` \| `in_progress` \| `blocked` \| `review` \| `done`. Board shows backlog→done (no blocked column); Kanban shows todo→done with blocked. Unknown states render under "other/unknown state", never dropped |
| `assignee` / `agent_id` | string, optional | Shown on Kanban |
| `priority` | string, optional | Free text, e.g. `"high"` |
| `updated_at` | string, optional | ISO 8601 |

### `inbox[]` (decision items)

| Field | Type | Notes |
|---|---|---|
| `id` | string | Stable id |
| `title` | string | What needs deciding |
| `kind` | string | `decision` \| `approval` \| `question` \| `info` |
| `status` | string | `pending` \| `resolved` \| `dismissed`; mods list everything not resolved/dismissed as pending |
| `agent_id` | string, optional | Who raised it |
| `summary` | string, optional | One-line context |
| `created_at` | string, optional | ISO 8601 |

### `usage`

All optional numbers; each missing one renders "unavailable" individually
in Summary/Statusbar.

| Field | Type | Notes |
|---|---|---|
| `workers_active` | number | Statusbar prefers this; falls back to counting `agents` with status `working` |
| `workers_limit` | number | LOCUS policy cap; mods default to `2` if absent |
| `tokens_total` / `tokens_input` / `tokens_output` | number | |
| `cost_usd` | number | |
| `period` | string, optional | e.g. `"2026-12-31"` or `"session"` — label for the numbers above |

### `github` (cached snapshot — read the status before the lists)

Written by `locus github` (real `gh` CLI JSON: open PRs/issues only,
default limit 20) into `<home>/github.json`, then embedded verbatim
here on every state write. `locus state` and other mutations never
fetch; they embed the last cache, so this section can be older than
`updated_at` — judge its age by `fetched_at`/`attempted_at`, not by
the state file's freshness.

| Field | Type | Notes |
|---|---|---|
| `status` | string | `ok` \| `unavailable` (no cache yet, `gh` missing, timeout, corrupt cache) \| `unauthenticated` (`gh` exit 4 / not logged in) \| `no_repo` (no repo context and no `--repo`) \| `network` \| `error` (other `gh`/parse failure) |
| `repo` | string or `null` | As passed via `--repo` (`owner/name` or `host/owner/name`); `null` = `gh` resolved it from the working directory, unknown to LOCUS |
| `prs` / `issues` | array or `null` | `null` = unknown/unavailable. `[]` = fetched and really empty. Never render `null` as 0 items |
| `fetched_at` | string ISO 8601 or `null` | When the included lists were fetched; `null` = never fetched |
| `attempted_at` | string ISO 8601 or `null` | Last refresh attempt; `null` = never attempted |
| `detail` | string or `null` | Human-readable failure detail (includes `gh`'s stderr); `null` on `ok` |

Failure semantics: if a refresh fails for both lists, the last-known
lists for the **same repo** are carried over with their original
`fetched_at` under the failure `status` — mods may show them only
labeled last-known/unavailable with that timestamp, never as current,
and must not present their counts as current. If only one list
fails, the fresh list is kept, the failed one is `null`, `status` is
the failure classification, and `detail` says which list failed.
Data for a different repo is never carried over.

`prs[]` / `issues[]` items (unknown values are `null`, never omitted
or invented):

| Field | Type | Notes |
|---|---|---|
| `number` | number | PR/issue number |
| `title` | string | |
| `state` | string or `null` | As reported by `gh`, e.g. `"OPEN"` |
| `author` | string or `null` | GitHub login |
| `url` | string or `null` | |
| `updated_at` | string or `null` | ISO 8601 as reported by `gh` (`updatedAt`) |
| `is_draft` | boolean or `null` | PRs only; `null` for issues/not reported |
| `review_decision` | string or `null` | PRs only, e.g. `"APPROVED"`; `null` = no decision recorded/not reported |
| `labels` | array of string or `null` | Issues only; `[]` = fetched, none; `null` for PRs/not reported |

## EXAMPLE (illustrative values only — not live data)

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-31T09:52:04+07:00",
  "workspace": { "name": "EXAMPLE workspace" },
  "selected_agent_id": "coordinator",
  "agents": [
    {
      "id": "coordinator",
      "name": "Coordinator",
      "status": "working",
      "engine": "EXAMPLE-engine",
      "model": "EXAMPLE-model",
      "context": { "used_tokens": 12345, "limit_tokens": 200000 },
      "tokens": { "input": 10000, "output": 2345, "total": 12345 },
      "memory": { "summary": "EXAMPLE memory summary", "entries": 42 },
      "mcp": [{ "name": "EXAMPLE-mcp", "status": "connected" }],
      "current_task_id": "task-example-1",
      "current_task_title": "EXAMPLE task title"
    },
    { "id": "sweet", "name": "Sweet", "status": "idle" }
  ],
  "tasks": [
    { "id": "task-example-1", "title": "EXAMPLE task title", "state": "in_progress", "assignee": "coordinator", "priority": "high" },
    { "id": "task-example-2", "title": "EXAMPLE queued task", "state": "todo" }
  ],
  "inbox": [
    { "id": "inbox-example-1", "title": "EXAMPLE decision needed", "kind": "decision", "status": "pending", "agent_id": "coordinator", "summary": "EXAMPLE summary", "created_at": "2026-12-31T09:00:00+07:00" }
  ],
  "usage": {
    "workers_active": 1,
    "workers_limit": 2,
    "tokens_total": 12345,
    "tokens_input": 10000,
    "tokens_output": 2345,
    "period": "EXAMPLE period"
  },
  "github": {
    "status": "ok",
    "repo": "EXAMPLE-owner/EXAMPLE-repo",
    "prs": [
      { "number": 12, "title": "EXAMPLE PR title", "state": "OPEN", "author": "EXAMPLE-author", "url": "https://github.com/EXAMPLE-owner/EXAMPLE-repo/pull/12", "updated_at": "2026-12-31T01:02:03Z", "is_draft": false, "review_decision": null, "labels": null }
    ],
    "issues": [],
    "fetched_at": "2026-12-31T03:00:00+00:00",
    "attempted_at": "2026-12-31T03:00:00+00:00",
    "detail": null
  }
}
```

Note Sweet has no engine/model/context in the example on purpose: the
inspector must show those as "unavailable" for her, and Suro/Alexandra/Dipan
(absent from `agents`) must show "status unavailable" in the sidebar.
