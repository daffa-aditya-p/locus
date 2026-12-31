// LOCUS Summary — structured counts from state.json, each section
// honest about its source: missing/null is "unavailable" per field,
// never 0. Workers prefer usage.workers_active and fall back to
// counting agents with status "working" (labelled); the limit is
// usage.workers_limit or the LOCUS policy cap 2 (STATE-SCHEMA.md).
// GitHub counts are snapshot counts with githubSection's note — the
// PR/issue item lists live in their own views now, not here.
// Rows navigate via selectView. Refresh state runs `locus state`;
// Refresh GitHub runs `locus github` (network, can fail honestly).
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import {
  StateView, agentsOf, arr, banner, button, chip, emptyNote,
  feedbackLine, fmtNum, githubSection, kv, num, panelHeader,
  pendingInbox, sectionLabel, selectView, statusBadge, val,
} from "./shared.js";

const TASK_STATES = ["backlog", "todo", "in_progress", "blocked",
  "review", "done"];
const AGENT_ORDER = ["working", "assigned", "waiting", "blocked",
  "approval", "failed", "error", "done", "idle", "dormant"];

function objs(list) {
  return list ? list.filter((x) => x && typeof x === "object") : null;
}

export default class LocusSummary extends StateView {
  init(props, cx) {
    this.wantApprovals = true; // approval pending count, before super
    super.init(props, cx);
  }

  navRow(t, id, label, value, view) {
    return h_flex().id(id).items_center().gap(8).p(8).rounded(4)
      .bg(t.panel).border(1).border_color(t.border)
      .cursor_pointer().hover((s) => s.bg(t.hover))
      .on_click(() => selectView(view))
      .child(div().flex_1().text_size(12).text_color(t.fg).child(label))
      .child(div().text_size(12).font_semibold().text_color(t.fg)
        .child(value))
      .child(div().text_size(11).text_color(t.mutedText).child("›"));
  }

  workersSection(t, state, usage) {
    const agents = objs(agentsOf(state));
    let active = usage ? num(usage.workers_active) : null;
    let source = "usage state.json";
    if (active === null && agents) {
      active = agents.filter((a) => a.role !== "coordinator" &&
        (a.status === "working" || a.status === "assigned")).length;
      source = "agent worker bertask aktif dalam state";
    }
    const rawLimit = usage ? num(usage.workers_limit) : null;
    const limit = rawLimit !== null && rawLimit > 0 ? rawLimit : 2;
    const limitNote = rawLimit !== null && rawLimit > 0 ? "" : " (default)";
    const rows = [sectionLabel(t, "Workers")];
    if (active === null) {
      rows.push(emptyNote(t, "workers unavailable (no state)"));
      return v_flex().gap(8).children(rows);
    }
    const fill = Math.round(160 * Math.min(1, active / limit));
    rows.push(h_flex().items_center().gap(8)
      .child(div().text_size(13).font_semibold().text_color(t.fg)
        .child(active + " / " + limit + limitNote))
      .child(div().w(160).h(6).rounded(4).bg(t.hover)
        .child(div().w(fill).h(6).rounded(4)
          .bg(active > limit ? t.failed : t.accent)))
      .child(div().text_size(11).text_color(t.mutedText)
        .child("sumber: " + source)));
    return v_flex().gap(8).children(rows);
  }

  tasksSection(t, state) {
    const tasks = objs(state ? arr(state.tasks) : null);
    const rows = [h_flex().items_center().gap(8)
      .child(sectionLabel(t, "Tasks"))
      .child(div().flex_1())
      .child(button(t, "open-kanban", "Kanban", { small: true },
        () => selectView("Kanban")))];
    if (!tasks) {
      rows.push(emptyNote(t, "tasks unavailable (no state)"));
      return v_flex().gap(8).children(rows);
    }
    const counts = TASK_STATES.map((s) => [s,
      tasks.filter((x) => x.state === s).length]);
    const other = tasks.filter((x) => !TASK_STATES.includes(x.state)).length;
    if (other > 0) counts.push(["other/unknown", other]);
    const label = (s) => s.replace(/_/g, " ");
    rows.push(h_flex().flex_wrap().gap(4).children(counts.map(([s, n]) =>
      chip(t, "task-" + s, label(s) + " " + n, false,
        () => selectView("Board")))));
    rows.push(div().text_size(11).text_color(t.mutedText)
      .child("klik hitungan untuk membuka Board"));
    return v_flex().gap(8).children(rows);
  }

  agentsSection(t, state) {
    const agents = objs(agentsOf(state));
    const rows = [sectionLabel(t, "Agents")];
    if (!agents) {
      rows.push(emptyNote(t, "agents unavailable (no state)"));
      return v_flex().gap(8).children(rows);
    }
    if (agents.length === 0) {
      rows.push(emptyNote(t, "tidak ada agent dalam state"));
      return v_flex().gap(8).children(rows);
    }
    const seen = [];
    for (const s of AGENT_ORDER) {
      const n = agents.filter((a) => a.status === s).length;
      if (n > 0) seen.push([s, n]);
    }
    const known = agents.filter((a) => AGENT_ORDER.includes(a.status)).length;
    if (known < agents.length) {
      seen.push([null, agents.length - known]);
    }
    rows.push(h_flex().flex_wrap().gap(4).children(seen.map(([s, n]) =>
      h_flex().items_center().gap(4)
        .child(statusBadge(t, s))
        .child(div().text_size(12).text_color(t.fg).child(String(n))))));
    return v_flex().gap(8).children(rows);
  }

  render(cx) {
    const t = this.t();
    const state = this.cache.state;
    const usage = state && state.usage && typeof state.usage === "object"
      ? state.usage : null;
    const pending = pendingInbox(state);
    const prs = githubSection(state, "prs");
    const issues = githubSection(state, "issues");
    const count = (items) => items === null ? "unavailable"
      : String(items.length);
    const cost = usage ? num(usage.cost_usd) : null;

    const sections = [
      this.workersSection(t, state, usage),
      this.tasksSection(t, state),
      v_flex().gap(8).children([
        sectionLabel(t, "Inbox & approval"),
        this.navRow(t, "nav-inbox", "Inbox pending",
          pending === null ? "unavailable" : String(pending.length),
          "Inbox"),
        this.navRow(t, "nav-approval", "Approval pending",
          this.approvals === null || this.approvals === undefined
            ? "unavailable" : String(this.approvals.length),
          "Inbox"),
      ]),
      this.agentsSection(t, state),
      v_flex().gap(4).children([
        sectionLabel(t, "Usage"),
        kv(t, "tokens total", fmtNum(usage && usage.tokens_total)),
        kv(t, "tokens input", fmtNum(usage && usage.tokens_input)),
        kv(t, "tokens output", fmtNum(usage && usage.tokens_output)),
        kv(t, "cost (USD)", cost === null ? "unavailable" : "$" + cost),
        kv(t, "period", val(usage && usage.period)),
      ]),
      v_flex().gap(8).children([
        sectionLabel(t, "GitHub"),
        this.navRow(t, "nav-pr", "PR terbuka (snapshot)",
          count(prs.items), "PR"),
        this.navRow(t, "nav-issues", "Issue terbuka (snapshot)",
          count(issues.items), "Issues"),
        div().text_size(11).text_color(t.mutedText).child(prs.note),
        issues.note === prs.note ? null
          : div().text_size(11).text_color(t.mutedText).child(issues.note),
      ].filter(Boolean)),
      v_flex().gap(4).children([
        sectionLabel(t, "State"),
        kv(t, "freshness", banner(this.cache)),
        kv(t, "updated_at", val(state && state.updated_at)),
      ]),
    ];

    const body = [
      panelHeader(t, "Summary", this.cache,
        h_flex().gap(4)
          .child(button(t, "refresh-state", "Refresh state",
            { small: true, disabled: this.busy },
            (_e, cx2) => this.locus(cx2, ["state"])))
          .child(button(t, "refresh-github", "Refresh GitHub",
            { small: true, disabled: this.busy },
            (_e, cx2) => this.locus(cx2, ["github"])))),
      feedbackLine(t, this.feedback),
      v_flex().flex_1().gap(12).overflow_y_scrollbar().children(sections),
    ].filter(Boolean);
    return v_flex().size_full().bg(t.bg).p(12).gap(8).children(body);
  }
}
