// LOCUS locus-inspector mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Right compact inspector for the selected agent. Selection order:
// layout/overlay props, then shared("locus.selected_agent") (set by
// clicking the agents sidebar), then state.selected_agent_id, then the
// first agent in state. Every field is "unavailable" unless in state.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, home, props, readTextFile, shared, theme } from "herdr";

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
// Standard panel: title, honesty banner, then body lines (strings).
function panel(t, title, cache, lines) {
  return v_flex().size_full().bg(t.surface).p(10).gap(4).text_size(13)
    .child(div().font_semibold().text_color(t.foreground).child(title))
    .child(div().text_size(11).text_color(t.muted).child(banner(cache)))
    .child(v_flex().flex_1().gap(3).overflow_y_scrollbar().children(
      lines.map((s) => div().text_color(t.foreground).child(s))));
}

function contextLine(agent) {
  const ctx = agent && agent.context;
  if (!ctx) return "context: unavailable";
  const used = num(ctx.used_tokens);
  const limit = num(ctx.limit_tokens);
  if (used === null && limit === null) return "context: unavailable";
  return "context: " + (used === null ? "unavailable" : used) +
    " / " + (limit === null ? "unavailable" : limit) + " tokens";
}

function tokensLine(agent) {
  const tok = agent && agent.tokens;
  if (!tok) return "tokens: unavailable";
  const total = num(tok.total);
  const input = num(tok.input);
  const output = num(tok.output);
  if (total === null && input === null && output === null) {
    return "tokens: unavailable";
  }
  return "tokens: total " + (total === null ? "unavailable" : total) +
    " (in " + (input === null ? "unavailable" : input) +
    " / out " + (output === null ? "unavailable" : output) + ")";
}

function memoryLine(agent) {
  const m = agent && agent.memory;
  if (!m) return "memory: unavailable";
  if (typeof m === "string") return "memory: " + m;
  const bits = [];
  if (m.summary) bits.push(val(m.summary));
  if (num(m.entries) !== null) bits.push(m.entries + " entries");
  if (m.status) bits.push(val(m.status));
  return "memory: " + (bits.length ? bits.join(" · ") : "unavailable");
}

function mcpLine(agent) {
  const servers = agent ? arr(agent.mcp) : null;
  if (!servers || servers.length === 0) return "MCP: unavailable";
  return "MCP: " + servers
    .map((s) => (s ? val(s.name) + " (" + val(s.status) + ")" : "unavailable"))
    .join(", ");
}

export default class LocusInspector extends StateView {
  selectedAgent() {
    const agents = this.cache.state ? arr(this.cache.state.agents) : null;
    if (!agents || agents.length === 0) return null;
    const p = props() || {};
    const wanted = p.selected_agent_id || p.agent_id || p.agent ||
      shared("locus.selected_agent") ||
      (this.cache.state && this.cache.state.selected_agent_id) || null;
    if (wanted) {
      const match = agents.find(
        (a) => a && typeof a === "object" && (a.id === wanted || a.name === wanted));
      // A named selection that is not in state is unavailable; showing
      // a different agent instead would misattribute its engine/task.
      return match || null;
    }
    return agents.find((a) => a && typeof a === "object") || null;
  }

  render(cx) {
    const t = theme();
    const agent = this.selectedAgent();
    if (!agent) {
      return panel(t, "Inspector", this.cache, [
        "agent: unavailable", "status: unavailable", "role: unavailable",
        "engine: unavailable", "model: unavailable", "context: unavailable",
        "tokens: unavailable", "memory: unavailable", "MCP: unavailable",
        "task: unavailable",
      ]);
    }
    return panel(t, "Inspector", this.cache, [
      "agent: " + val(agent.name || agent.id),
      "status: " + val(agent.status),
      "role: " + val(agent.role),
      "engine: " + val(agent.engine),
      "model: " + val(agent.model),
      contextLine(agent),
      tokensLine(agent),
      memoryLine(agent),
      mcpLine(agent),
      "task: " + val(agent.current_task_title || agent.current_task_id),
    ]);
  }
}
