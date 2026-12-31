# Eko Kurniawan Khannedy — AI Agent Harness Workflow (Research Notes)

Research date: 2026-12-31 (Asia/Jakarta).
Target video: https://www.youtube.com/watch?v=4SwP4-2CL54
Context: inspiration for LOCUS (lightweight Rust personal AI agent harness on
Herdr, coordinator + named worker agents), as stated by the requester. That
LOCUS framing comes from the requester, not from the sources below.

## Evidence discipline / limitation (read first)

- `browser.open` on the YouTube URL returned only metadata: title,
  description, keywords, and social links. **No transcript, captions,
  chapters, duration, publish date, or view count were accessible through
  the tools available here.** Nothing below claims to be a transcript.
- Workflow details in §2B come from a **third-party AI summary site**
  (youtubesummary.com) that appears to be derived from the video's
  subtitles. It is a secondary source: useful, specific, and consistent
  with the requester's description of LOCUS, but **not verified against
  the video itself**. Treat every §2B item as "reported by that summary,
  pending user confirmation", not as established fact.
- §2C is community corroboration from search-result summaries of social
  posts (also secondary).
- Anything labeled **Inference** is inference, not source content.
- Searches for a blog post or repo by Eko about this harness
  (`site:programmerzamannow.com agent harness`, `khannedy github AI agent
  harness`, Indonesian variants) found **no such blog post or repo** in the
  results returned. That is "not found in these searches", not proof that
  none exists.

## 1. Verified metadata (primary / near-primary sources)

### Video

- Title: **"Programmer Wajib Punya AI Agent Harness"**
  ("Programmers Must Have an AI Agent Harness").
- URL / video ID: https://www.youtube.com/watch?v=4SwP4-2CL54 (`4SwP4-2CL54`)
- Description (retrieved verbatim by `browser.open`, page crawled
  2026-12-30 14:32 UTC): in Indonesian, it says roughly — if you use AI
  every day, it is time to build your own agent harness; don't use existing
  tools because they surely won't fit your needs; just build your own,
  it's easy. The exact opening line is: "Kalo kalian tiap hari pake AI,
  udah saatnya bikin agent harness sendiri."
- Keywords in metadata: `programmer zaman now`, `pzn`.
- Description also contains channel boilerplate: a premium-join link
  (truncated in the fetch as `https://www.youtube.com/ProgrammerZam...` —
  full URL not retrieved, do not guess it), a Saweria donation link
  (https://saweria.co/ProgrammerZamanNow), and social handles
  `@programmerzamannow` (Instagram/Facebook) and
  https://t.me/ProgrammerZamanNow (Telegram).
- Not retrieved: publish date, duration, chapters/timestamps, view/like
  counts, captions/transcript, pinned comment, description links to any
  repo or config.

### Channel / author identity

- The video is from **Programmer Zaman Now**, Eko Kurniawan Khannedy's
  channel (per the requester and consistent with the metadata keywords
  and handles above).
- Independent event pages retrieved in search describe Eko Kurniawan
  Khannedy as Technical Architect at Blibli and founder/creator of
  Programmer Zaman Now, e.g. https://www.idsw.dev/ and
  https://surabayadev.org/event/surabayadev-12th-anniversary .
  (Background identity only; not workflow evidence.)

### Promo / reaction posts (dates from search-result summaries)

- 2026-12-27: "NEXT VIDEO" promo posts with the same title and the same
  description text on Facebook
  (https://www.facebook.com/khannedy/posts/pfbid02w6r1C9NCFNQVkCPWAroqfJuvYEp8eZvdkWisJntXQbPuQNNz7id6ZxDCBtXgtzSol
  and
  https://www.facebook.com/ProgrammerZamanNow/posts/pfbid02Zwm4ZjXPFVHkHzF1RR4jNsijXKjG7PBa4XVHhxFfjbYKprr1Uh5f1AZrft6oRNKFl)
  and Instagram (https://www.instagram.com/p/Dhdcz6_hgdu/).
  **Inference:** the video was published around/after 2026-12-27; the
  exact publish date was not retrieved.
- 2026-12-30: Threads post by @programmerzamannow reacting to viewers
  building their own harness setups after the video, encouraging
  customization to individual workflows while (per the search summary)
  warning against taking personalization too far:
  https://www.threads.com/@programmerzamannow/post/DhlAq6aEr8x
  Caption quote in the search result: "Loh jadi rame ya di thread, pada
  setup harness sendiri gara2 video saya."

## 2. Workflow details

### 2A. From the video description itself (primary, verified)

- Core thesis: daily AI users should **build their own agent harness**
  rather than use existing tools, because existing tools won't fit their
  needs; building your own is presented as easy.
  Source: https://www.youtube.com/watch?v=4SwP4-2CL54 (description).
- That is all the primary text retrieved says. It names **no tools, no
  agent roles, no memory approach**.

### 2B. Reported by third-party summary (secondary — pending confirmation)

Source for every bullet in this subsection:
https://youtubesummary.com/summary/4SwP4-2CL54
(AI-generated summary, apparently subtitle-derived; opened and read in
full on 2026-12-31. It explicitly notes the tool name is unclear in the
subtitles — rendered "Herder" or "Harder".)

- **Shape:** a customized, terminal-centered harness for coordinating
  development work, instead of switching among many per-project terminals
  or using a graphical agent interface.
- **Coordinator + workers:** one coordinator agent named **Rani**; the
  developer discusses work with Rani, who delegates to independent,
  project-specific worker agents and tracks work across projects.
- **Scale:** setup can run **up to 20 workers**; the demo reportedly
  shows multiple workers active at once.
- **Work tracking / board:** a custom board showing projects and worker
  statuses; Kanban views, activity details, conversation logs, and work
  history used to monitor tasks and recover context.
- **Inbox:** an inbox gathering items needing attention — GitHub issues,
  pull requests needing review, and new work requests. The presenter can
  select or describe a task and send it to the coordinator, who assigns
  it to a worker.
- **Worker detail / metrics:** per-worker activity, task progress,
  history, and token usage or cost.
- **Self-customization:** the interface can be changed by asking an agent
  to inspect the tool's configuration and make the requested
  modifications (examples given: removing/repositioning tabs, adding an
  inbox for GitHub issues/PRs).
- **Work-laptop integrations:** in his work setup, requests/review items
  from **Slack, Microsoft Teams, and Jira** can also be routed into the
  inbox (in addition to GitHub).
- **Memory / context:** only as far as "conversation logs + work history
  help recover context" and "a purpose-built harness can centralize tasks
  and preserve context". No storage format, memory files, compaction, or
  retrieval approach is described in the summary.
- **Takeaway as summarized:** adapt an existing tool **or** build a
  harness from scratch to suit your own workflow; AI-assisted coding
  increases the amount of work to track, so centralizing helps.
  - ⚠️ **Discrepancy to resolve:** the primary description (§2A) says
    don't use existing tools, build your own; the summary's takeaway
    softens this to "adapt existing or build". Which is Eko's actual
    position in the video is unknown from available sources.
- **Tool name:** subtitles render it "Herder"/"Harder", spelling unclear
  per the summary itself. **Inference:** this is very likely **Herdr**,
  given the requester's LOCUS framing and §2C — but no retrieved primary
  source spells "Herdr" in Eko's own words.

### 2C. Community corroboration (secondary)

- A Threads post dated 2026-12-29 by @noviyantoian says (per search
  summary) the author followed @programmerzamannow's instructions to
  create an AI harness with their desired flow **using Herdr**, showing a
  multi-agent interface (Project Manager / Senior Software Engineer
  roles in that follower's own setup — that follower's role names, not
  necessarily Eko's):
  https://www.threads.com/@noviyantoian/post/DhiybN0GKX2
- Comment discussion on the 2026-12-27 Facebook promo (per search
  summary) debated what "harness" means, with commenters citing Codex,
  Antigravity, and Opencode as examples of harnesses, and some skepticism
  about building from scratch vs forking. These are **commenters'**
  examples, not tools Eko is verified to use.
  Source: https://www.facebook.com/khannedy/posts/pfbid02w6r1C9NCFNQVkCPWAroqfJuvYEp8eZvdkWisJntXQbPuQNNz7id6ZxDCBtXgtzSol

### 2D. What is *not* evidenced anywhere retrieved

No retrieved source establishes: which model(s)/provider(s) Eko runs,
which coding-agent CLI(s) the workers are, how workers are spawned or
isolated (worktrees/containers/permissions), prompts/skills/system
instructions, memory file formats, approval/safety gates, how the board
or inbox is implemented (custom code vs Herdr configuration/plugins),
how token/cost metrics are sourced, or whether any of his setup is
published as a repo/config. Do not fill these in from the title or from
generic harness articles (several generic Indonesian/English harness
articles appeared in search; they are not by Eko and were not used).

## 3. What remains unknown / needs the user to summarize or confirm

Transcript/captions were not accessible with the available tools, so the
following need the user's own viewing notes (or a transcript the user
provides) before LOCUS design treats them as Eko's workflow:

1. Confirm/deny each §2B item, especially: coordinator named Rani,
   up-to-20 workers, board + Kanban, inbox contents, token/cost display,
   self-customization by prompting an agent to edit the config.
2. The exact tool stack: is it Herdr? Which version/config/plugins?
   What did he build himself vs configure? Is any config/repo shared
   (description links, pinned comment)?
3. Worker model: project-specific vs role-specific vs both? Named how?
   Spawned by coordinator automatically or manually? One worker per
   project, per task, or per repo?
4. Underlying agents/models: which CLI/model per role (coordinator vs
   worker), and does he mix providers?
5. Memory/context approach in detail: files, logs, history format,
   how context is recovered after restart, any long-term memory.
6. Inbox mechanics: how GitHub issues/PRs (and Slack/Teams/Jira at work)
   get in — polling, webhooks, MCP, manual paste? How assignment from
   inbox item to worker actually happens.
7. Human control: approval gates before edits/commits/pushes, how he
   reviews worker output, how failures/stuck workers surface.
8. The "adapt existing vs build your own" discrepancy (§2B): what does
   he actually recommend, and what does he warn against over-customizing
   (hinted at in his 2026-12-30 Threads post)?
9. Video structure: chapters/timestamps and any segment LOCUS should
   specifically mirror or deliberately not mirror.
10. Costs/limits he mentions: token spend, rate limits, machine load
    with many parallel workers.

## 4. Design questions for the user (LOCUS)

1. **Coordinator identity:** LOCUS coordinator gets a name/persona like
   Rani, or a neutral role name? Is the coordinator the *only* entry
   point (user never talks to workers directly), as §2B describes?
2. **Worker granularity:** project-specific workers (per §2B), role-
   specific (researcher/coder/reviewer), or project × role? Named
   persistently or ephemeral per task?
3. **Concurrency:** is "up to 20 workers" a LOCUS target, or a smaller
   cap? What limits it — tokens/cost, CPU/RAM, or user attention?
4. **Build-vs-adapt boundary:** which parts does LOCUS build in Rust
   itself vs delegate to Herdr (panes, sessions, layout) and to the
   underlying agent CLIs? Where does LOCUS state live?
5. **Inbox scope for MVP:** GitHub issues/PRs only, or also local task
   intake (describe-a-task to coordinator)? Slack/Teams/Jira in scope
   at all for a personal harness?
6. **Board:** Kanban/board view in the TUI from day one, or status list
   first? Which states (queued/running/blocked/needs-review/done)?
7. **History & memory:** conversation logs + work history as plain
   files (Markdown/JSONL) or a DB? What must survive restart, and what
   does "recover context" need to restore for coordinator vs worker?
8. **Metrics:** token usage/cost per worker — required in MVP? Sourced
   from agent CLI output, provider APIs, or estimated?
9. **Self-customization:** should LOCUS support "ask an agent to edit
   LOCUS config/layout" as Eko reportedly does? If yes, what guardrails
   (diff preview, approval, config schema validation, rollback)?
10. **Approval & safety:** which worker actions need user approval
    (file edits, shell, commits, pushes, external sends), and does the
    coordinator enforce it or just relay?
11. **Isolation:** per-worker git worktree/branch, sandboxing, or shared
    working tree? How are conflicts between parallel workers handled?
12. **Over-customization guardrail:** Eko reportedly warned against
    personalizing too far — what is LOCUS's "good enough, stop
    customizing" line for v1?

## Sources

- Video (primary metadata): https://www.youtube.com/watch?v=4SwP4-2CL54
- Third-party summary (secondary): https://youtubesummary.com/summary/4SwP4-2CL54
- Promo post, Facebook (Eko): https://www.facebook.com/khannedy/posts/pfbid02w6r1C9NCFNQVkCPWAroqfJuvYEp8eZvdkWisJntXQbPuQNNz7id6ZxDCBtXgtzSol
- Promo post, Facebook (PZN): https://www.facebook.com/ProgrammerZamanNow/posts/pfbid02Zwm4ZjXPFVHkHzF1RR4jNsijXKjG7PBa4XVHhxFfjbYKprr1Uh5f1AZrft6oRNKFl
- Promo post, Instagram: https://www.instagram.com/p/Dhdcz6_hgdu/
- Reaction post, Threads (PZN, 2026-12-30): https://www.threads.com/@programmerzamannow/post/DhlAq6aEr8x
- Follower Herdr setup, Threads (2026-12-29): https://www.threads.com/@noviyantoian/post/DhiybN0GKX2
- Author identity background: https://www.idsw.dev/ ,
  https://surabayadev.org/event/surabayadev-12th-anniversary
