---
name: pkl-workspace
description: Isolated workspace rules for PKL internship material — company data containment. Use whenever a task touches internship/company code, documents, systems, or people.
---

# PKL workspace

PKL (Praktik Kerja Lapangan) material belongs to the host company, not to the
user's personal projects and not to LOCUS. Default posture: contained.

## Isolation

- PKL work lives in a dedicated workspace directory, separate from personal
  repos and general agent memory. Agents enter it only for an assigned PKL
  task, and leave company material there when done.
- Company code, documents, screenshots, internal names, network details,
  credentials, and customer/employee data never move into: personal repos,
  public issues/PRs, portfolios, general memory namespaces, other agents'
  context, or training/fine-tuning/evaluation data. No exceptions by
  convenience ("just as an example" is still a leak).
- General skills learned at PKL ("how to configure X") may be recorded in
  memory in generic form, stripped of company names, addresses, topology,
  and data. When in doubt, ask the user before recording.

## Transmission

- Sending anything PKL-related to an external service — API, website, search
  engine, another AI tool, file host — needs the user's explicit
  authorization naming the data and the destination, every time. Company
  policy, if stricter, wins over user authorization; ask which applies if
  unknown.
- Prefer local tools for PKL tasks. If an engine would send code/prompts to a
  cloud model, surface that to Coordinator before starting; the user decides.
- Credentials for company systems are never stored in LOCUS config, memory,
  or checkpoints; reference them by where the user keeps them.

## Working rules

- Follow company rules on tools, AI use, and confidentiality first; if a task
  seems to conflict with them, stop and escalate to Coordinator/user.
- Briefings and reports mention PKL only as dates and generic titles
  ("laporan PKL", "presentasi PKL"), never internal details.
- At internship end: hand back or delete company material as the company
  directs; deletion is destructive and needs user approval with a file list.
