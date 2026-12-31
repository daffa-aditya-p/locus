// LOCUS locus-kanban mod for Herdr app (verified against herdr-app 0.1.21:
// `herdr-app check` passes on a copy; see docs/research/herdr-wave2.md §9).
// Rendering/clicks in a real window are NOT verified (headless VM).
// Data rule: LOCUS state comes only from ~/.locus/state.json (see
// herdr/STATE-SCHEMA.md), re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is labelled STALE with its timestamp. No invented metrics.
// Kanban: tasks from state.json grouped by state column (todo to done,
// with blocked), plus honest GitHub snapshot counts. No tasks in state =
// "unavailable"; empty columns are labelled, nothing invented.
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
// GitHub snapshot lines (state.github, see STATE-SCHEMA.md). null list =
// unknown, [] = fetched and empty; counts are items in the snapshot (the
// fetch has a limit), never claimed as totals. A non-ok status may carry
// last-known lists: shown only labelled as such, never as current.
function githubLines(state, withItems) {
  const gh = state ? state.github : null;
  if (!gh || typeof gh !== "object" || Array.isArray(gh)) {
    return ["GitHub: unavailable (no github section in state)"];
  }
  const repo = typeof gh.repo === "string" && gh.repo ? gh.repo : "repo unavailable";
  const prs = arr(gh.prs);
  const issues = arr(gh.issues);
  const count = (list) => (list === null ? "unavailable" : String(list.length));
  const fetched = typeof gh.fetched_at === "string" && gh.fetched_at
    ? gh.fetched_at : "unknown time";
  if (gh.status !== "ok") {
    const lines = ["GitHub unavailable (status: " + val(gh.status) + ", " + repo + ")"];
    if (gh.detail) lines.push("detail: " + val(gh.detail));
    if (prs !== null || issues !== null) {
      lines.push("last-known snapshot from " + fetched + " (not current): PRs " +
        count(prs) + " · issues " + count(issues));
    }
    return lines;
  }
  const lines = ["GitHub " + repo + " — open PRs in snapshot: " + count(prs) +
    " · open issues in snapshot: " + count(issues) +
    " (fetched " + fetched + "; fetch limit may apply)"];
  if (withItems) {
    if (prs === null) lines.push("- PR list unavailable");
    else if (prs.length === 0) lines.push("- no open PRs in snapshot");
    for (const pr of prs || []) {
      if (!pr || typeof pr !== "object") continue;
      let line = "- PR #" + val(pr.number) + " " + val(pr.title);
      if (pr.is_draft === true) line += " [draft]";
      if (pr.review_decision) line += " [review: " + val(pr.review_decision) + "]";
      if (pr.author) line += " by " + val(pr.author);
      lines.push(line);
    }
    if (issues === null) lines.push("- issue list unavailable");
    else if (issues.length === 0) lines.push("- no open issues in snapshot");
    for (const issue of issues || []) {
      if (!issue || typeof issue !== "object") continue;
      let line = "- issue #" + val(issue.number) + " " + val(issue.title);
      const labels = arr(issue.labels);
      const labelNames = labels ? labels.filter((l) => typeof l === "string") : [];
      if (labelNames.length > 0) line += " [" + labelNames.join(", ") + "]";
      if (issue.author) line += " by " + val(issue.author);
      lines.push(line);
    }
  }
  return lines;
}

// Task columns side by side; unknown states are listed below, never dropped.
function columns(t, tasks, cols, taskLine) {
  const known = {};
  const colEls = cols.map((col) => {
    known[col] = true;
    const inCol = tasks.filter(
      (task) => task && typeof task === "object" && task.state === col);
    const rows = [div().font_semibold().text_color(t.muted)
      .child(col + " (" + inCol.length + ")")];
    if (inCol.length === 0) rows.push(div().text_color(t.dim).child("- none"));
    for (const task of inCol) {
      rows.push(div().text_color(t.foreground).child(taskLine(task)));
    }
    return v_flex().flex_1().gap(3).children(rows);
  });
  const other = tasks.filter(
    (task) => task && typeof task === "object" && !known[task.state]);
  const foot = [];
  if (other.length > 0) {
    foot.push("other/unknown state (" + other.length + ")");
    for (const task of other) {
      foot.push(taskLine(task) + " [state: " + val(task.state) + "]");
    }
  }
  return { colEls, foot };
}

function boardPanel(t, title, cache, cols, taskLine, state) {
  const tasks = state ? arr(state.tasks) : null;
  const head = v_flex().size_full().bg(t.surface).p(10).gap(6).text_size(13)
    .child(div().font_semibold().text_color(t.foreground).child(title))
    .child(div().text_size(11).text_color(t.muted).child(banner(cache)));
  if (!tasks) {
    return head.child(div().text_color(t.foreground)
      .child("tasks unavailable (no state)"))
      .children(githubLines(state, false).map(
        (s) => div().text_color(t.muted).child(s)));
  }
  const { colEls, foot } = columns(t, tasks, cols, taskLine);
  return head
    .child(h_flex().flex_1().gap(10).overflow_y_scrollbar().children(colEls))
    .children(foot.map((s) => div().text_color(t.foreground).child(s)))
    .children(githubLines(state, false).map(
      (s) => div().text_color(t.muted).child(s)));
}

const COLUMNS_LIST = ["todo", "in_progress", "blocked", "review", "done"];

function taskLine(task) {
  let line = "- " + val(task.title || task.id);
  const who = task.assignee || task.agent_id;
  if (who) line += " [" + val(who) + "]";
  if (task.priority) line += " (" + val(task.priority) + ")";
  return line;
}

export default class LocusKanban extends StateView {
  render(cx) {
    const t = theme();
    return boardPanel(t, "Kanban", this.cache, COLUMNS_LIST, taskLine,
      this.cache.state);
  }
}
