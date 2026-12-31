// LOCUS locus-agents mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Fixed LOCUS roster + status from state.json; an agent absent from state
// is "unavailable", never assumed idle. Extra agents in state are appended
// so nothing live is hidden. Clicking a row selects that agent for the
// inspector via shared("locus.selected_agent").
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, home, readTextFile, setShared, terminals, theme } from "herdr";

const STALE_AFTER_MS = 120000;
const REFRESH_MS = 3000;

function val(v) {
  if (v === null || v === undefined || v === "") return "unavailable";
  return String(v);
}

function num(v) {
  return typeof v === "number" && isFinite(v) ? v : null;
}

function arr(v) {
  return Array.isArray(v) ? v : null;
}

// One-line honesty banner: fresh / STALE+timestamp / unavailable. Never blank.
function banner(cache) {
  if (cache.status === "loading") {
    return "LOCUS state: loading (no live data shown yet)";
  }
  if (cache.status === "unsupported") {
    return "LOCUS state unsupported schema_version " + val(cache.schemaVersion) +
      " (mods understand 1; no live data shown)";
  }
  if (cache.status !== "ok" || !cache.state) {
    return "LOCUS state unavailable (~/.locus/state.json unreadable; no live data shown)";
  }
  const ts = typeof cache.state.updated_at === "string"
    ? cache.state.updated_at : "unknown time";
  const t = Date.parse(ts);
  if (!isFinite(t) || Math.abs(Date.now() - t) > STALE_AFTER_MS) {
    return "STALE LOCUS state from " + ts + " (not live)";
  }
  return "LOCUS state updated " + ts;
}

// Base view: owns the state.json cache for this copy. Module scope stays
// free of instance state/host calls (shared across copies, per Herdr guide).
class StateView extends View {
  init(_props, cx) {
    this.cache = { status: "loading", state: null };
    // init() runs for real during `herdr-app check`; don't start timers or
    // read the user's state file there.
    if (checking()) {
      this.cache = { status: "unavailable", state: null };
      return;
    }
    cx.timer.every(REFRESH_MS, (cx) => this.refresh(cx));
    this.refresh(cx);
  }

  refresh(cx) {
    cx.spawn(async (cx) => {
      let next = { status: "unavailable", state: null };
      try {
        const raw = await readTextFile(home() + "/.locus/state.json");
        if (raw !== null) {
          const parsed = JSON.parse(raw);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            // schema_version is required (STATE-SCHEMA.md); a future
            // breaking version must not render as if it were v1.
            next = parsed.schema_version === 1
              ? { status: "ok", state: parsed }
              : { status: "unsupported", state: null,
                  schemaVersion: parsed.schema_version };
          }
        }
      } catch (e) {
        next = { status: "unavailable", state: null };
      }
      this.cache = next;
      cx.notify();
    });
  }
}
const ROSTER = ["Michie", "Sweet", "Suro", "Alexandra", "Dipan"];

function statusColor(t, status) {
  if (status === "working") return t.working;
  if (status === "blocked") return t.blocked;
  if (status === "done") return t.done;
  if (status === "idle") return t.idle;
  return t.unknown;
}

export default class LocusAgents extends StateView {
  agentRow(t, name, agent) {
    const id = agent && (agent.id || agent.name) ? String(agent.id || agent.name) : name;
    const row = h_flex().id("agent-" + id).gap(8).items_center().p(4).rounded(4)
      .hover((s) => s.bg(t.raised))
      .on_click(() => setShared("locus.selected_agent", id))
      .child(div().size(8).rounded(4)
        .bg(statusColor(t, agent ? agent.status : null)))
      .child(div().font_semibold().text_color(t.foreground).child(name))
      .child(div().text_color(t.muted)
        .child(agent ? val(agent.status) : "status unavailable"));
    const task = agent && (agent.current_task_title || agent.current_task_id);
    if (task) {
      row.child(div().flex_1().truncate().text_color(t.dim).child(val(task)));
    }
    return row;
  }

  render(cx) {
    const t = theme();
    const agents = this.cache.state ? arr(this.cache.state.agents) : null;
    const rows = [];
    if (!agents) {
      for (const name of ROSTER) rows.push(this.agentRow(t, name, null));
    } else {
      const seen = {};
      for (const name of ROSTER) {
        const match = agents.find(
          (a) => a && (a.name === name || a.id === name.toLowerCase()));
        if (match) seen[match.id || match.name] = true;
        rows.push(this.agentRow(t, name, match || null));
      }
      for (const a of agents) {
        if (a && typeof a === "object" && !seen[a.id || a.name]) {
          rows.push(this.agentRow(t, val(a.name || a.id), a));
        }
      }
    }
    // Real terminal count from Herdr itself (live, not from state.json).
    rows.push(div().text_size(11).text_color(t.muted)
      .child("Herdr terminals: " + terminals().length));
    rows.push(div().text_size(11).text_color(t.dim)
      .child("Click an agent to show it in the inspector."));
    return v_flex().size_full().bg(t.surface).p(10).gap(4).text_size(13)
      .child(div().font_semibold().text_color(t.foreground).child("Agents"))
      .child(div().text_size(11).text_color(t.muted).child(banner(this.cache)))
      .child(v_flex().flex_1().gap(2).overflow_y_scrollbar().children(rows));
  }
}
