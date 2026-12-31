// LOCUS locus-inbox mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Inbox: decision/approval items from state.json. An empty inbox in a
// fresh state is shown as empty; missing state is "unavailable" — the two
// are never conflated, so a broken state file cannot look like "all clear".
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
// Standard panel: title, honesty banner, then body lines (strings).
function panel(t, title, cache, lines) {
  return v_flex().size_full().bg(t.surface).p(10).gap(4).text_size(13)
    .child(div().font_semibold().text_color(t.foreground).child(title))
    .child(div().text_size(11).text_color(t.muted).child(banner(cache)))
    .child(v_flex().flex_1().gap(3).overflow_y_scrollbar().children(
      lines.map((s) => div().text_color(t.foreground).child(s))));
}

export default class LocusInbox extends StateView {
  render(cx) {
    const t = theme();
    const inbox = this.cache.state ? arr(this.cache.state.inbox) : null;
    if (!inbox) {
      return panel(t, "Inbox", this.cache,
        ["inbox unavailable (no state) — not the same as empty"]);
    }
    const pending = inbox.filter(
      (i) => i && typeof i === "object" &&
        i.status !== "resolved" && i.status !== "dismissed");
    const lines = ["pending decisions: " + pending.length];
    if (pending.length === 0) lines.push("no pending decisions in current state");
    for (const item of pending) {
      let line = "- [" + val(item.kind) + "] " + val(item.title || item.id);
      if (item.agent_id) line += " (from " + val(item.agent_id) + ")";
      if (item.created_at) line += " · " + val(item.created_at);
      lines.push(line);
      if (item.summary) lines.push("  " + val(item.summary));
    }
    return panel(t, "Inbox", this.cache, lines);
  }
}
