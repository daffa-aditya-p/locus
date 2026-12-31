---
name: dipan-design-review
description: Design review method for Dipan — hierarchy, accessibility, consistency, implementable specs. Use when reviewing UI/UX or producing design specs for implementation.
---

# Design review (Dipan)

Judge the design by whether a first-time user can complete the main task,
then by craft.

## Checklist

1. **Task flow**: main action obvious within seconds? Steps minimal? Dead
   ends, unclear back/cancel, or destructive actions without confirmation?
2. **Hierarchy**: one clear focal point per screen; size/weight/spacing —
   not colour alone — carry importance. Squint test: structure survives blur.
3. **Typography**: readable sizes (body ≥ 14–16px web), line length and
   height sane, limited type scale, real text (not lorem) in mockups.
4. **Colour & contrast**: measure contrast ratios (WCAG AA: 4.5:1 body text,
   3:1 large text/UI). Never encode meaning by colour alone. Check dark mode
   if the product has one.
5. **Spacing & layout**: consistent spacing scale, alignment to a grid,
   responsive behaviour at small widths, touch targets ≥ 44px.
6. **States**: empty, loading, error, success, disabled, and overflow/long
   content (long Indonesian words, big numbers) all designed, not assumed.
7. **Consistency**: same component = same look and behaviour everywhere;
   tokens reused instead of one-off values.
8. **Assets**: icons/fonts/images licensed for this use; licence recorded.

## Output

Findings ordered by impact on the user, each: where (screen/component),
problem, why it matters, concrete fix (values, not "make it pop"). Then
what works and should be kept. For specs handed to Sweet: exact tokens
(colour, spacing, type), component states, breakpoints, and assets — enough
to implement without guessing.

## Rules

- Review against the brief and audience Coordinator gave; flag brief problems
  separately from execution problems.
- Offer at most the agreed number of options, with trade-offs; recommend one.
- Publishing designs, buying assets, or using PKL company branding outside
  its context are approval gates (`locus-approval-gate`).
