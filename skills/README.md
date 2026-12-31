# LOCUS skills

Skills are progressive-disclosure instruction packs in the
[agentskills.io](https://agentskills.io) style: a directory per skill with a
`SKILL.md` whose frontmatter is just `name` + `description`, and a body of
real instructions. Optional `references/` files hold detail that is loaded
only when the skill body points to it.

## Index

Shared (all agents):

| skill | purpose |
|---|---|
| `locus-handoff` | checkpoint/handoff format between agents and Coordinator |
| `locus-approval-gate` | actions that always need explicit user approval |
| `locus-memory` | namespaces, provenance, recall budgets, never-store list |
| `git-worktree-isolation` | parallel code work without collisions |

Specialist:

| skill | agent(s) | purpose |
|---|---|---|
| `coordinator-briefing` | Coordinator | daily briefing, deadlines, decision inbox |
| `sweet-code-review` | Sweet | review method and verdict format |
| `suro-ml-experiments` | Suro | experiment design, data hygiene, honest metrics |
| `alexandra-deep-research` | Alexandra | primary sources, cross-checking, confidence labels |
| `dipan-design-review` | Dipan | hierarchy, accessibility, implementable specs |
| `sija-tutoring` | Coordinator, Suro, Alexandra | SIJA subject tutoring in Indonesian |
| `pkl-workspace` | Coordinator, Sweet (+ all by reference) | PKL/company data containment |

Agent-to-skill assignment lives in each profile's `skills:` frontmatter and
mirrored in `config/locus.example.toml`. Keep the three in sync when editing.

## On-demand loading (zero dormant)

Skills cost nothing while idle:

- At startup an agent sees only skill **names and descriptions** (the
  frontmatter), enough to know what exists — not the bodies.
- A skill body is loaded only when the task invokes it: Coordinator assigns it,
  the agent matches the description to the current task, or the user names it.
- `references/` files load one level deeper, only when the body refers to
  them for the case at hand.
- Nothing runs in the background: no daemon, no watcher, no preloaded prompt
  bulk. An unused skill is just a file on disk.

## Installing / adding a skill

Installing a skill is an approval gate (it adds instructions an agent will
follow, and may add scripts): the user approves the exact skill and source
first. To add one manually:

1. Create `skills/<name>/SKILL.md` with `name` (matching the directory) and a
   `description` that says what it does and when to use it.
2. Keep the body tight (<120 lines); move bulk to `references/`.
3. Add the skill name to the intended agents' `skills:` in their profiles
   and in config. Least privilege: don't give every agent every skill.
4. If the skill ships scripts, audit them before first use and pin the
   version/source in the skill directory.
