// LOCUS Inbox — two honest sections:
//  (a) APPROVAL PENDING from `locus approval list` (this.approvals).
//      Grant runs `locus approval grant <id> --yes`: it approves the
//      exact sensitive command shown, once. It therefore takes two
//      clicks — Grant… only opens an inline confirmation repeating the
//      exact command; only "Ya, grant --yes" executes. Deny executes
//      `locus approval deny <id>` directly.
//  (b) INBOX items from state.json. "Tandai resolved" runs
//      `locus inbox resolve <id>`, which only marks the item resolved.
//      It is NOT an approval and never runs a command — labelled so.
// approvals null = list unavailable, [] = none pending; inbox null =
// unavailable, [] = really empty. The two are never conflated.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import {
  StateView, arr, badge, button, chip, emptyNote, ageLabel,
  feedbackLine, panelHeader, sectionLabel, val,
} from "./shared.js";

const KINDS = ["all", "approval", "decision", "question"];

function kindColor(t, kind) {
  if (kind === "approval") return t.approval;
  if (kind === "decision") return t.accent;
  if (kind === "question") return t.waiting;
  return t.unknown;
}

function isPending(item) {
  return item.status !== "resolved" && item.status !== "dismissed";
}

export default class LocusInbox extends StateView {
  init(props, cx) {
    this.wantApprovals = true; // before super.init: first refresh polls it
    this.confirmId = null;
    this.kindFilter = "all";
    this.showResolved = false;
    this.selectedId = null;
    super.init(props, cx);
  }

  approvalRow(t, cx, req) {
    const confirming = this.confirmId === req.id;
    const rows = [
      h_flex().items_center().gap(8)
        .child(badge(t, val(req.kind), t.approval))
        .child(div().flex_1().truncate().text_size(11)
          .text_color(t.mutedText).child(val(req.id)))
        .child(div().text_size(11).text_color(t.secondary)
          .child("agent " + val(req.agent))),
      h_flex().gap(8)
        .child(div().w(48).flex_shrink_0().text_size(11)
          .text_color(t.mutedText).child("cwd"))
        .child(div().flex_1().truncate().text_size(12)
          .text_color(t.secondary).child(val(req.cwd))),
      // The exact command, verbatim — this is what a grant approves.
      div().p(8).rounded(4).bg(t.bg).border(1).border_color(t.border)
        .text_size(12).text_color(t.fg).child(val(req.command)),
    ];
    if (confirming) {
      rows.push(
        div().text_size(12).text_color(t.approval)
          .child("Grant sekali pakai untuk perintah persis ini?"),
        div().text_size(11).text_color(t.mutedText).child(
          "Menjalankan: locus approval grant " + req.id +
          " --yes — menyetujui perintah di atas, satu kali, terikat " +
          "persis pada perintah itu."),
        h_flex().gap(8)
          .child(button(t, "grant-yes-" + req.id, "Ya, grant --yes",
            { primary: true, disabled: this.busy }, (_e, cx2) => {
              this.confirmId = null;
              this.locus(cx2, ["approval", "grant", req.id, "--yes"]);
            }))
          .child(button(t, "grant-cancel-" + req.id, "Batal", {},
            (_e, cx2) => { this.confirmId = null; cx2.notify(); })),
      );
    } else {
      rows.push(h_flex().gap(8)
        .child(button(t, "grant-" + req.id, "Grant…",
          { danger: true, disabled: this.busy }, (_e, cx2) => {
            this.confirmId = req.id;
            cx2.notify();
          }))
        .child(button(t, "deny-" + req.id, "Deny",
          { disabled: this.busy }, (_e, cx2) => {
            this.confirmId = null;
            this.locus(cx2, ["approval", "deny", req.id]);
          })));
    }
    return v_flex().gap(4).p(8).rounded(4).bg(t.panel).border(1)
      .border_color(confirming ? t.approval : t.border)
      .children(rows);
  }

  approvalsSection(t, cx) {
    const rows = [sectionLabel(t, "Approval pending")];
    if (this.approvals === null || this.approvals === undefined) {
      rows.push(emptyNote(t, "approval list unavailable (locus CLI?)"));
    } else if (this.approvals.length === 0) {
      rows.push(emptyNote(t, "tidak ada approval pending"));
    } else {
      for (const req of this.approvals) rows.push(this.approvalRow(t, cx, req));
    }
    return v_flex().gap(8).children(rows);
  }

  inboxSection(t, cx) {
    const state = this.cache.state;
    const inbox = state ? arr(state.inbox) : null;
    const rows = [sectionLabel(t, "Inbox")];
    rows.push(h_flex().flex_wrap().gap(4)
      .children(KINDS.map((k) => chip(t, "kind-" + k,
        k === "all" ? "All" : k, this.kindFilter === k,
        (_e, cx2) => { this.kindFilter = k; cx2.notify(); })))
      .child(chip(t, "toggle-resolved", "tampilkan resolved",
        this.showResolved, (_e, cx2) => {
          this.showResolved = !this.showResolved;
          cx2.notify();
        })));
    if (!inbox) {
      rows.push(emptyNote(t,
        "inbox unavailable (no state) — bukan berarti kosong"));
      return v_flex().gap(8).children(rows);
    }
    const items = inbox
      .filter((i) => i && typeof i === "object")
      .filter((i) => this.kindFilter === "all" || i.kind === this.kindFilter)
      .filter((i) => this.showResolved || isPending(i))
      .sort((a, b) =>
        (Date.parse(b.created_at || "") || 0) -
        (Date.parse(a.created_at || "") || 0));
    if (items.length === 0) {
      rows.push(emptyNote(t, inbox.length === 0
        ? "inbox kosong"
        : "tidak ada item untuk filter ini"));
    }
    for (const item of items) {
      const selected = this.selectedId === item.id;
      const row = h_flex().id("inbox-" + val(item.id)).items_center().gap(8)
        .p(8).rounded(4).border(1)
        .bg(selected ? t.selection : t.panel)
        .border_color(selected ? t.borderStrong : t.border)
        .cursor_pointer().hover((s) => s.bg(t.hover))
        .on_click((_e, cx2) => {
          this.selectedId = selected ? null : item.id;
          cx2.notify();
        })
        .child(badge(t, val(item.kind), kindColor(t, item.kind)))
        .child(div().flex_1().truncate().text_size(12).text_color(t.fg)
          .child(val(item.title || item.id)));
      if (!isPending(item)) row.child(badge(t, val(item.status), t.done));
      row.child(div().flex_shrink_0().text_size(11).text_color(t.mutedText)
        .child(ageLabel(item.created_at)));
      rows.push(row);
      if (selected) rows.push(this.inboxDetail(t, item));
    }
    return v_flex().gap(8).children(rows);
  }

  inboxDetail(t, item) {
    const rows = [
      div().text_size(13).font_semibold().text_color(t.fg)
        .child(val(item.title || item.id)),
      div().text_size(12).text_color(t.secondary)
        .child(val(item.summary)),
      h_flex().gap(8)
        .child(div().text_size(11).text_color(t.mutedText)
          .child("agent " + val(item.agent_id)))
        .child(div().text_size(11).text_color(t.mutedText).child(
          ageLabel(item.created_at) + " (" + val(item.created_at) + ")"))
        .child(div().text_size(11).text_color(t.mutedText)
          .child("status " + val(item.status))),
    ];
    if (isPending(item)) {
      rows.push(h_flex().items_center().gap(8)
        .child(button(t, "resolve-" + val(item.id), "Tandai resolved",
          { small: true, disabled: this.busy || !item.id }, (_e, cx2) => {
            this.locus(cx2, ["inbox", "resolve", item.id]);
          }))
        .child(div().flex_1().text_size(11).text_color(t.mutedText).child(
          "Resolve hanya menandai item ini selesai — bukan grant " +
          "approval dan tidak menjalankan perintah apa pun.")));
    }
    return v_flex().gap(4).p(8).rounded(4).bg(t.bg).border(1)
      .border_color(t.border).children(rows);
  }

  render(cx) {
    const t = this.t();
    const body = [
      panelHeader(t, "Inbox", this.cache),
      feedbackLine(t, this.feedback),
      v_flex().flex_1().gap(12).overflow_y_scrollbar().children([
        this.approvalsSection(t, cx),
        this.inboxSection(t, cx),
      ]),
    ].filter(Boolean);
    return v_flex().size_full().bg(t.bg).p(12).gap(8).children(body);
  }
}
