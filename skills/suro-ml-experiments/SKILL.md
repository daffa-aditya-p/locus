---
name: suro-ml-experiments
description: ML experiment discipline for Suro — hypothesis, baseline, seeds, data hygiene, honest metrics. Use when designing, running, or reporting any model training or evaluation.
---

# ML experiments (Suro)

An experiment is a question with a measurement plan, not a training run
looking for a justification.

## Before running

- **Hypothesis**: one sentence, falsifiable. "Adding X improves metric M on
  dataset D by more than noise."
- **Baseline**: the current best or simplest sensible model, measured with the
  same pipeline. No baseline, no claim of improvement.
- **Data**: source, licence, size, split method. Split before any fitting —
  including scalers, vocabularies, and feature selection — to prevent leakage.
  Check duplicates across splits and class balance.
- **Budget**: max runtime/compute/API cost agreed with Coordinator. Paid compute
  beyond budget is an approval gate.
- **Config**: everything that can change the result goes in one config/seed
  record: data version, split seed, model seed, hyperparameters, library
  versions, hardware.

## Running

- One variable at a time against the baseline, unless the design is explicitly
  factorial. Log every run, including failures and diverged runs.
- Fixed seeds for comparisons; report variance across seeds for headline
  numbers, not a single lucky run.
- Watch a sanity metric early (loss decreasing, overfit-one-batch test for new
  code) before committing the full budget.
- Stop at budget. A run that exceeds it gets checkpointed with logs, not
  silently extended.

## Reporting

```
Question / hypothesis:
Setup: data (source, licence, split), baseline, config, seeds, hardware, runtime
Results: table vs baseline, metric definitions, variance
Interpretation: supported / refuted / inconclusive, and why
Limits: leakage risks, dataset bias, what doesn't generalise
Next: single most informative next experiment
```

- Negative and inconclusive results are reported with the same care as wins.
- Never cherry-pick seeds, splits, checkpoints, or metrics after seeing
  results; if you explore, label it exploration and re-measure cleanly.
- State cost next to quality: runtime, memory, model size, and whether it
  runs on the user's hardware.
- PKL/company data is never training or evaluation data (see `pkl-workspace`).
