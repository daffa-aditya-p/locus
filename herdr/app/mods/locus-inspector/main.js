// UNVERIFIED against real Herdr install, API from docs audit 2026-12-31.
// See herdr/README.md "Unverified" + laptop validation steps before trusting this.
// Only audit-documented API examples are used: import from "herdr"
// (spaces(), terminals(), run(), exec, fetch, theme(), props()) and gpui-kit
// div() / flex / on_click. Every Herdr/gpui-kit call is guarded; on any failure
// this mod renders plain fallback text instead of crashing or faking data.
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md). Missing state renders "unavailable"; stale state is
// labelled STALE with its timestamp. No placeholder numbers are ever shown
// as if they were live.

import * as herdr from "herdr";
import * as kit from "gpui-kit";

// State older than this is shown but labelled STALE (see STATE-SCHEMA.md).
const STALE_AFTER_MS = 120000;

// cache.status: "loading" | "ok" | "unavailable"
let cache = { status: "loading", state: null, error: null };
let loadStarted = false;

function parseState(raw) {
  // exec result shape is UNKNOWN (herdr.d.ts not fetched in the audit).
  // Accept the plausible shapes defensively; anything else = unavailable.
  let text = null;
  if (typeof raw === "string") text = raw;
  else if (raw && typeof raw.stdout === "string") text = raw.stdout;
  else if (raw && typeof raw.output === "string") text = raw.output;
  else if (raw && typeof raw.text === "string") text = raw.text;
  if (!text) throw new Error("exec returned no readable stdout");
  const parsed = JSON.parse(text);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("state.json is not a JSON object");
  }
  return parsed;
}

function acceptState(raw) {
  try {
    cache = { status: "ok", state: parseState(raw), error: null };
  } catch (e) {
    cache = { status: "unavailable", state: null, error: String(e && e.message || e) };
  }
}

function tryExec(forms, index) {
  // exec signature is UNKNOWN. Try a fixed, injection-free command in the
  // two plausible forms (shell string, then argv array). The command only
  // reads LOCUS's own state file; "~" needs a shell to expand, hence sh -lc
  // in the argv form. First form that yields parseable JSON wins.
  if (index >= forms.length) {
    cache = { status: "unavailable", state: null, error: "exec could not read ~/.locus/state.json" };
    return;
  }
  let result;
  try {
    result = herdr.exec(forms[index]);
  } catch (e) {
    tryExec(forms, index + 1);
    return;
  }
  if (result && typeof result.then === "function") {
    result.then(
      (raw) => {
        const before = cache.status;
        acceptState(raw);
        if (cache.status !== "ok" && before !== "ok") tryExec(forms, index + 1);
      },
      () => tryExec(forms, index + 1)
    );
  } else {
    acceptState(result);
    if (cache.status !== "ok") tryExec(forms, index + 1);
  }
}

function ensureStateLoad() {
  if (loadStarted) return;
  loadStarted = true;
  try {
    if (typeof herdr.exec === "function") {
      tryExec(
        ["cat ~/.locus/state.json", ["sh", "-lc", "cat ~/.locus/state.json"]],
        0
      );
    } else {
      // fetch is documented too, but no documented way to address a home-dir
      // file with it (file:// + absolute home path is a guess), so do not
      // guess: report unavailable until herdr.d.ts is checked on a laptop.
      cache = { status: "unavailable", state: null, error: "herdr exec unavailable" };
    }
  } catch (e) {
    cache = { status: "unavailable", state: null, error: String(e && e.message || e) };
  }
}

function stateAgeMs(state) {
  try {
    if (!state || typeof state.updated_at !== "string") return null;
    const t = Date.parse(state.updated_at);
    if (!isFinite(t)) return null;
    return Date.now() - t;
  } catch (e) {
    return null;
  }
}

function isStale(state) {
  const age = stateAgeMs(state);
  return age === null || age > STALE_AFTER_MS;
}

// One-line honesty banner: fresh / STALE+timestamp / unavailable. Never blank.
function stateBanner() {
  if (cache.status === "loading") {
    return "LOCUS state: loading / unavailable yet (no live data shown)";
  }
  if (cache.status !== "ok" || !cache.state) {
    return "LOCUS state unavailable (~/.locus/state.json unreadable; no live data shown)";
  }
  const ts = typeof cache.state.updated_at === "string" ? cache.state.updated_at : "unknown time";
  if (isStale(cache.state)) return "STALE LOCUS state from " + ts + " (not live)";
  return "LOCUS state updated " + ts;
}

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

// Build a gpui-kit div defensively. Child-attachment method name is UNKNOWN
// (audit documents only div(), flex, on_click); try .child() then .children().
// If gpui-kit is absent or throws, return joined plain text as fallback.
function el(children, onClick) {
  const list = (Array.isArray(children) ? children : [children]).filter(
    (c) => c !== null && c !== undefined
  );
  try {
    if (!kit || typeof kit.div !== "function") throw new Error("gpui-kit div() unavailable");
    let d = kit.div();
    if (d && typeof d.flex === "function") {
      const r = d.flex();
      if (r) d = r;
    }
    for (const c of list) {
      if (d && typeof d.child === "function") {
        const r = d.child(c);
        if (r) d = r;
      } else if (d && typeof d.children === "function") {
        const r = d.children([c]);
        if (r) d = r;
      }
      // else: no known way to attach children; keep the bare div rather
      // than inventing API. Laptop check against gpui-kit.d.ts fixes this.
    }
    if (onClick && d && typeof d.on_click === "function") {
      const r = d.on_click(onClick);
      if (r) d = r;
    }
    return d;
  } catch (e) {
    return list.map((c) => (typeof c === "string" ? c : "[panel]")).join("  ");
  }
}

function safeRun(name, args) {
  // run(name, args) is audit-documented; exact arg shape per command is not.
  try {
    if (typeof herdr.run === "function") herdr.run(name, args);
  } catch (e) {
    /* click is best-effort; never crash the panel */
  }
}

ensureStateLoad();

// Right compact inspector for the selected agent. Selection comes from
// props() (audit-documented; prop names unverified) or state.selected_agent_id.
// Every field is "unavailable" unless present in state — never guessed.
function selectedAgent() {
  const agents = cache.state ? arr(cache.state.agents) : null;
  if (!agents || agents.length === 0) return null;
  let wanted = null;
  try {
    if (typeof herdr.props === "function") {
      const p = herdr.props() || {};
      wanted = p.selected_agent_id || p.agent_id || p.agent || null;
    }
  } catch (e) { /* props optional */ }
  if (!wanted && cache.state) wanted = cache.state.selected_agent_id || null;
  if (wanted) {
    const match = agents.find((a) => a && (a.id === wanted || a.name === wanted));
    if (match) return match;
  }
  return agents[0];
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
  const t = agent && agent.tokens;
  if (!t) return "tokens: unavailable";
  const total = num(t.total);
  const input = num(t.input);
  const output = num(t.output);
  if (total === null && input === null && output === null) return "tokens: unavailable";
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

export function render() {
  ensureStateLoad();
  const lines = ["Inspector", stateBanner()];
  const agent = selectedAgent();
  if (!agent) {
    lines.push("agent: unavailable", "engine: unavailable", "model: unavailable",
      "context: unavailable", "tokens: unavailable", "memory: unavailable",
      "MCP: unavailable", "task: unavailable");
    return el(lines);
  }
  lines.push(
    "agent: " + val(agent.name || agent.id),
    "status: " + val(agent.status),
    "engine: " + val(agent.engine),
    "model: " + val(agent.model),
    contextLine(agent),
    tokensLine(agent),
    memoryLine(agent),
    mcpLine(agent),
    "task: " + val(agent.current_task_title || agent.current_task_id)
  );
  return el(lines);
}

export default render;
