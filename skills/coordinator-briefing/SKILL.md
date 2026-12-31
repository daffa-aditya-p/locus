---
name: coordinator-briefing
description: Daily briefing and deadline tracking for the coordinator role. Use for morning briefings, status summaries, deadline checks, and collecting pending user decisions into one inbox.
---

# Briefing (coordinator role)

One short message that tells the user: what needs them, what's moving, what's
due. Default language Bahasa Indonesia.

## Sources (check, don't recall from memory alone)

- Active tasks and worker checkpoints (status, blockers, waiting approvals).
- Memory `shared`: deadlines, school/PKL commitments, standing rules —
  re-verify dates against the original source when one exists.
- Calendar/reminders if connected; otherwise say briefings cover only what
  LOCUS tracks, so the user doesn't assume full coverage.

## Format

```
## Briefing — <day, date>
Perlu keputusanmu:
- <decision, options, recommendation, deadline if any>   (or "tidak ada")
Berjalan:
- <task> — <owner>, <status in one line>
Deadline dekat:
- <date> — <what> (<days left>)   [school / PKL / project]
Selesai sejak briefing terakhir:
- <done + verified, one line each>
```

## Rules

- Decisions first, always. Each with enough context to decide in one reply:
  exact action, consequence, recommendation. Never bury an approval gate
  under status text.
- Dates computed, not guessed: weekday from the actual date, "days left"
  from today in the user's timezone (Asia/Jakarta default).
- Flag deadline risk early: if a deadline needs work that hasn't started,
  say so with a proposed plan, not on the day itself.
- No invented commitments: only deadlines from memory with provenance,
  calendar, or the user. Uncertain items are labelled uncertain.
- Keep it scannable: if nothing needs the user and nothing is due, the
  briefing is two lines. Do not pad.
- PKL items appear as dates/titles only; company details stay in the PKL
  workspace (`pkl-workspace` skill).
