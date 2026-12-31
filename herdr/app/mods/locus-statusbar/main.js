// LOCUS locus-statusbar — 28px chrome strip: workspace + active view,
// workers n/limit with a proportional utilization bar, pending inbox,
// tokens/cost (or "unavailable", never hidden or faked), live Herdr
// terminal count, and state freshness with age. Clicking pending opens
// Inbox, clicking workers opens Summary.
import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { spaces, terminals } from "herdr";
import {
  StateView, ageLabel, arr, currentView, fmtNum, isStale, num,
  pendingInbox, selectView,
} from "./shared.js";

export default class LocusStatusbar extends StateView {
  workspaceName() {
    try {
      const list = spaces() || [];
      const active = list.find((s) => s && s.active);
      if (active && typeof active.name === "string" && active.name) {
        return active.name;
      }
    } catch (e) { /* fall through to state */ }
    const ws = this.cache.state && this.cache.state.workspace;
    if (ws && typeof ws.name === "string" && ws.name) return ws.name;
    return "unavailable";
  }

  liveTerminals() {
    try {
      const list = terminals();
      if (!Array.isArray(list)) return null;
      return list.some((x) => x && x.state)
        ? list.filter((x) => x && x.state === "live").length
        : list.length;
    } catch (e) {
      return null;
    }
  }

  stateText() {
    const cache = this.cache;
    if (cache.status === "loading") return { text: "state loading", stale: true };
    if (cache.status === "unsupported") {
      return { text: "state unsupported schema", stale: true };
    }
    if (cache.status !== "ok" || !cache.state) {
      return { text: "state unavailable", stale: true };
    }
    const age = ageLabel(cache.state.updated_at);
    return isStale(cache)
      ? { text: "state STALE · " + age, stale: true }
      : { text: "state fresh · " + age, stale: false };
  }

  render(cx) {
    const t = this.t();
    const state = this.cache.state;
    const usage = state && state.usage && typeof state.usage === "object"
      ? state.usage : null;
    const agents = state ? arr(state.agents) : null;

    let workers = usage ? num(usage.workers_active) : null;
    if (workers === null && agents) {
      // Fallback mirrors CLI semantics: non-coordinator agents with an
      // active task (working/assigned).
      workers = agents.filter((a) => a && a.role !== "coordinator" &&
        (a.status === "working" || a.status === "assigned")).length;
    }
    const limitFromUsage = usage ? num(usage.workers_limit) : null;
    const limit = limitFromUsage !== null && limitFromUsage > 0
      ? limitFromUsage : 2;

    const pending = pendingInbox(state);
    const tokens = usage ? num(usage.tokens_total) : null;
    const cost = usage ? num(usage.cost_usd) : null;
    const live = this.liveTerminals();
    const st = this.stateText();

    const sep = () => div().flex_shrink_0().text_color(t.dim).child("·");
    const item = (text, color) => div().flex_shrink_0().truncate()
      .text_color(color || t.secondary).child(text);

    const workersEl = h_flex().id("status-workers").flex_shrink_0()
      .items_center().gap(4).px(4).py(2).rounded(4).cursor_pointer()
      .hover((s) => s.bg(t.hover))
      .accessibility_label("Workers, open Summary")
      .on_click(() => selectView("Summary"))
      .child(item("workers " +
        (workers === null ? "unavailable"
          : workers + "/" + limit +
            (limitFromUsage === null || limitFromUsage <= 0
              ? " (default)" : "")),
        workers === null ? t.unknown : t.secondary));
    if (workers !== null) {
      const frac = Math.max(0, Math.min(1, workers / limit));
      workersEl.child(div().w(40).h(4).rounded(4).bg(t.hover)
        .overflow_hidden()
        .child(div().w(Math.round(40 * frac)).h(4).rounded(4)
          .bg(workers >= limit ? t.waiting : t.accent)));
    }

    const pendingEl = div().id("status-pending").flex_shrink_0()
      .px(4).py(2).rounded(4).cursor_pointer()
      .hover((s) => s.bg(t.hover))
      .accessibility_label("Pending inbox, open Inbox")
      .on_click(() => selectView("Inbox"))
      .child(item(pending === null
        ? "pending unavailable"
        : "pending " + pending.length,
        pending === null ? t.unknown
          : pending.length > 0 ? t.waiting : t.secondary));

    return h_flex().size_full().items_center().gap(8).px(12)
      .bg(t.chrome).border_t(1).border_color(t.border).text_size(11)
      .child(item(this.workspaceName(), t.fg))
      .child(sep())
      .child(item(currentView(), t.accentText))
      .child(sep())
      .child(workersEl)
      .child(sep())
      .child(pendingEl)
      .child(div().flex_1())
      .child(item(tokens === null
        ? "tokens unavailable" : "tokens " + fmtNum(tokens),
        tokens === null ? t.unknown : t.secondary))
      .child(sep())
      .child(item(cost === null ? "cost unavailable" : "cost $" + cost,
        cost === null ? t.unknown : t.secondary))
      .child(sep())
      .child(item(live === null
        ? "terminals unavailable" : "terminals " + live,
        live === null ? t.unknown : t.secondary))
      .child(sep())
      .child(item(st.text, st.stale ? t.approval : t.done));
  }
}
