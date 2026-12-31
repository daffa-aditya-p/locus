// LOCUS Kanban — flat state columns (border-separated, no floating
// cards). Data only from ~/.locus/state.json via shared StateView
// (missing = unavailable, never empty-but-healthy). Mutations go
// through `locus task ...` so CLI gates stay in force: start is
// dependency/cap gated, and done requires a verify verdict — this UI
// never passes --force-unverified, so a rejection is shown as the CLI
// wrote it. GitHub counts live in PR/Issues/Summary, not here.
import { div } from "gpui-kit";
import { v_flex, h_flex, Input, InputState } from "gpui-base";
import {
  StateView, panelHeader, sectionLabel, button, chip, emptyNote,
  feedbackLine, val, arr, ageLabel,
} from "./shared.js";

// Always shown; cancelled/other appear only when they have tasks.
const BASE_COLUMNS = [
  ["todo", "Todo"], ["in_progress", "In progress"],
  ["blocked", "Blocked"], ["done", "Done"],
];
const EXTRA_COLUMNS = [["cancelled", "Cancelled"], ["other", "Other"]];
const KNOWN = { todo: 1, in_progress: 1, blocked: 1, done: 1, cancelled: 1 };
const PRIO_RANK = { critical: 0, high: 1, normal: 2, low: 3 };

function category(task) {
  return KNOWN[task.state] ? task.state : "other";
}
function stateColor(t, state) {
  switch (state) {
    case "todo": return t.secondary;
    case "in_progress": return t.working;
    case "blocked": return t.approval;
    case "done": return t.done;
    case "cancelled": return t.dim;
    default: return t.unknown;
  }
}
function prioColor(t, priority) {
  if (priority === "critical") return t.dangerText;
  if (priority === "high") return t.approval;
  if (priority === "normal") return t.secondary;
  if (priority === "low") return t.mutedText;
  return t.unknown;
}
function sortColumn(tasks) {
  return tasks.slice().sort((a, b) => {
    const pa = PRIO_RANK[a.priority] === undefined ? 4 : PRIO_RANK[a.priority];
    const pb = PRIO_RANK[b.priority] === undefined ? 4 : PRIO_RANK[b.priority];
    if (pa !== pb) return pa - pb;
    const ta = Date.parse(a.updated_at || "");
    const tb = Date.parse(b.updated_at || "");
    return (isFinite(tb) ? tb : -Infinity) - (isFinite(ta) ? ta : -Infinity);
  });
}
function assigneesOf(tasks) {
  const seen = {};
  const out = [];
  for (const task of tasks) {
    const who = task.assignee ? String(task.assignee) : null;
    if (who && !seen[who]) { seen[who] = 1; out.push(who); }
  }
  return out.sort();
}
// Chip rows chunked manually (no flex-wrap assumed).
function chipRows(chips, perRow) {
  const rows = [];
  for (let i = 0; i < chips.length; i += perRow) {
    rows.push(h_flex().gap(4).children(chips.slice(i, i + perRow)));
  }
  return rows;
}

export default class LocusKanban extends StateView {
  init(props, cx) {
    this.cxRef = cx;
    this.assigneeFilter = null; // null = All
    this.selectedId = null;
    this.doneFor = null; // task id whose summary input is open
    this.summaryInput = InputState.new({
      placeholder: "Summary penyelesaian (wajib)…",
    });
    this.summaryInput.on("submit", () => this.finishTask(this.cxRef));
    super.init(props, cx);
  }

  tasks() {
    const state = this.cache.state;
    const tasks = state ? arr(state.tasks) : null;
    if (!tasks) return null;
    return tasks.filter((x) => x && typeof x === "object");
  }

  finishTask(cx) {
    if (!this.doneFor) return;
    const summary = String(this.summaryInput.value() || "").trim();
    if (!summary) {
      this.feedback = {
        ok: false,
        text: "Summary wajib diisi sebelum menandai selesai.",
      };
      cx.notify();
      return;
    }
    // No --force-unverified: without a verify verdict the CLI rejects
    // this and feedbackLine shows that rejection verbatim.
    this.locus(cx, ["task", "done", this.doneFor, "--summary", summary]);
    this.doneFor = null;
  }

  render(cx) {
    this.cxRef = cx;
    const t = this.t();
    const tasks = this.tasks();
    const root = v_flex().size_full().bg(t.bg).p(12).gap(8)
      .child(panelHeader(t, "Kanban", this.cache));
    const fb = feedbackLine(t, this.feedback);
    if (fb) root.child(fb);

    if (!tasks) {
      return root.child(emptyNote(t,
        "Tasks unavailable — state belum terbaca, jadi kolom tidak " +
        "ditampilkan sebagai kosong."));
    }

    // ---- assignee filter
    const visible = this.assigneeFilter === null ? tasks
      : tasks.filter((x) => String(x.assignee || "") === this.assigneeFilter);
    const chips = [chip(t, "f-who-all", "All (" + tasks.length + ")",
      this.assigneeFilter === null,
      () => { this.assigneeFilter = null; cx.notify(); })];
    for (const who of assigneesOf(tasks)) {
      const n = tasks.filter(
        (x) => String(x.assignee || "") === who).length;
      chips.push(chip(t, "f-who-" + who, who + " (" + n + ")",
        this.assigneeFilter === who,
        () => { this.assigneeFilter = who; cx.notify(); }));
    }
    root.child(sectionLabel(t, "Assignee"))
      .children(chipRows(chips, 6));

    // ---- action bar for the selected task (same actions as Board)
    const selected = this.selectedId === null ? null
      : tasks.find((x) => String(x.id) === this.selectedId) || null;
    if (this.selectedId !== null && !selected) {
      root.child(h_flex().gap(8).items_center()
        .child(emptyNote(t, "Task terpilih sudah tidak ada di state."))
        .child(button(t, "sel-clear", "Tutup", { small: true },
          () => { this.selectedId = null; this.doneFor = null; cx.notify(); })));
    } else if (selected) {
      root.child(this.actionBar(t, cx, selected));
    }

    if (tasks.length === 0) {
      root.child(emptyNote(t, "Belum ada task."));
    } else if (visible.length === 0) {
      root.child(emptyNote(t,
        "Tidak ada task untuk assignee ini."));
    }

    // ---- flat columns, separated by borders
    const columns = BASE_COLUMNS.concat(EXTRA_COLUMNS.filter(([key]) =>
      visible.some((x) => category(x) === key)));
    const colEls = columns.map(([key, label]) => {
      const inCol = sortColumn(
        visible.filter((x) => category(x) === key));
      const col = v_flex().flex_1().h_full().gap(4).px(8).py(8).rounded(4)
        .bg(t.panel).border(1).border_color(t.border)
        .child(h_flex().gap(4).items_center()
          .child(div().size(8).rounded_full().bg(stateColor(t, key)))
          .child(div().flex_1().truncate().text_size(12).font_semibold()
            .text_color(t.fg).child(label))
          .child(div().text_size(11).text_color(t.mutedText)
            .child(String(inCol.length))));
      if (inCol.length === 0) {
        col.child(emptyNote(t, "kosong"));
      } else {
        col.child(v_flex().flex_1().gap(4).overflow_y_scrollbar()
          .children(inCol.map((task, i) => this.taskRow(t, cx, task, key, i))));
      }
      return col;
    });
    return root.child(h_flex().flex_1().items_start().gap(8).children(colEls));
  }

  taskRow(t, cx, task, colKey, i) {
    const id = task.id === undefined || task.id === null
      ? null : String(task.id);
    const isSel = id !== null && id === this.selectedId;
    const meta = val(task.assignee) + " · " + val(task.priority) +
      (colKey === "other" ? " · " + val(task.state) : "");
    return v_flex().id("task-" + colKey + "-" + i + "-" + (id || "noid"))
      .gap(4).px(8).py(4).rounded(4)
      .bg(isSel ? t.selection : t.bg).border(1)
      .border_color(isSel ? t.borderStrong : t.border)
      .cursor_pointer().hover((s) => s.bg(t.hover))
      .accessibility_label("task " + val(task.title || task.id))
      .on_click(() => {
        this.selectedId = id;
        if (this.doneFor !== id) this.doneFor = null;
        cx.notify();
      })
      .child(h_flex().gap(4).items_center()
        .child(div().flex_shrink_0().size(8).rounded_full()
          .bg(prioColor(t, task.priority))
          .accessibility_label("priority " + val(task.priority)))
        .child(div().flex_1().truncate().text_size(12).text_color(t.fg)
          .child(val(task.title || task.id))))
      .child(div().truncate().text_size(11).text_color(t.mutedText)
        .child(meta));
  }

  actionBar(t, cx, task) {
    const id = String(task.id);
    const terminal = task.state === "done" || task.state === "cancelled";
    const bar = v_flex().gap(4).px(8).py(8).rounded(4)
      .bg(t.panel).border(1).border_color(t.borderStrong)
      .child(h_flex().gap(8).items_center()
        .child(div().flex_1().truncate().text_size(12).font_semibold()
          .text_color(t.fg).child(val(task.title || task.id)))
        .child(div().truncate().text_size(11).text_color(t.mutedText)
          .child(id + " · " + val(task.state) + " · " +
            val(task.assignee) + " · " + val(task.priority) + " · " +
            ageLabel(task.updated_at))));
    const actions = h_flex().gap(8).items_center();
    if (task.state === "todo") {
      actions.child(button(t, "act-start", "Start",
        { primary: true, disabled: this.busy },
        () => this.locus(cx, ["task", "start", id])));
    }
    if (!terminal) {
      actions.child(button(t, "act-done", "Selesai…",
        { disabled: this.busy },
        () => { this.doneFor = id; cx.notify(); }));
      actions.child(button(t, "act-cancel", "Cancel",
        { danger: true, disabled: this.busy },
        () => this.locus(cx, ["task", "cancel", id])));
    }
    actions.child(button(t, "act-close", "Tutup", { small: true },
      () => { this.selectedId = null; this.doneFor = null; cx.notify(); }));
    bar.child(actions);
    if (task.state === "todo") {
      bar.child(emptyNote(t,
        "Start tunduk gate dependency + cap worker di CLI."));
    }
    if (this.doneFor === id && !terminal) {
      bar.child(h_flex().gap(8).items_center()
        .child(div().flex_1().child(Input.new(this.summaryInput)))
        .child(button(t, "act-done-confirm", "Tandai selesai",
          { primary: true, disabled: this.busy },
          () => this.finishTask(cx)))
        .child(button(t, "act-done-abort", "Batal",
          { small: true, disabled: this.busy },
          () => { this.doneFor = null; cx.notify(); })))
        .child(emptyNote(t,
          "CLI menolak bila belum ada verdict verify; penolakan " +
          "ditampilkan apa adanya, tidak di-bypass."));
    }
    return bar;
  }
}
