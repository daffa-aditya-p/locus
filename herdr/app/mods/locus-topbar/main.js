// LOCUS locus-topbar mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Views switch the layout's center stack (layout.select); there is no
// layout binding for a named "Coordinator" terminal, so Terminal shows the
// active tab. PR / Issues / Settings have no mod yet: muted placeholders,
// clicking does nothing rather than faking a panel.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, home, readTextFile, run, spaces, theme } from "herdr";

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
// Center-stack child ids in herdr/app/layouts/locus.json.
const VIEWS = ["Terminal", "Board", "Inbox", "PR", "Issues", "Kanban", "Summary", "Settings"];
const VIEW_CHILDREN = {
  Terminal: "locus-center-terminal",
  Board: "locus-center-board",
  Inbox: "locus-center-inbox",
  Kanban: "locus-center-kanban",
  Summary: "locus-center-summary",
};

function shortStatus(cache) {
  if (cache.status === "loading") return "state: loading";
  if (cache.status === "unsupported") return "state: unsupported schema";
  if (cache.status !== "ok" || !cache.state) return "state: unavailable";
  const t = Date.parse(cache.state.updated_at || "");
  if (!isFinite(t) || Math.abs(Date.now() - t) > STALE_AFTER_MS) return "state: STALE";
  return "state: fresh";
}

export default class LocusTopbar extends StateView {
  workspaceName() {
    const list = spaces();
    const active = list.find((s) => s && s.active) || list[0];
    if (active && typeof active.name === "string" && active.name) return active.name;
    const ws = this.cache.state && this.cache.state.workspace;
    if (ws && typeof ws.name === "string" && ws.name) return ws.name;
    return "unavailable";
  }

  render(cx) {
    const t = theme();
    const bar = h_flex().size_full().bg(t.chrome).px(12).gap(8).items_center()
      .text_size(13)
      .child(div().font_semibold().text_color(t.foreground).child("locus."))
      .child(div().text_color(t.muted).child("workspace: " + this.workspaceName()));
    for (const view of VIEWS) {
      const child = VIEW_CHILDREN[view];
      if (child) {
        bar.child(div().id("view-" + view).p(4).rounded(4)
          .text_color(t.foreground)
          .hover((s) => s.bg(t.raised))
          .on_click(() => run("layout.select", { stack: "locus-center", child }))
          .child(view));
      } else {
        bar.child(div().p(4).text_color(t.dim).child(view));
      }
    }
    return bar.child(div().flex_1())
      .child(div().text_size(11).text_color(t.muted).child(shortStatus(this.cache)));
  }
}
