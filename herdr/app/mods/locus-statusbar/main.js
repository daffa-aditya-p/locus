// LOCUS locus-statusbar mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Bottom status bar: workers n/limit and usage, only from state. Worker
// count prefers usage.workers_active; falls back to counting agents whose
// status is "working" in state. If neither exists it is "unavailable",
// not 0. The limit defaults to the LOCUS policy cap of 2 workers.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, home, readTextFile, theme } from "herdr";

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
export default class LocusStatusbar extends StateView {
  render(cx) {
    const t = theme();
    const state = this.cache.state;
    const usage = state && state.usage ? state.usage : null;
    const agents = state ? arr(state.agents) : null;

    let workers = usage ? num(usage.workers_active) : null;
    if (workers === null && agents) {
      workers = agents.filter((a) => a && a.status === "working").length;
    }
    const limit = usage && num(usage.workers_limit) !== null
      ? usage.workers_limit : 2;

    const bar = h_flex().size_full().bg(t.chrome).px(12).gap(16).items_center()
      .text_size(12).text_color(t.muted).border_t(1).border_color(t.border)
      .child(div().child(
        "workers " + (workers === null ? "unavailable" : workers) + "/" + limit))
      .child(div().child(usage && num(usage.tokens_total) !== null
        ? "tokens " + usage.tokens_total : "tokens unavailable"));
    if (usage && num(usage.cost_usd) !== null) {
      bar.child(div().child("cost $" + usage.cost_usd));
    }
    return bar.child(div().flex_1().truncate().child(banner(this.cache)));
  }
}
