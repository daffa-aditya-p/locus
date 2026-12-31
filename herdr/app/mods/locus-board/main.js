// LOCUS Board — filtered task list with actions. Data only from
// ~/.locus/state.json via shared StateView (missing = unavailable,
// never empty-but-healthy). Mutations go through `locus task ...` so
// CLI gates stay in force: start is dependency/cap gated, and done
// requires a verify verdict — this UI never passes --force-unverified,
// so a rejection is shown as the CLI wrote it. GitHub counts live in
// PR/Issues/Summary, not here.
import { div } from "gpui-kit";
import { v_flex, h_flex, Input, InputState } from "gpui-base";
import {
  StateView, panelHeader, sectionLabel, button, chip, badge, emptyNote,
  feedbackLine, val, arr, ageLabel,
} from "./shared.js";

const STATUS_FILTERS = [
  ["all", "All"], ["todo", "Todo"], ["in_progress", "In progress"],
  ["blocked", "Blocked"], ["done", "Done"], ["cancelled", "Cancelled"],
  ["other", "Other"],
];
const KNOWN = { todo: 1, in_progress: 1, blocked: 1, done: 1, cancelled: 1 };
const STATE_RANK = { in_progress: 0, blocked: 1, todo: 2, done: 4, cancelled: 5 };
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
function stateLabel(task) {
  // Unknown/manual states (backlog, review, ...) keep their real name.
  return task.state ? String(task.state) : "unavailable";
}
function prioColor(t, priority) {
  if (priority === "critical") return t.dangerText;
  if (priority === "high") return t.approval;
  return t.mutedText;
}
function sortTasks(tasks) {
  return tasks.slice().sort((a, b) => {
    const ra = STATE_RANK[a.state] === undefined ? 3 : STATE_RANK[a.state];
    const rb = STATE_RANK[b.state] === undefined ? 3 : STATE_RANK[b.state];
    if (ra !== rb) return ra - rb;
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

export default class LocusBoard extends StateView {
  init(props, cx) {
    this.cxRef = cx;
    this.statusFilter = "all";
    this.assigneeFilter = null; // null = All
    this.selectedId = null;
    this.doneFor = null; // task id whose summary input is open
    this.newAssignee = null; // null = no assignee on add
    this.titleInput = InputState.new({ placeholder: "Judul task baru…" });
    this.titleInput.on("submit", () => this.addTask(this.cxRef));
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

  addTask(cx) {
    const title = String(this.titleInput.value() || "").trim();
    if (!title) {
      this.feedback = { ok: false, text: "Judul task kosong — isi dulu." };
      cx.notify();
      return;
    }
    const args = ["task", "add", title];
    if (this.newAssignee) args.push("--assignee", this.newAssignee);
    this.locus(cx, args);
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
      .child(panelHeader(t, "Board", this.cache));
    const fb = feedbackLine(t, this.feedback);
    if (fb) root.child(fb);

    // ---- add task (CLI validates; works even if state is unreadable)
    const state = this.cache.state;
    const agentIds = state && arr(state.agents)
      ? state.agents.filter((a) => a && a.id).map((a) => String(a.id))
      : [];
    const addIds = agentIds.slice();
    for (const who of assigneesOf(tasks || [])) {
      if (!addIds.includes(who)) addIds.push(who);
    }
    const addChips = [chip(t, "add-none", "Tanpa assignee",
      this.newAssignee === null,
      () => { this.newAssignee = null; cx.notify(); })];
    for (const who of addIds) {
      addChips.push(chip(t, "add-" + who, who, this.newAssignee === who,
        () => { this.newAssignee = who; cx.notify(); }));
    }
    root.child(sectionLabel(t, "Tambah task"))
      .child(h_flex().gap(8).items_center()
        .child(div().w(420).px(8).py(4).rounded(4).bg(t.bg).border(1)
          .border_color(t.borderStrong).child(Input.new(this.titleInput)))
        .child(button(t, "add-task", "Tambah",
          { primary: true, disabled: this.busy },
          () => this.addTask(cx))))
      .children(chipRows(addChips, 6));

    if (!tasks) {
      return root.child(emptyNote(t,
        "Tasks unavailable — state belum terbaca, jadi daftar tidak " +
        "ditampilkan sebagai kosong."));
    }
    if (tasks.length === 0) {
      return root.child(emptyNote(t, "Belum ada task."));
    }

    // ---- filters (faceted counts: each dimension counts within the
    // other dimension's current selection)
    const byAssignee = this.assigneeFilter === null ? tasks
      : tasks.filter((x) => String(x.assignee || "") === this.assigneeFilter);
    const byStatus = this.statusFilter === "all" ? tasks
      : tasks.filter((x) => category(x) === this.statusFilter);
    const statusChips = STATUS_FILTERS.map(([key, label]) => {
      const n = key === "all" ? byAssignee.length
        : byAssignee.filter((x) => category(x) === key).length;
      return chip(t, "f-status-" + key, label + " (" + n + ")",
        this.statusFilter === key,
        () => { this.statusFilter = key; cx.notify(); });
    });
    const assigneeChips = [chip(t, "f-who-all",
      "All (" + byStatus.length + ")", this.assigneeFilter === null,
      () => { this.assigneeFilter = null; cx.notify(); })];
    for (const who of assigneesOf(tasks)) {
      const n = byStatus.filter(
        (x) => String(x.assignee || "") === who).length;
      assigneeChips.push(chip(t, "f-who-" + who, who + " (" + n + ")",
        this.assigneeFilter === who,
        () => { this.assigneeFilter = who; cx.notify(); }));
    }
    root.child(sectionLabel(t, "Status"))
      .children(chipRows(statusChips, 7))
      .child(sectionLabel(t, "Assignee"))
      .children(chipRows(assigneeChips, 6));

    // ---- action panel for the selected task
    const selected = this.selectedId === null ? null
      : tasks.find((x) => String(x.id) === this.selectedId) || null;
    if (this.selectedId !== null && !selected) {
      root.child(h_flex().gap(8).items_center()
        .child(emptyNote(t, "Task terpilih sudah tidak ada di state."))
        .child(button(t, "sel-clear", "Tutup", { small: true },
          () => { this.selectedId = null; this.doneFor = null; cx.notify(); })));
    } else if (selected) {
      root.child(this.actionPanel(t, cx, selected));
    }

    // ---- list
    const visible = sortTasks(byStatus.filter((x) =>
      this.assigneeFilter === null ||
      String(x.assignee || "") === this.assigneeFilter));
    if (visible.length === 0) {
      return root.child(emptyNote(t,
        "Tidak ada task yang cocok dengan filter."));
    }
    const rows = visible.map((task, i) => {
      const id = task.id === undefined || task.id === null
        ? null : String(task.id);
      const isSel = id !== null && id === this.selectedId;
      return h_flex().id("task-" + i + "-" + (id || "noid"))
        .gap(8).items_center().px(8).py(4).rounded(4)
        .bg(isSel ? t.selection : t.panel).border(1)
        .border_color(isSel ? t.borderStrong : t.border)
        .cursor_pointer().hover((s) => s.bg(t.hover))
        .accessibility_label("task " + val(task.title || task.id))
        .on_click(() => {
          this.selectedId = id;
          if (this.doneFor !== id) this.doneFor = null;
          cx.notify();
        })
        .child(div().flex_1().truncate().text_size(12).text_color(t.fg)
          .child(val(task.title || task.id)))
        .child(badge(t, stateLabel(task), stateColor(t, task.state)))
        .child(div().w(88).flex_shrink_0().truncate().text_size(11)
          .text_color(t.secondary).child(val(task.assignee)))
        .child(div().w(64).flex_shrink_0().truncate().text_size(11)
          .text_color(prioColor(t, task.priority))
          .child(val(task.priority)))
        .child(div().w(72).flex_shrink_0().truncate().text_size(11)
          .text_color(t.mutedText).child(ageLabel(task.updated_at)));
    });
    return root.child(
      v_flex().flex_1().gap(4).overflow_y_scrollbar().children(rows));
  }

  actionPanel(t, cx, task) {
    const id = String(task.id);
    const terminal = task.state === "done" || task.state === "cancelled";
    const panel = v_flex().gap(4).px(8).py(8).rounded(4)
      .bg(t.panel).border(1).border_color(t.borderStrong)
      .child(sectionLabel(t, "Task terpilih"))
      .child(div().truncate().text_size(12).font_semibold()
        .text_color(t.fg).child(val(task.title || task.id)))
      .child(div().truncate().text_size(11).text_color(t.mutedText)
        .child(id + " · " + stateLabel(task) + " · " +
          val(task.assignee) + " · " + val(task.priority) + " · " +
          ageLabel(task.updated_at)));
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
    panel.child(actions);
    if (task.state === "todo") {
      panel.child(emptyNote(t,
        "Start tunduk gate dependency + cap worker di CLI."));
    }
    if (this.doneFor === id && !terminal) {
      panel.child(h_flex().gap(8).items_center()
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
    return panel;
  }
}
