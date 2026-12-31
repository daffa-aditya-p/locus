// LOCUS shared UI module — SINGLE SOURCE OF TRUTH for every locus-* mod.
//
// Herdr mods may only import files inside their own mod folder (verified
// herdr-app 0.1.21: `../locus-shared/theme.js` is rejected as outside the
// application directory), so scripts/sync-herdr-shared.sh copies this file
// into each mod as shared.js. Edit HERE, then run the sync script; the
// copies carry a generated header and `--check` fails on drift.
//
// Data rules (herdr/STATE-SCHEMA.md): state comes only from
// ~/.locus/state.json, re-read every 3 s. Missing/null renders
// "unavailable" — never 0, idle, or empty-but-healthy. State older than
// 120 s is STALE. UI preferences (theme) live in ~/.locus/ui.json, which
// the locus CLI never writes; mods write it with writeTextFile CAS.
// Mutations go through exec("locus", [...]) so every CLI gate (approval,
// verification, worker cap) stays in force. No invented metrics.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import {
  checking, exec, home, readTextFile, run, setShared, shared, writeTextFile,
} from "herdr";

export const STALE_AFTER_MS = 120000;
export const REFRESH_MS = 3000;

// ---------------------------------------------------------------- themes
// Semantic tokens, centralized. Tokyo Night is the default, Dracula the
// alternative; both selectable in Settings and persisted in ui.json.
// Contrast (WCAG, computed): every text token is >= 4.5:1 on bg/panel/
// selection except `dim`, which is disabled/non-essential only — the
// mandated Tokyo muted #565F89 is 2.35:1 on surface, so it is kept as
// `dim` and small muted text uses the lightened `mutedText`. Dracula's
// mandated surface #44475A is its selection color; panel is the derived
// blend #363848 so text hierarchy survives (see docs/research/
// herdr-native-ui.md for the full contrast table).
export const THEMES = {
  "tokyo-night": {
    label: "Tokyo Night",
    bg: "#1A1B26", chrome: "#16161E", panel: "#24283B", surface: "#24283B",
    hover: "#292E42", selection: "#292E42", pressed: "#343B57",
    overlay: "#2F354D", border: "#3B4261", borderStrong: "#737AA2",
    fg: "#C0CAF5", secondary: "#A9B1D6", mutedText: "#8D96C1",
    dim: "#565F89", accent: "#7AA2F7", accentText: "#7AA2F7",
    accent2: "#BB9AF7", working: "#7AA2F7", waiting: "#E0AF68",
    approval: "#FF9E64", failed: "#F7768E", dangerText: "#F7768E",
    done: "#9ECE6A", dormant: "#737AA2", unknown: "#737AA2",
    terminalBg: "#1A1B26", terminalFg: "#C0CAF5",
  },
  "dracula": {
    label: "Dracula",
    bg: "#282A36", chrome: "#21222C", panel: "#363848", surface: "#44475A",
    hover: "#3D4156", selection: "#44475A", pressed: "#4E5269",
    overlay: "#4E5269", border: "#4B4F68", borderStrong: "#7582A9",
    fg: "#F8F8F2", secondary: "#C9CCE0", mutedText: "#98A3C2",
    dim: "#6272A4", accent: "#BD93F9", accentText: "#D0AEFA",
    accent2: "#FF79C6", working: "#8BE9FD", waiting: "#F1FA8C",
    approval: "#FFB86C", failed: "#FF5555", dangerText: "#FF8080",
    done: "#50FA7B", dormant: "#8894B8", unknown: "#8894B8",
    terminalBg: "#282A36", terminalFg: "#F8F8F2",
  },
};
export const DEFAULT_THEME = "tokyo-night";
export function themeName(ui) {
  const known = (n) => typeof n === "string" &&
    Object.prototype.hasOwnProperty.call(THEMES, n);
  const fromShared = shared("locus.theme");
  if (known(fromShared)) return fromShared;
  if (ui && known(ui.theme)) return ui.theme;
  return DEFAULT_THEME;
}
export function tokens(ui) {
  return THEMES[themeName(ui)];
}

// ---------------------------------------------------------------- helpers
export function val(v) {
  if (v === null || v === undefined || v === "") return "unavailable";
  return String(v);
}
export function num(v) {
  return typeof v === "number" && isFinite(v) ? v : null;
}
export function arr(v) {
  return Array.isArray(v) ? v : null;
}
export function fmtNum(v) {
  const n = num(v);
  if (n === null) return "unavailable";
  return n.toLocaleString("en-US");
}
export function ageLabel(iso) {
  const t = Date.parse(iso || "");
  if (!isFinite(t)) return "time unavailable";
  const s = Math.max(0, Math.round((Date.now() - t) / 1000));
  if (s < 60) return s + "s ago";
  if (s < 3600) return Math.round(s / 60) + "m ago";
  if (s < 86400) return Math.round(s / 3600) + "h ago";
  return Math.round(s / 86400) + "d ago";
}

// One-line honesty banner: fresh / STALE+timestamp / unavailable.
export function banner(cache) {
  if (cache.status === "loading") return "state: loading";
  if (cache.status === "unsupported") {
    return "state: unsupported schema_version " + val(cache.schemaVersion);
  }
  if (cache.status !== "ok" || !cache.state) return "state: unavailable";
  const ts = typeof cache.state.updated_at === "string"
    ? cache.state.updated_at : "unknown time";
  const t = Date.parse(ts);
  if (!isFinite(t) || Math.abs(Date.now() - t) > STALE_AFTER_MS) {
    return "STALE state from " + ts + " (not live)";
  }
  return "state updated " + ageLabel(ts);
}
export function isStale(cache) {
  if (!cache.state) return false;
  const t = Date.parse(cache.state.updated_at || "");
  return !isFinite(t) || Math.abs(Date.now() - t) > STALE_AFTER_MS;
}

// ------------------------------------------------------------ view routing
// The one Workspace dropdown (topbar) and every navigation action use
// this list; ids must match the center stack in layouts/locus.json.
export const VIEWS = [
  "Terminal", "Board", "Inbox", "PR", "Issues", "Kanban", "Summary",
  "Settings",
];
export const VIEW_CHILDREN = {
  Terminal: "locus-center-terminal",
  Board: "locus-center-board",
  Inbox: "locus-center-inbox",
  PR: "locus-center-pr",
  Issues: "locus-center-issues",
  Kanban: "locus-center-kanban",
  Summary: "locus-center-summary",
  Settings: "locus-center-settings",
};
export function currentView() {
  const v = shared("locus.view");
  return VIEWS.includes(v) ? v : "Terminal";
}
export function selectView(name) {
  const child = VIEW_CHILDREN[name];
  if (!child) return;
  setShared("locus.view", name);
  run("layout.select", { stack: "locus-center", child });
}

// ------------------------------------------------------------- agent status
// Real CLI statuses are working | assigned | idle (plus blocked/done/
// unknown if a future writer emits them). Map to the UI vocabulary
// without inventing data: assigned = queued for a worker (waiting),
// idle = dormant. failed only when the state literally says so.
export function statusMeta(t, status) {
  switch (status) {
    case "working": return { label: "working", color: t.working, glyph: "●" };
    case "assigned": return { label: "assigned", color: t.waiting, glyph: "●" };
    case "waiting": return { label: "waiting", color: t.waiting, glyph: "●" };
    case "blocked": return { label: "blocked", color: t.approval, glyph: "!" };
    case "approval": return { label: "approval", color: t.approval, glyph: "!" };
    case "failed": return { label: "failed", color: t.failed, glyph: "×" };
    case "error": return { label: "failed", color: t.failed, glyph: "×" };
    case "done": return { label: "done", color: t.done, glyph: "✓" };
    case "idle": return { label: "dormant", color: t.dormant, glyph: "○" };
    case "dormant": return { label: "dormant", color: t.dormant, glyph: "○" };
    default: return { label: "unavailable", color: t.unknown, glyph: "○" };
  }
}
export function statusDot(t, status) {
  const m = statusMeta(t, status);
  return div().flex_shrink_0().size(8).rounded_full().bg(m.color)
    .accessibility_label("status " + m.label);
}
export function badge(t, text, color) {
  return h_flex().flex_shrink_0().items_center().gap(4).px(6).py(2)
    .rounded(4).bg(t.bg).border(1).border_color(t.border)
    .child(div().size(6).rounded_full().bg(color))
    .child(div().text_size(11).font_medium().text_color(t.secondary)
      .child(text));
}
export function statusBadge(t, status) {
  const m = statusMeta(t, status);
  return badge(t, m.label, m.color);
}

// ------------------------------------------------------------- components
export function sectionLabel(t, text) {
  return div().text_size(11).font_semibold().text_color(t.secondary)
    .child(text.toUpperCase());
}
export function panelHeader(t, title, cache, right) {
  const head = h_flex().items_center().gap(8)
    .child(div().text_size(15).font_semibold().text_color(t.fg).child(title))
    .child(div().flex_1());
  // Fresh state is already shown in topbar/statusbar; the header banner
  // only speaks up when something is wrong (stale/unavailable/loading).
  const fresh = cache.status === "ok" && cache.state && !isStale(cache);
  if (!fresh) {
    head.child(div().text_size(11).text_color(t.approval)
      .child(banner(cache)));
  }
  if (right) head.child(right);
  return head;
}
// Native-feeling button: flat, 4px radius, hover/pressed via tokens.
// opts: {primary, danger, disabled, small}
export function button(t, id, label, opts, onClick) {
  const o = opts || {};
  const fg = o.disabled ? t.dim
    : o.primary ? t.bg
    : o.danger ? t.dangerText : t.fg;
  const bg = o.primary && !o.disabled ? t.accent : t.hover;
  const el = div().id(id).flex_shrink_0().px(o.small ? 6 : 10)
    .py(o.small ? 2 : 4).rounded(4).bg(bg).border(1)
    .border_color(o.primary && !o.disabled ? t.accent : t.border)
    .text_size(o.small ? 11 : 12).font_medium().text_color(fg)
    .accessibility_label(label).child(label);
  if (!o.disabled) {
    el.cursor_pointer()
      .hover((s) => s.bg(o.primary ? t.accent : t.selection))
      .on_click(onClick);
  }
  return el;
}
// Filter chip; active = selection bg + accent text.
export function chip(t, id, label, active, onClick) {
  return div().id(id).flex_shrink_0().px(8).py(2).rounded(4)
    .bg(active ? t.selection : t.bg).border(1)
    .border_color(active ? t.accent : t.border)
    .text_size(11).font_medium()
    .text_color(active ? t.accentText : t.secondary)
    .cursor_pointer().hover((s) => s.bg(t.hover))
    .on_click(onClick).child(label);
}
export function kv(t, key, value, valueColor) {
  return h_flex().gap(8).items_center()
    .child(div().w(96).flex_shrink_0().text_size(11).text_color(t.mutedText)
      .child(key))
    .child(div().flex_1().truncate().text_size(12)
      .text_color(valueColor || t.fg).child(value));
}
export function emptyNote(t, text) {
  return div().text_size(12).text_color(t.mutedText).child(text);
}
export function feedbackLine(t, feedback) {
  if (!feedback) return null;
  return div().text_size(11).truncate()
    .text_color(feedback.ok ? t.done : t.dangerText)
    .child(feedback.text);
}

// GitHub snapshot honesty header, shared by PR/Issues/Summary. Returns
// {ok, items, note} — items null means unavailable, never render as 0.
export function githubSection(state, kind) {
  const gh = state && state.github && typeof state.github === "object"
    ? state.github : null;
  if (!gh) {
    return { items: null, note: "GitHub snapshot unavailable (no cache yet; run locus github)" };
  }
  const items = arr(gh[kind]);
  const fetched = gh.fetched_at
    ? "fetched " + ageLabel(gh.fetched_at) + " (" + gh.fetched_at + ")"
    : "never fetched";
  if (gh.status !== "ok") {
    return {
      items,
      note: "GitHub " + val(gh.status) + " — " + val(gh.detail) +
        (items ? "; showing last-known snapshot, " + fetched + " (not current)"
               : "; no snapshot available"),
    };
  }
  return {
    items,
    note: "open " + (kind === "prs" ? "PRs" : "issues") +
      " in snapshot (fetch limit applies), " + fetched,
  };
}

// --------------------------------------------------------------- base view
// Owns the state.json + ui.json cache for one mod copy. Subclasses may
// set this.wantApprovals = true in init (before super.init runs the
// first refresh — set it in a field initializer or override init and
// set the flag first) to also poll `locus approval list`.
export class StateView extends View {
  init(_props, cx) {
    this.cache = { status: "loading", state: null };
    this.ui = {};
    this.uiRaw = null;
    this.approvals = null; // null = unavailable, [] = none pending
    this.feedback = null;
    this.busy = false;
    if (checking()) {
      this.cache = { status: "unavailable", state: null };
      return;
    }
    cx.timer.every(REFRESH_MS, (cx) => this.refresh(cx));
    this.refresh(cx);
  }

  t() {
    return tokens(this.ui);
  }

  refresh(cx) {
    if (this.refreshing) return; // no overlap: stale results must not
    this.refreshing = true;      // overwrite newer cache/uiRaw
    cx.spawn(async (cx) => {
      try { await this.refreshOnce(cx); }
      finally { this.refreshing = false; }
    });
  }

  async refreshOnce(cx) {
      let next = { status: "unavailable", state: null };
      try {
        const raw = await readTextFile(home() + "/.locus/state.json");
        if (raw !== null) {
          const parsed = JSON.parse(raw);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            next = parsed.schema_version === 1
              ? { status: "ok", state: parsed }
              : { status: "unsupported", state: null,
                  schemaVersion: parsed.schema_version };
          }
        }
      } catch (e) { /* unavailable stays */ }
      this.cache = next;
      try {
        const rawUi = await readTextFile(home() + "/.locus/ui.json");
        this.uiRaw = rawUi;
        const parsedUi = rawUi === null ? {} : JSON.parse(rawUi);
        this.ui = parsedUi && typeof parsedUi === "object" ? parsedUi : {};
      } catch (e) {
        this.ui = {};
        this.uiRaw = null;
      }
      if (this.wantApprovals) {
        try {
          const r = await exec("locus", ["approval", "list"],
            { timeout: 10000 });
          this.approvals = r.code === 0 ? parseApprovals(r.stdout) : null;
        } catch (e) {
          this.approvals = null;
        }
      }
      // Re-apply the persisted theme to the host once per session, so a
      // restart with ui.json=dracula also re-themes the terminal (the
      // layout default is Tokyo Night). Shared flag keeps 11 mod copies
      // from re-running it; app.theme is idempotent.
      const wanted = this.ui &&
        Object.prototype.hasOwnProperty.call(THEMES, this.ui.theme || "")
        ? this.ui.theme : null;
      if (wanted && shared("locus.theme.applied") !== wanted) {
        setShared("locus.theme.applied", wanted);
        run("app.theme", { name: "locus-" + wanted });
      }
      cx.notify();
  }

  // Persist a UI preference patch to ~/.locus/ui.json (CAS on the raw
  // snapshot we last read; one retry on a stale snapshot).
  saveUi(cx, patch) {
    const next = Object.assign({}, this.ui, patch);
    this.ui = next;
    cx.notify();
    cx.spawn(async (cx) => {
      const text = JSON.stringify(next, null, 2) + "\n";
      try {
        await writeTextFile(home() + "/.locus/ui.json", text, this.uiRaw);
        this.uiRaw = text;
      } catch (e) {
        try {
          const raw = await readTextFile(home() + "/.locus/ui.json");
          const cur = raw === null ? {} : JSON.parse(raw);
          const merged = Object.assign({}, cur, patch);
          const text2 = JSON.stringify(merged, null, 2) + "\n";
          await writeTextFile(home() + "/.locus/ui.json", text2, raw);
          this.ui = merged;
          this.uiRaw = text2;
        } catch (e2) {
          this.feedback = { ok: false, text: "could not save ui.json: " + e2 };
        }
      }
      cx.notify();
    });
  }

  // Run a locus CLI mutation; feedback shows the CLI's own first line.
  // Approval-gated commands are only ever invoked from explicit clicks
  // in the mods, with their exact arguments shown beforehand.
  locus(cx, args, doneText) {
    if (this.busy) {
      this.feedback = { ok: false,
        text: "aksi sebelumnya masih berjalan — tunggu selesai" };
      cx.notify();
      return;
    }
    this.busy = true;
    this.feedback = { ok: true, text: "running locus " + args.join(" ") + "…" };
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        const r = await exec("locus", args, { timeout: 60000 });
        const first = ((r.stdout || "") + (r.stderr || ""))
          .split("\n").map((s) => s.trim()).filter(Boolean)[0] || "";
        this.feedback = r.code === 0
          ? { ok: true, text: doneText || first || "done" }
          : { ok: false, text: first || ("locus exited " + r.code) };
      } catch (e) {
        this.feedback = {
          ok: false,
          text: "locus CLI unavailable on PATH (" + e + ")",
        };
      }
      this.busy = false;
      cx.notify();
      this.refresh(cx);
    });
  }
}

// `locus approval list` lines:
// req-<id> kind=<kind> agent=<id> cwd=<path> command=<rest of line>
export function parseApprovals(stdout) {
  const out = [];
  for (const line of String(stdout || "").split("\n")) {
    const text = line.trim();
    if (!text || text === "no pending approval requests") continue;
    const m = text.match(
      /^(req-\S+)\s+kind=(\S+)\s+agent=(\S+)\s+cwd=(.*?)\s+command=(.*)$/);
    // An unparsable line means a pending request we cannot show exactly;
    // report unavailable (null), never a false-empty list.
    if (!m) return null;
    out.push({ id: m[1], kind: m[2], agent: m[3], cwd: m[4],
               command: m[5] });
  }
  return out;
}

// Pending inbox items (not resolved/dismissed) from state, or null.
export function pendingInbox(state) {
  const inbox = state ? arr(state.inbox) : null;
  if (!inbox) return null;
  return inbox.filter((i) => i && typeof i === "object" &&
    i.status !== "resolved" && i.status !== "dismissed");
}
export function agentsOf(state) {
  return state ? arr(state.agents) : null;
}
export function selectedAgentId(state) {
  const fromShared = shared("locus.selected_agent");
  if (fromShared) return fromShared;
  return state && state.selected_agent_id ? state.selected_agent_id : null;
}
