// LOCUS locus-topbar — chrome bar (44px): brand + workspace name, the ONE
// Workspace dropdown (Popover) switching the center stack between the 8
// views, pending-inbox badge, and a fresh/STALE/unavailable state badge.
// Data comes only from ~/.locus/state.json via shared.js StateView;
// missing state renders "unavailable", never a fake 0 or healthy empty.
import { div } from "gpui-kit";
import { h_flex, v_flex, Popover } from "gpui-base";
import { spaces } from "herdr";
import {
  StateView, VIEWS, badge, currentView, isStale, pendingInbox, selectView,
} from "./shared.js";

export default class LocusTopbar extends StateView {
  init(props, cx) {
    this.open = false;
    this.highlight = 0;
    this.handle = cx.focus_handle();
    super.init(props, cx);
  }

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

  stateBadge(t) {
    const cache = this.cache;
    if (cache.status === "loading") return badge(t, "state loading", t.unknown);
    if (cache.status === "unsupported") {
      return badge(t, "state unsupported schema", t.failed);
    }
    if (cache.status !== "ok" || !cache.state) {
      return badge(t, "state unavailable", t.failed);
    }
    if (isStale(cache)) return badge(t, "state STALE", t.approval);
    return badge(t, "state fresh", t.done);
  }

  choose(view, cx) {
    this.open = false;
    selectView(view);
    cx.notify();
  }

  dropdown(t) {
    const active = currentView();
    const trigger = h_flex().id("workspace-trigger").flex_shrink_0()
      .items_center().gap(8).px(12).py(4).rounded(4)
      .bg(this.open ? t.selection : t.hover).border(1)
      .border_color(this.open ? t.borderStrong : t.border)
      .cursor_pointer().hover((s) => s.bg(t.selection))
      .track_focus(this.handle)
      .accessibility_label("Workspace view menu, current view " + active)
      .child(div().text_size(12).font_medium().text_color(t.fg)
        .child("Workspace · " + active))
      .child(div().text_size(11).text_color(t.mutedText).child("▾"));

    const items = VIEWS.map((view, i) => {
      const isActive = view === active;
      const isHi = i === this.highlight;
      return h_flex().id("workspace-view-" + view).items_center().gap(8)
        .px(8).py(4).rounded(4).cursor_pointer()
        .bg(isHi ? t.selection : isActive ? t.hover : t.overlay)
        .hover((s) => s.bg(t.selection))
        .accessibility_label(view + (isActive ? ", current view" : ""))
        .on_click((_e, cx) => this.choose(view, cx))
        .child(div().w(16).flex_shrink_0().text_size(12)
          .text_color(t.accentText).child(isActive ? "✓" : ""))
        .child(div().flex_1().text_size(12).font_medium()
          .text_color(isActive ? t.fg : t.secondary)
          .child(view));
    });

    const content = v_flex().id("workspace-dropdown").w(220).p(4).gap(2)
      .rounded(4).bg(t.overlay).border(1).border_color(t.border)
      .track_focus(this.handle)
      .on_key_down((e, cx) => {
        if (e.key === "down") {
          this.highlight = (this.highlight + 1) % VIEWS.length;
        } else if (e.key === "up") {
          this.highlight = (this.highlight + VIEWS.length - 1) % VIEWS.length;
        } else if (e.key === "enter") {
          this.choose(VIEWS[this.highlight], cx);
          return;
        } else if (e.key === "escape") {
          this.open = false;
        } else {
          return;
        }
        cx.notify();
      })
      .children(items);

    return Popover.new("locus-workspace-menu").open(this.open)
      .on_open_change((open, cx) => {
        this.open = open;
        if (open) {
          const at = VIEWS.indexOf(currentView());
          this.highlight = at >= 0 ? at : 0;
          this.handle.focus();
        }
        cx.notify();
      })
      .trigger(trigger).content(content);
  }

  render(cx) {
    const t = this.t();
    const pending = pendingInbox(this.cache.state);
    const pendingBadge = pending === null
      ? badge(t, "pending unavailable", t.unknown)
      : badge(t, "pending " + pending.length,
          pending.length > 0 ? t.waiting : t.done);

    return h_flex().size_full().items_center().gap(12).px(12)
      .bg(t.chrome).border_b(1).border_color(t.border)
      .child(div().flex_shrink_0().text_size(14).font_semibold()
        .text_color(t.fg).child("locus."))
      .child(div().min_w(0).truncate().text_size(12).text_color(t.secondary)
        .child(this.workspaceName() === "locus" ? "" : this.workspaceName()))
      .child(this.dropdown(t))
      .child(div().flex_1())
      .child(pendingBadge)
      .child(this.stateBadge(t));
  }
}
