// LOCUS agents sidebar (left, 240). Hierarchy: Coordinator on top, then
// the fixed worker roster Sweet/Suro/Alexandra/Dipan, then any extra
// agents present in state. A roster agent absent from state still shows
// as "status unavailable" — never hidden, never assumed idle/dormant.
// Selection lives in shared("locus.selected_agent") so the inspector
// follows; arrow keys move it when this panel holds the keyboard.
// Approval badges come from `locus approval list` (wantApprovals) or
// pending approval inbox items, whichever reports more for that agent
// (the two can describe the same request, so they are not summed).
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, nextCommand, setShared, terminals } from "herdr";
import {
  StateView, agentsOf, badge, feedbackLine, num, panelHeader,
  pendingInbox, sectionLabel, selectedAgentId, statusBadge, statusDot,
} from "./shared.js";

const WORKERS = [
  { id: "sweet", name: "Sweet" },
  { id: "suro", name: "Suro" },
  { id: "alexandra", name: "Alexandra" },
  { id: "dipan", name: "Dipan" },
];

// Ordered roster rows: {id, name, agent|null}. Coordinator name comes
// from state as-is; only the fallback label is "Coordinator".
function rosterRows(state) {
  const list = (agentsOf(state) || [])
    .filter((a) => a && typeof a === "object" && (a.id || a.name));
  const byId = new Map();
  for (const a of list) {
    if (a.id) byId.set(String(a.id).toLowerCase(), a);
  }
  const coordinator = byId.get("coordinator") || null;
  const rows = [{
    id: "coordinator",
    name: coordinator && coordinator.name
      ? String(coordinator.name) : "Coordinator",
    agent: coordinator,
  }];
  for (const w of WORKERS) {
    const agent = byId.get(w.id) || null;
    rows.push({
      id: w.id,
      name: agent && agent.name ? String(agent.name) : w.name,
      agent,
    });
  }
  const known = new Set(["coordinator", ...WORKERS.map((w) => w.id)]);
  for (const a of list) {
    const id = String(a.id || a.name);
    if (known.has(id.toLowerCase())) continue;
    rows.push({ id, name: String(a.name || a.id), agent: a, extra: true });
  }
  return rows;
}

export default class LocusAgents extends StateView {
  init(props, cx) {
    this.wantApprovals = true; // before super.init: first poll included
    this.focus = cx.focus_handle();
    super.init(props, cx);
    if (!checking()) {
      // pane.go sends "focus" to a focusable mod; take the keyboard so
      // on_key_down (arrow-key selection) actually receives events.
      cx.spawn(async (cx) => {
        for (;;) {
          const command = await nextCommand();
          if (command === "focus" && this.focus) this.focus.focus();
          cx.notify();
        }
      });
    }
  }

  approvalCount(agentId) {
    // Only real approval requests (locus approval list). Inbox items of
    // kind=approval are decision records, not grants; counting them here
    // conflated two sources. null (unavailable) shows no badge; Inbox
    // and Inspector label that state explicitly.
    if (!Array.isArray(this.approvals)) return 0;
    const id = String(agentId).toLowerCase();
    return this.approvals.filter(
      (a) => a && String(a.agent).toLowerCase() === id).length;
  }


  select(id) {
    setShared("locus.selected_agent", id);
    if (this.focus) this.focus.focus();
  }

  moveSelection(delta, cx) {
    const rows = rosterRows(this.cache.state);
    if (rows.length === 0) return;
    const current = selectedAgentId(this.cache.state);
    let index = rows.findIndex(
      (r) => current && r.id.toLowerCase() === String(current).toLowerCase());
    if (index < 0) index = delta > 0 ? 0 : rows.length - 1;
    else index = Math.min(rows.length - 1, Math.max(0, index + delta));
    this.select(rows[index].id);
    cx.stop_propagation();
    cx.notify();
  }

  agentRow(t, row, selected) {
    const agent = row.agent;
    const approvals = this.approvalCount(row.id);
    const subtitle = !agent
      ? "status unavailable"
      : agent.current_task_title || agent.role || "unavailable";
    const line1 = h_flex().items_center().gap(8)
      .child(statusDot(t, agent ? agent.status : null))
      .child(div().flex_1().min_w(0).truncate().text_size(13)
        .font_semibold().text_color(t.fg).child(row.name));
    line1.child(statusBadge(t, agent ? agent.status : null));
    // Approval count rides the subtitle line: a second badge on line 1
    // truncates the agent name at sidebar width (seen in screenshots).
    const line2 = h_flex().pl(16).gap(6).items_center();
    if (approvals > 0) {
      line2.child(div().flex_shrink_0().text_size(11).font_semibold()
        .text_color(t.approval).child("! approval " + approvals));
    }
    line2.child(div().flex_1().min_w(0).truncate().text_size(11)
      .text_color(t.mutedText).child(String(subtitle)));
    return v_flex().id("agent-" + row.id).gap(2).px(8).py(6).rounded(4)
      .bg(selected ? t.selection : t.panel)
      .border_l(2).border_color(selected ? t.accent : t.panel)
      .cursor_pointer()
      .hover((s) => s.bg(selected ? t.selection : t.hover))
      .accessibility_label(row.name + (selected ? ", selected" : ""))
      .on_click(() => this.select(row.id))
      .child(line1)
      .child(line2);
  }

  footer(t) {
    const state = this.cache.state;
    const usage = state && state.usage && typeof state.usage === "object"
      ? state.usage : null;
    const active = usage ? num(usage.workers_active) : null;
    const limit = usage ? num(usage.workers_limit) : null;
    let workers = "workers " +
      (active === null ? "unavailable" : active) + "/" +
      (limit === null ? "unavailable" : limit);
    if (usage && usage.period) workers += " · " + usage.period;
    let live = "Herdr terminals live: unavailable";
    try {
      const all = terminals();
      live = "Herdr terminals live: " + (all.some((x) => x && x.state)
        ? all.filter((x) => x && x.state === "live").length : all.length);
    } catch (e) { /* keep unavailable */ }
    return v_flex().gap(4)
      .child(div().h(1).bg(t.border))
      .child(div().text_size(11).text_color(t.secondary).child(workers))
      .child(div().text_size(11).text_color(t.mutedText).child(live));
  }

  render(_cx) {
    const t = this.t();
    const state = this.cache.state;
    const rows = rosterRows(state);
    const selected = selectedAgentId(state);
    const isSelected = (row) => !!selected &&
      row.id.toLowerCase() === String(selected).toLowerCase();

    const body = v_flex().flex_1().min_h(0).gap(4).overflow_y_scrollbar()
      .child(this.agentRow(t, rows[0], isSelected(rows[0])))
      .child(div().h(1).my(4).bg(t.border))
      .child(sectionLabel(t, "Workers"));
    let extrasLabelled = false;
    for (const row of rows.slice(1)) {
      if (row.extra && !extrasLabelled) {
        extrasLabelled = true;
        body.child(div().h(1).my(4).bg(t.border))
          .child(sectionLabel(t, "Other agents"));
      }
      body.child(this.agentRow(t, row, isSelected(row)));
    }

    const root = v_flex().size_full().bg(t.panel).p(12).gap(8)
      .track_focus(this.focus)
      .on_key_down((event, cx) => {
        if (event.key === "down") this.moveSelection(1, cx);
        else if (event.key === "up") this.moveSelection(-1, cx);
      })
      .child(panelHeader(t, "Agents", this.cache));
    const feedback = feedbackLine(t, this.feedback);
    if (feedback) root.child(feedback);
    return root.child(body).child(this.footer(t));
  }
}
