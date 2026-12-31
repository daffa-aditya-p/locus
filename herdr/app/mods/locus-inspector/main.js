// LOCUS inspector (right, 280): compact detail for the selected agent
// (props, then shared locus.selected_agent, then state.selected_agent_id
// via selectedAgentId). A selection that is not in state renders
// unavailable — another agent is never substituted silently, so engine/
// task data is never misattributed. Token/cost/context/elapsed render
// only from real state fields; the CLI does not write them yet, so they
// normally read "unavailable". Approvals are acted on in Inbox, never
// here; this panel only counts pending items and links there.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props } from "herdr";
import {
  StateView, ageLabel, agentsOf, arr, button, emptyNote, feedbackLine,
  fmtNum, kv, num, panelHeader, pendingInbox, sectionLabel, selectView,
  selectedAgentId, statusBadge, statusDot, val,
} from "./shared.js";

// Progress bar from two real numbers; caller guarantees limit > 0.
function bar(t, used, limit, color) {
  const pct = Math.min(100, Math.max(0, Math.round((used / limit) * 100)));
  return v_flex().gap(4)
    .child(div().h(8).rounded(4).bg(t.bg).border(1).border_color(t.border)
      .child(div().h(6).w(pct + "%").rounded(4).bg(color)))
    .child(div().text_size(11).text_color(t.mutedText)
      .child(fmtNum(used) + " / " + fmtNum(limit) + " (" + pct + "%)"));
}

function rawValue(v) {
  if (v === null || v === undefined) return "unavailable";
  if (typeof v === "object") return JSON.stringify(v);
  return String(v);
}

export default class LocusInspector extends StateView {
  init(p, cx) {
    this.wantApprovals = true; // before super.init: first poll included
    this.expanded = null; // null = follow ui.json inspector_expanded
    super.init(p, cx);
  }

  isExpanded() {
    if (this.expanded !== null) return this.expanded;
    return !!(this.ui && this.ui.inspector_expanded);
  }

  // {agent} when found, {wanted} when a selection names a missing
  // agent, {} when nothing is selected at all.
  selection() {
    const state = this.cache.state;
    const p = props() || {};
    const wanted = p.selected_agent_id || p.agent_id || p.agent ||
      selectedAgentId(state);
    if (!wanted) return {};
    const agents = agentsOf(state) || [];
    const agent = agents.find((a) => a && typeof a === "object" &&
      (String(a.id || "").toLowerCase() === String(wanted).toLowerCase() ||
       a.name === wanted));
    return agent ? { agent } : { wanted: String(wanted) };
  }

  pendingCounts(agent) {
    const id = String(agent.id || "").toLowerCase();
    const approvals = Array.isArray(this.approvals)
      ? this.approvals.filter(
          (a) => a && String(a.agent).toLowerCase() === id).length
      : null; // null = approval list unavailable, not zero
    const pending = pendingInbox(this.cache.state);
    const inbox = pending
      ? pending.filter(
          (i) => String(i.agent_id || "").toLowerCase() === id).length
      : null;
    return { approvals, inbox };
  }

  contextSection(t, agent) {
    const ctx = agent.context && typeof agent.context === "object"
      ? agent.context : null;
    const used = ctx ? num(ctx.used_tokens) ?? num(ctx.used) : null;
    const limit = ctx ? num(ctx.limit_tokens) ?? num(ctx.limit) : null;
    const section = v_flex().gap(4).child(sectionLabel(t, "Context"));
    if (used === null || limit === null || limit <= 0) {
      section.child(emptyNote(t, "context unavailable"));
    } else {
      section.child(bar(t, used, limit, t.accent));
    }
    return section;
  }

  memorySection(t, agent) {
    const m = agent.memory;
    const section = v_flex().gap(4).child(sectionLabel(t, "Memory"));
    if (!m) {
      section.child(emptyNote(t, "memory unavailable"));
    } else if (typeof m === "string") {
      section.child(kv(t, "summary", m))
        .child(kv(t, "entries", "unavailable"));
    } else {
      section.child(kv(t, "entries", fmtNum(m.entries)))
        .child(kv(t, "summary", val(m.summary)));
      if (m.status) section.child(kv(t, "status", val(m.status)));
    }
    return section;
  }

  mcpSection(t, agent) {
    const servers = arr(agent.mcp);
    const section = v_flex().gap(4).child(sectionLabel(t, "MCP"));
    if (!servers) {
      section.child(emptyNote(t, "MCP unavailable"));
    } else if (servers.length === 0) {
      section.child(emptyNote(t, "no MCP servers reported"));
    } else {
      for (const s of servers) {
        const server = s && typeof s === "object" ? s : {};
        section.child(h_flex().items_center().gap(8)
          .child(div().flex_1().min_w(0).truncate().text_size(12)
            .text_color(t.fg).child(val(server.name)))
          .child(div().flex_shrink_0().text_size(11)
            .text_color(t.mutedText).child(val(server.status))));
      }
    }
    return section;
  }

  workerSection(t) {
    const state = this.cache.state;
    const usage = state && state.usage && typeof state.usage === "object"
      ? state.usage : null;
    const active = usage ? num(usage.workers_active) : null;
    const limit = usage ? num(usage.workers_limit) : null;
    const section = v_flex().gap(4).child(sectionLabel(t, "Worker slots"));
    if (active === null || limit === null || limit <= 0) {
      section.child(kv(t, "workers",
        (active === null ? "unavailable" : active) + "/" +
        (limit === null ? "unavailable" : limit)));
    } else {
      section.child(bar(t, active, limit, t.accent));
    }
    if (usage && usage.period) {
      section.child(kv(t, "period", val(usage.period)));
    }
    return section;
  }

  pendingSection(t, agent) {
    const { approvals, inbox } = this.pendingCounts(agent);
    const section = v_flex().gap(4).child(sectionLabel(t, "Pending (agent ini)"))
      .child(kv(t, "approvals",
        approvals === null ? "unavailable" : String(approvals),
        approvals > 0 ? t.approval : undefined))
      .child(kv(t, "inbox",
        inbox === null ? "unavailable" : String(inbox),
        inbox > 0 ? t.approval : undefined));
    if ((approvals || 0) > 0 || (inbox || 0) > 0) {
      section.child(h_flex().child(button(
        t, "inspector-open-inbox", "Buka Inbox", { small: true },
        () => selectView("Inbox"))));
    }
    return section;
  }

  detailSection(t, agent) {
    const state = this.cache.state;
    const section = v_flex().gap(4).child(sectionLabel(t, "Detail"));
    for (const [key, value] of Object.entries(agent)) {
      section.child(kv(t, key, rawValue(value)));
    }

    section.child(sectionLabel(t, "Tasks"));
    const tasks = state ? arr(state.tasks) : null;
    if (!tasks) {
      section.child(emptyNote(t, "tasks unavailable"));
    } else {
      const mine = tasks.filter((task) => task &&
        typeof task === "object" &&
        (String(task.assignee || task.agent_id || "").toLowerCase() ===
           String(agent.id || "").toLowerCase() ||
         (agent.current_task_id && task.id === agent.current_task_id)));
      if (mine.length === 0) {
        section.child(emptyNote(t, "no tasks for this agent"));
      }
      for (const task of mine) {
        section.child(v_flex().gap(2).px(8).py(6).rounded(4).bg(t.bg)
          .border(1).border_color(t.border)
          .child(div().truncate().text_size(12).font_semibold()
            .text_color(t.fg).child(val(task.title || task.id)))
          .child(kv(t, "id", val(task.id)))
          .child(kv(t, "state", val(task.state)))
          .child(kv(t, "priority", val(task.priority)))
          .child(kv(t, "assignee", val(task.assignee || task.agent_id))));
      }
    }

    section.child(sectionLabel(t, "Inbox"));
    const pending = pendingInbox(state);
    if (!pending) {
      section.child(emptyNote(t, "inbox unavailable"));
    } else {
      const mine = pending.filter((i) =>
        String(i.agent_id || "").toLowerCase() ===
          String(agent.id || "").toLowerCase());
      if (mine.length === 0) {
        section.child(emptyNote(t, "no pending inbox items"));
      }
      for (const item of mine) {
        section.child(v_flex().gap(2).px(8).py(6).rounded(4).bg(t.bg)
          .border(1).border_color(t.border)
          .child(div().truncate().text_size(12).font_semibold()
            .text_color(t.fg).child(val(item.title || item.id)))
          .child(div().text_size(11).text_color(t.mutedText).child(
            val(item.kind) + " · " + val(item.status) + " · " +
            ageLabel(item.created_at))));
      }
    }
    return section;
  }

  render(_cx) {
    const t = this.t();
    const expanded = this.isExpanded();
    const toggle = button(
      t, "inspector-toggle", expanded ? "Ringkas" : "Detail",
      { small: true },
      (_event, cx) => {
        this.expanded = !this.isExpanded();
        this.saveUi(cx, { inspector_expanded: this.expanded });
      });
    const root = v_flex().size_full().bg(t.panel).p(12).gap(8)
      .child(panelHeader(t, "Inspector", this.cache, toggle));
    const feedback = feedbackLine(t, this.feedback);
    if (feedback) root.child(feedback);

    const { agent, wanted } = this.selection();
    if (!agent) {
      return root.child(v_flex().flex_1().gap(4)
        .child(emptyNote(t, wanted
          ? "selected agent unavailable: " + wanted
          : "no agent selected"))
        .child(kv(t, "status", "unavailable"))
        .child(kv(t, "engine", "unavailable"))
        .child(kv(t, "model", "unavailable")));
    }

    const tokens = agent.tokens && typeof agent.tokens === "object"
      ? agent.tokens : null;
    const cost = num(agent.cost_usd) ?? num(agent.cost);
    const elapsed = num(agent.elapsed_seconds) !== null
      ? agent.elapsed_seconds + "s"
      : val(agent.elapsed);

    const body = v_flex().flex_1().min_h(0).gap(8).overflow_y_scrollbar()
      .child(h_flex().items_center().gap(8)
        .child(statusDot(t, agent.status))
        .child(div().flex_1().min_w(0).truncate().text_size(15)
          .font_semibold().text_color(t.fg)
          .child(val(agent.name || agent.id)))
        .child(statusBadge(t, agent.status)))
      .child(v_flex().gap(4)
        .child(kv(t, "engine", val(agent.engine)))
        .child(kv(t, "model", val(agent.model)))
        .child(kv(t, "role", val(agent.role)))
        .child(kv(t, "task",
          val(agent.current_task_title || agent.current_task_id))))
      .child(this.contextSection(t, agent))
      .child(v_flex().gap(4).child(sectionLabel(t, "Tokens"))
        .child(kv(t, "in", tokens ? fmtNum(tokens.input) : "unavailable"))
        .child(kv(t, "out", tokens ? fmtNum(tokens.output) : "unavailable"))
        .child(kv(t, "total", tokens ? fmtNum(tokens.total) : "unavailable")))
      .child(this.memorySection(t, agent))
      .child(this.mcpSection(t, agent))
      .child(this.workerSection(t))
      .child(this.pendingSection(t, agent))
      .child(v_flex().gap(4)
        .child(kv(t, "cost", cost === null ? "unavailable" : "$" + cost))
        .child(kv(t, "elapsed", elapsed)));
    if (expanded) body.child(this.detailSection(t, agent));
    return root.child(body);
  }
}
