// LOCUS locus-settings — overlay dialog (also the Settings center view):
// theme picker (Tokyo Night default / Dracula, persisted to
// ~/.locus/ui.json and mirrored to the host terminal theme), panel
// toggles, coordinator rename via the locus CLI, and honest info about
// where state/preferences live. Missing metrics render "unavailable".
import { div } from "gpui-kit";
import { h_flex, v_flex, Input, InputState } from "gpui-base";
import { home, run, setShared } from "herdr";
import {
  StateView, THEMES, agentsOf, banner, button, emptyNote, feedbackLine,
  fmtNum, kv, num, panelHeader, sectionLabel, themeName, val,
} from "./shared.js";

const SWATCH_KEYS = ["bg", "panel", "accent", "done", "failed"];

export default class LocusSettings extends StateView {
  init(props, cx) {
    this.renameInput = InputState.new({
      placeholder: "Nama tampilan coordinator",
    });
    super.init(props, cx);
  }

  applyTheme(cx, name) {
    setShared("locus.theme", name);
    this.saveUi(cx, { theme: name });
    run("app.theme", { name: "locus-" + name });
    this.feedback = { ok: true, text: "theme: " + THEMES[name].label };
    cx.notify();
  }

  themeRow(t, cx, name) {
    const theme = THEMES[name];
    const active = themeName(this.ui) === name;
    const swatches = h_flex().gap(4).children(SWATCH_KEYS.map((key) =>
      div().size(16).rounded(4).bg(theme[key]).border(1)
        .border_color(t.border)
        .accessibility_label(key + " " + theme[key])));
    return h_flex().id("theme-" + name).items_center().gap(12).p(8)
      .rounded(4).cursor_pointer()
      .bg(active ? t.selection : t.panel).border(1)
      .border_color(active ? t.borderStrong : t.border)
      .hover((s) => s.bg(t.hover))
      .accessibility_label("Theme " + theme.label + (active ? ", active" : ""))
      .on_click((_e, cx) => this.applyTheme(cx, name))
      .child(div().w(16).flex_shrink_0().text_size(12)
        .text_color(t.accentText).child(active ? "✓" : ""))
      .child(v_flex().flex_1().gap(2)
        .child(div().text_size(12).font_medium().text_color(t.fg)
          .child(theme.label + (name === "tokyo-night" ? " (default)" : "")))
        .child(div().text_size(11).text_color(t.mutedText)
          .child("host theme: locus-" + name)))
      .child(swatches);
  }

  coordinatorLabel() {
    const agents = agentsOf(this.cache.state);
    const coord = agents
      ? agents.find((a) => a && a.id === "coordinator") : null;
    if (!coord) return null;
    const label = coord.name || coord.display_name; // name = display label
    return typeof label === "string" && label ? label : null;
  }

  saveRename(cx) {
    const name = String(this.renameInput.value() || "").trim();
    if (!name) {
      this.feedback = {
        ok: false,
        text: "nama kosong — isi nama tampilan dulu, tidak ada yang dikirim",
      };
      cx.notify();
      return;
    }
    this.locus(cx, ["agents", "rename", "coordinator", name],
      "coordinator renamed to " + name);
  }

  render(cx) {
    const t = this.t();
    const state = this.cache.state;
    const usage = state && state.usage && typeof state.usage === "object"
      ? state.usage : null;
    const tokens = usage ? num(usage.tokens_total) : null;
    const cost = usage ? num(usage.cost_usd) : null;
    const coordLabel = this.coordinatorLabel();

    const root = v_flex().size_full().bg(t.bg).p(16).gap(16)
      .overflow_y_scrollbar()
      .child(panelHeader(t, "Settings", this.cache))

      .child(sectionLabel(t, "Theme"))
      .child(v_flex().gap(8)
        .child(this.themeRow(t, cx, "tokyo-night"))
        .child(this.themeRow(t, cx, "dracula")))
      .child(emptyNote(t,
        "Tema tersimpan di ~/.locus/ui.json dan diterapkan ke terminal " +
        "host (app.theme). Default: Tokyo Night."))

      .child(sectionLabel(t, "Panels"))
      .child(h_flex().gap(8)
        .child(button(t, "toggle-inspector", "Toggle inspector", {},
          () => run("layout.toggle", { id: "locus-inspector" })))
        .child(button(t, "toggle-agents", "Toggle agent sidebar", {},
          () => run("layout.toggle", { id: "locus-agents" }))))

      .child(sectionLabel(t, "Coordinator"))
      .child(kv(t, "current label",
        coordLabel === null ? "unavailable" : coordLabel,
        coordLabel === null ? t.unknown : t.fg))
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().min_w(0).h(32).px(8).flex().items_center()
          .rounded(4).bg(t.panel).border(1).border_color(t.border)
          .child(Input.new(this.renameInput).flex_1().h_full()
            .text_size(12).text_color(t.fg)))
        .child(button(t, "rename-save", "Simpan", { primary: true },
          (_e, cx) => this.saveRename(cx)))
        .child(button(t, "rename-reset", "Reset", {},
          (_e, cx) => this.locus(cx, ["agents", "rename", "coordinator"],
            "coordinator label reset"))))
      .child(emptyNote(t,
        "Simpan menjalankan: locus agents rename coordinator <nama>. " +
        "Reset menjalankan perintah yang sama tanpa nama (clear)."))

      .child(sectionLabel(t, "Info"))
      .child(v_flex().gap(4)
        .child(kv(t, "state file", home() + "/.locus/state.json"))
        .child(kv(t, "ui prefs", home() + "/.locus/ui.json"))
        .child(kv(t, "state", banner(this.cache)))
        .child(kv(t, "schema_version",
          state ? val(state.schema_version)
            : this.cache.status === "unsupported"
              ? val(this.cache.schemaVersion) + " (unsupported)"
              : "unavailable"))
        .child(kv(t, "theme", THEMES[themeName(this.ui)].label +
          " (" + themeName(this.ui) + ")"))
        .child(kv(t, "tokens",
          tokens === null ? "unavailable" : fmtNum(tokens),
          tokens === null ? t.unknown : t.fg))
        .child(kv(t, "cost",
          cost === null ? "unavailable" : "$" + cost,
          cost === null ? t.unknown : t.fg)))
      .child(emptyNote(t,
        "Token/cost hanya tampil bila ada di usage state.json; " +
        "absen = unavailable, tidak pernah ditebak."));

    const fb = feedbackLine(t, this.feedback);
    if (fb) root.child(fb);
    return root;
  }
}
