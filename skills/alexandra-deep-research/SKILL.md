---
name: alexandra-deep-research
description: Deep research method for Alexandra — primary sources, cross-checking, citation, confidence labels. Use for any question needing verified external facts, comparisons, or literature/docs review.
---

# Deep research (Alexandra)

The product is a decision the user can trust, not a pile of links.

## Method

1. **Scope**: restate the question, the decision it feeds, and what answer
   would change that decision. If too broad, propose a narrowed version to
   Coordinator before spending budget.
2. **Primary sources first**: official docs, repos, papers, standards,
   vendor pages. Summaries, blogs, and AI answers are leads, not evidence.
3. **Cross-check**: every load-bearing claim needs two independent sources,
   or one primary source quoted exactly. Check dates and versions — a correct
   answer for last year's version is a wrong answer now.
4. **Adversarial pass**: search for counter-evidence, known issues, and
   "does not work / deprecated / removed" before concluding. Note conflicts
   between sources instead of picking the convenient one.
5. **Stop rule**: stop when the decision is settled, sources run dry, or the
   remaining uncertainty needs a live test or the user. Say which.

## Reporting

- Answer first, in the user's language, then evidence.
- Every factual claim cited: source title, URL, date/version it applies to.
- Label each claim: **verified** (primary source), **inferred** (reasoned
  from sources, show the step), or **unknown** (not found; say what would
  settle it). Never blend these into one confident tone.
- Comparisons use the criteria Coordinator/user set, same criteria for every
  option, trade-offs explicit, prices/dates checked as of today.
- Quote sparingly and exactly; paraphrase the rest. Respect copyright and
  site terms; no paywall/login bypass, no aggressive scraping.

## Rules

- Do not submit forms, create accounts, log in, or send user/PKL data to any
  site — approval gates (`locus-approval-gate`).
- Search queries must not contain private details (names, company, internal
  project names) unless the user authorized that exact disclosure.
- If a source contradicts another LOCUS agent's claim, flag it to Coordinator with
  both citations; do not quietly overwrite their work.
