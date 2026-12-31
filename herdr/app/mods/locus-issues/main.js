// LOCUS Issues — open issues from the cached GitHub snapshot in
// state.json (githubSection carries the honesty note: fetched_at,
// last-known vs current). Refresh runs `locus github`, which hits the
// network and can fail honestly; its own output line is the feedback.
// items null = unavailable, [] = snapshot really has no open issues.
// Filter chips are All plus the labels actually present in the
// snapshot. Clicking an item only selects it and shows its URL as
// text to copy by hand — this mod never opens URLs (no verified
// open API here).
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import {
  StateView, arr, badge, button, chip, emptyNote, ageLabel,
  feedbackLine, githubSection, kv, panelHeader, val,
} from "./shared.js";

function labelsOf(item) {
  return (arr(item.labels) || []).filter((l) => typeof l === "string");
}

export default class LocusIssues extends StateView {
  init(props, cx) {
    this.filter = "all"; // "all" or a label name
    this.selected = null; // issue number
    super.init(props, cx);
  }

  row(t, item) {
    const selected = this.selected === item.number;
    const labels = labelsOf(item);
    const badges = labels.slice(0, 3)
      .map((l) => badge(t, l, t.accent2));
    if (labels.length > 3) {
      badges.push(badge(t, "+" + (labels.length - 3), t.unknown));
    }
    return h_flex().id("issue-" + val(item.number)).items_center().gap(8)
      .p(8).rounded(4).border(1)
      .bg(selected ? t.selection : t.panel)
      .border_color(selected ? t.borderStrong : t.border)
      .cursor_pointer().hover((s) => s.bg(t.hover))
      .on_click((_e, cx2) => {
        this.selected = selected ? null : item.number;
        cx2.notify();
      })
      .child(div().w(48).flex_shrink_0().text_size(12)
        .text_color(t.mutedText).child("#" + val(item.number)))
      .child(div().flex_1().truncate().text_size(12).text_color(t.fg)
        .child(val(item.title)))
      .children(badges)
      .child(div().flex_shrink_0().text_size(11).text_color(t.secondary)
        .child(val(item.author)))
      .child(div().flex_shrink_0().text_size(11).text_color(t.mutedText)
        .child(ageLabel(item.updated_at)));
  }

  detail(t, item) {
    const labels = labelsOf(item);
    return v_flex().gap(4).p(8).rounded(4).bg(t.bg).border(1)
      .border_color(t.border).children([
        div().text_size(13).font_semibold().text_color(t.fg)
          .child("#" + val(item.number) + " " + val(item.title)),
        kv(t, "state", val(item.state)),
        kv(t, "author", val(item.author)),
        kv(t, "updated", ageLabel(item.updated_at) +
          " (" + val(item.updated_at) + ")"),
        kv(t, "labels", labels.length ? labels.join(", ") : "none"),
        kv(t, "url", val(item.url), t.accentText),
        div().text_size(11).text_color(t.mutedText)
          .child("Salin URL di atas untuk membukanya manual."),
      ]);
  }

  render(cx) {
    const t = this.t();
    const state = this.cache.state;
    const section = githubSection(state, "issues");
    const items = section.items
      ? section.items.filter((i) => i && typeof i === "object")
        .slice()
        .sort((a, b) =>
          (Date.parse(b.updated_at || "") || 0) -
          (Date.parse(a.updated_at || "") || 0))
      : null;
    const rows = [
      div().text_size(11).text_color(t.mutedText).child(section.note),
    ];
    if (state && state.github && state.github.repo) {
      rows.push(div().text_size(11).text_color(t.mutedText)
        .child("repo " + state.github.repo));
    }
    if (items) {
      const labelSet = [];
      for (const item of items) {
        for (const l of labelsOf(item)) {
          if (!labelSet.includes(l)) labelSet.push(l);
        }
      }
      labelSet.sort();
      // A label filter whose label left the snapshot falls back to All
      // in effect (shown below), without mutating state during render.
      const active = this.filter === "all" || labelSet.includes(this.filter)
        ? this.filter : "all";
      rows.push(h_flex().flex_wrap().gap(4).children(
        [["all", "All " + items.length]].concat(labelSet.map((l) => [
          l, l + " " + items.filter((i) => labelsOf(i).includes(l)).length,
        ])).map(([id, label]) => chip(t, "filter-" + id, label,
          active === id,
          (_e, cx2) => { this.filter = id; cx2.notify(); }))));
      const selected = items.find((i) => i.number === this.selected);
      if (selected) rows.push(this.detail(t, selected));
      if (items.length === 0) {
        rows.push(emptyNote(t, "tidak ada issue terbuka dalam snapshot"));
      } else {
        const shown = active === "all" ? items
          : items.filter((i) => labelsOf(i).includes(active));
        if (shown.length === 0) {
          rows.push(emptyNote(t, "tidak ada issue untuk filter ini"));
        }
        for (const item of shown) rows.push(this.row(t, item));
      }
    } else {
      rows.push(emptyNote(t,
        "daftar issue unavailable — bukan berarti tidak ada issue"));
    }
    const body = [
      panelHeader(t, "Issues", this.cache,
        button(t, "refresh-github", "Refresh GitHub",
          { small: true, disabled: this.busy },
          (_e, cx2) => this.locus(cx2, ["github"]))),
      feedbackLine(t, this.feedback),
      v_flex().flex_1().gap(8).overflow_y_scrollbar().children(rows),
    ].filter(Boolean);
    return v_flex().size_full().bg(t.bg).p(12).gap(8).children(body);
  }
}
