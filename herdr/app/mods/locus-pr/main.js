// LOCUS Pull Requests — open PRs from the cached GitHub snapshot in
// state.json (githubSection carries the honesty note: fetched_at,
// last-known vs current). Refresh runs `locus github`, which hits the
// network and can fail honestly; its own output line is the feedback.
// items null = unavailable, [] = snapshot really has no open PRs.
// Clicking an item only selects it and shows its URL as text to copy
// by hand — this mod never opens URLs (no verified open API here).
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import {
  StateView, arr, badge, button, chip, emptyNote, ageLabel,
  feedbackLine, githubSection, kv, panelHeader, val,
} from "./shared.js";

// Review pending = REVIEW_REQUIRED, or no decision recorded on a
// non-draft PR. A null review_decision still badges as "review
// unknown" on the row — the filter groups it, the badge doesn't lie.
function reviewState(item) {
  if (item.is_draft === true) return "draft";
  if (item.review_decision === "APPROVED") return "approved";
  if (item.review_decision === "CHANGES_REQUESTED") return "changes";
  if (item.review_decision === "REVIEW_REQUIRED") return "pending";
  if (!item.review_decision && item.is_draft === false) return "pending";
  return "unknown";
}

const FILTERS = [
  ["all", "All"],
  ["draft", "Draft"],
  ["approved", "Approved"],
  ["changes", "Changes requested"],
  ["pending", "Review pending"],
];

export default class LocusPr extends StateView {
  init(props, cx) {
    this.filter = "all";
    this.selected = null; // PR number
    super.init(props, cx);
  }

  row(t, item) {
    const selected = this.selected === item.number;
    const badges = [];
    if (item.is_draft === true) badges.push(badge(t, "draft", t.dormant));
    else if (item.review_decision === "APPROVED") {
      badges.push(badge(t, "approved", t.done));
    } else if (item.review_decision === "CHANGES_REQUESTED") {
      badges.push(badge(t, "changes requested", t.failed));
    } else if (item.review_decision === "REVIEW_REQUIRED") {
      badges.push(badge(t, "review pending", t.waiting));
    } else if (!item.review_decision) {
      badges.push(badge(t, "review unknown", t.unknown));
    } else {
      badges.push(badge(t, val(item.review_decision), t.unknown));
    }
    const labels = (arr(item.labels) || [])
      .filter((l) => typeof l === "string");
    for (const l of labels.slice(0, 3)) badges.push(badge(t, l, t.accent2));
    if (labels.length > 3) {
      badges.push(badge(t, "+" + (labels.length - 3), t.unknown));
    }
    return h_flex().id("pr-" + val(item.number)).items_center().gap(8)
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
    return v_flex().gap(4).p(8).rounded(4).bg(t.bg).border(1)
      .border_color(t.border).children([
        div().text_size(13).font_semibold().text_color(t.fg)
          .child("#" + val(item.number) + " " + val(item.title)),
        kv(t, "state", val(item.state)),
        kv(t, "author", val(item.author)),
        kv(t, "updated", ageLabel(item.updated_at) +
          " (" + val(item.updated_at) + ")"),
        kv(t, "draft", item.is_draft === null ||
          item.is_draft === undefined ? "unavailable"
          : String(item.is_draft)),
        kv(t, "review", val(item.review_decision)),
        kv(t, "url", val(item.url), t.accentText),
        div().text_size(11).text_color(t.mutedText)
          .child("Salin URL di atas untuk membukanya manual."),
      ]);
  }

  render(cx) {
    const t = this.t();
    const state = this.cache.state;
    const section = githubSection(state, "prs");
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
      rows.push(h_flex().flex_wrap().gap(4).children(
        FILTERS.map(([id, label]) => {
          const n = id === "all" ? items.length
            : items.filter((i) => reviewState(i) === id).length;
          return chip(t, "filter-" + id, label + " " + n,
            this.filter === id,
            (_e, cx2) => { this.filter = id; cx2.notify(); });
        })));
    }
    const selected = items
      ? items.find((i) => i.number === this.selected) : null;
    if (selected) rows.push(this.detail(t, selected));
    if (!items) {
      rows.push(emptyNote(t,
        "daftar PR unavailable — bukan berarti tidak ada PR"));
    } else if (items.length === 0) {
      rows.push(emptyNote(t, "tidak ada PR terbuka dalam snapshot"));
    } else {
      const shown = this.filter === "all" ? items
        : items.filter((i) => reviewState(i) === this.filter);
      if (shown.length === 0) {
        rows.push(emptyNote(t, "tidak ada PR untuk filter ini"));
      }
      for (const item of shown) rows.push(this.row(t, item));
    }
    const body = [
      panelHeader(t, "Pull Requests", this.cache,
        button(t, "refresh-github", "Refresh GitHub",
          { small: true, disabled: this.busy },
          (_e, cx2) => this.locus(cx2, ["github"]))),
      feedbackLine(t, this.feedback),
      v_flex().flex_1().gap(8).overflow_y_scrollbar().children(rows),
    ].filter(Boolean);
    return v_flex().size_full().bg(t.bg).p(12).gap(8).children(body);
  }
}
