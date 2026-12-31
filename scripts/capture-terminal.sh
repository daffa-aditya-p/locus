#!/usr/bin/env bash
# capture-terminal.sh — tangkap seluruh halaman terminal Locus ke docs/terminal/.
#
# Metode (jujur, tanpa metrik palsu):
#   REAL     : output asli binary `locus` di HOME sandbox segar (transcript .txt
#              adalah sumber kebenaran; PNG adalah render transcript itu).
#   RENDERED : PNG hasil render transcript REAL dengan PIL (bukan screenshot
#              jendela terminal sungguhan).
#   MOCK     : rekonstruksi layout Herdr dari herdr/app/layouts/locus.json +
#              label di herdr/app/mods/*/main.js, diisi data state.json asli
#              hasil capture ini. Bukan screenshot herdr-app (binary-nya tidak
#              ada di mesin ini; percobaan dicatat apa adanya).
#
# Pakai: scripts/capture-terminal.sh [LOCUS_BIN]
# Butuh: bash, python3 + PIL, git. Binary dibangun via cargo bila LOCUS_BIN kosong.
set -u
export PATH="$HOME/.cargo/bin:$PATH"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/docs/terminal"
IMG="$OUT/images"; TXT="$OUT/transcripts"
mkdir -p "$IMG" "$TXT"
rm -f "$IMG"/*.png "$TXT"/*.txt "$OUT/INDEX.md"

BIN="${1:-${LOCUS_BIN:-}}"
if [ -z "$BIN" ]; then
  (cd "$ROOT" && cargo build -p locus-cli) || { echo "cargo build gagal" >&2; exit 1; }
  BIN="$ROOT/target/debug/locus"
fi
[ -x "$BIN" ] || { echo "binary tidak ditemukan: $BIN" >&2; exit 1; }

SANDBOX="$(mktemp -d)"
trap 'rm -rf "$SANDBOX"' EXIT
export HOME="$SANDBOX/home"
export LOCUS_HOME="$HOME/.locus"
mkdir -p "$HOME" "$SANDBOX/bin" "$SANDBOX/proj"
ln -s "$BIN" "$SANDBOX/bin/locus"
export PATH="$SANDBOX/bin:$PATH"
# Jangan warisi kredensial/endpoint engine dari lingkungan pemanggil.
unset GH_TOKEN GITHUB_TOKEN LOCUS_EXTERNAL_API_ENDPOINT LOCUS_EXTERNAL_API_KEY_ENV LOCUS_EXTERNAL_API_MODEL || true

MANIFEST="$SANDBOX/manifest.tsv"; : > "$MANIFEST"
REV="$(cd "$ROOT" && git rev-parse --short HEAD 2>/dev/null || echo unknown)"
DATE="$(TZ=Asia/Jakarta date '+%Y-%m-%d %H:%M %Z')"

# cap <id> <seksi> <judul> <label> <perintah-shell>
cap() {
  local id="$1" section="$2" title="$3" label="$4" cmd="$5"
  local out code
  out="$(cd "$SANDBOX/proj" && timeout 60 bash -c "$cmd" 2>&1)"; code=$?
  out="${out//$SANDBOX/<sandbox>}"
  out="${out//$ROOT/<repo>}"
  {
    echo "# $title"
    echo "# label: $label"
    echo "# dicapture: $DATE dari locus @ $REV, HOME sandbox segar"
    echo
    echo "\$ $cmd"
    [ -n "$out" ] && echo "$out"
    echo "[exit $code]"
  } > "$TXT/$id.txt"
  printf '%s\t%s\t%s\t%s\n' "$id" "$section" "$title" "$label" >> "$MANIFEST"
  echo "cap $id (exit $code)"
}

S_HELP="1. Bantuan & versi (help semua perintah)"
cap 01-help-top "$S_HELP" "locus --help (bantuan utama)" REAL "locus --help"
cap 02-version "$S_HELP" "locus version" REAL "locus version; locus --version"
for c in init doctor agents status task verify inbox memory board kanban summary github launch mcp approval message coordinate state worktree version; do
  cap "help-$c" "$S_HELP" "locus $c --help" REAL "locus $c --help"
done
cap help-subcommands "$S_HELP" "Subcommand tanpa argumen / tidak dikenal" REAL \
  "locus task; echo ---; locus inbox bogus; echo ---; locus memory bogus; echo ---; locus mcp bogus; echo ---; locus approval bogus; echo ---; locus message bogus; echo ---; locus worktree bogus"

S_PRE="2. Sebelum init & init (HOME segar)"
cap pre-status "$S_PRE" "status sebelum init" REAL "locus status"
cap pre-board "$S_PRE" "board/kanban/summary sebelum init" REAL "locus board; locus kanban; locus summary"
cap pre-agents "$S_PRE" "agents sebelum init" REAL "locus agents"
cap pre-memory "$S_PRE" "memory search sebelum init" REAL "locus memory search parser --agent sweet"
cap pre-doctor "$S_PRE" "doctor sebelum init" REAL "locus doctor"
cap init "$S_PRE" "init di HOME segar" REAL "locus init"
cp "$LOCUS_HOME/state.json" "$SANDBOX/state-empty.json"
cap init-again "$S_PRE" "init kedua (idempotent)" REAL "locus init"

S_EMPTY="3. Keadaan kosong (setelah init, belum ada data)"
cap doctor "$S_EMPTY" "doctor (probe engine/Herdr/gh nyata di mesin ini)" REAL "locus doctor"
cap agents-dormant "$S_EMPTY" "agents — semua dormant" REAL "locus agents"
cap status-empty "$S_EMPTY" "status kosong" REAL "locus status; locus status --oneline"
cap task-list-empty "$S_EMPTY" "task list kosong" REAL "locus task list"
cap inbox-list-empty "$S_EMPTY" "inbox list kosong" REAL "locus inbox list"
cap board-empty "$S_EMPTY" "board kosong" REAL "locus board"
cap kanban-empty "$S_EMPTY" "kanban kosong" REAL "locus kanban"
cap summary-empty "$S_EMPTY" "summary kosong" REAL "locus summary"
cap approval-list-empty "$S_EMPTY" "approval list kosong" REAL "locus approval list"
cap mcp-list-unconfigured "$S_EMPTY" "mcp list (belum dikonfigurasi)" REAL "locus mcp list; locus mcp render --agent sweet --engine codex"
cap worktree-list-empty "$S_EMPTY" "worktree list kosong" REAL "locus worktree list"

S_POP="4. Keadaan terisi (data dibuat lewat CLI asli)"
cap task-add "$S_POP" "task add x3 (assignee, priority, depends)" REAL \
  "locus task add 'Perbaiki parser config' --assignee sweet --priority high; locus task add 'Riset embedding lokal' --assignee suro; locus task add 'Review hasil parser' --depends t-1"
cap task-list "$S_POP" "task list terisi" REAL "locus task list"
cap task-start "$S_POP" "task start t-1" REAL "locus task start t-1"
cap board "$S_POP" "board terisi" REAL "locus board"
cap kanban "$S_POP" "kanban terisi" REAL "locus kanban"
cap agents-assigned "$S_POP" "agents — sweet assigned, lain dormant" REAL "locus agents"
cap status-populated "$S_POP" "status terisi" REAL "locus status; locus status --oneline"
cap coordinate-dry "$S_POP" "coordinate --dry-run" REAL "locus coordinate --dry-run"
cap inbox-add "$S_POP" "inbox add (approval + decision) lalu list" REAL \
  "locus inbox add 'Setujui push branch docs' --kind approval --agent sweet --summary 'Menunggu persetujuan user'; locus inbox add 'Pilih engine default' --kind decision; locus inbox list"
cap memory-add-search "$S_POP" "memory add + search" REAL \
  "locus memory add --namespace agent:sweet --title 'Konvensi parser' --body 'Parser config menolak key tak dikenal.'; locus memory search parser --agent sweet"
cap memory-export-consolidate "$S_POP" "memory export-core + consolidate" REAL \
  "locus memory export-core sweet; locus memory consolidate --namespace agent:sweet"
cap memory-backup "$S_POP" "memory backup" REAL 'locus memory backup "$HOME/memory-backup.db"'
cap message-send-list "$S_POP" "message send + list" REAL \
  "locus message send --from coordinator --to sweet --task t-1 --body 'Mulai dari test parser dulu.'; locus message list --as sweet"
cap agents-rename "$S_POP" "agents rename lalu roster" REAL \
  "locus agents rename sweet 'Sweet (SE)'; locus agents"
cap github "$S_POP" "github (gh nyata; hasil apa adanya di mesin ini)" REAL "locus github --repo daffa-aditya-p/locus --limit 5"
cap summary-populated "$S_POP" "summary terisi" REAL "locus summary"
cap state "$S_POP" "state (tulis ulang state.json)" REAL "locus state"
cap state-json "$S_POP" "isi state.json (kontrak untuk mods Herdr)" REAL "cat \"\$LOCUS_HOME/state.json\""
cp "$LOCUS_HOME/state.json" "$SANDBOX/state-populated.json"
cap inbox-resolve "$S_POP" "inbox resolve i-2 lalu list" REAL "locus inbox resolve i-2; locus inbox list"
locus state >/dev/null 2>&1; cp "$LOCUS_HOME/state.json" "$SANDBOX/state-populated.json"

S_ACT="5. GitHub, launch, verify, worktree"
# Repo git bersih untuk worktree + verify.
(cd "$SANDBOX/proj" && git init -q && git config user.email capture@locus.local && git config user.name Capture \
  && echo "parser v1" > parser.txt && git add . && git commit -qm "parser v1")
cap worktree-create-list "$S_ACT" "worktree create + list + status" REAL \
  'locus worktree create --task t-2 --cwd "$HOME/../proj"; locus worktree list; locus worktree status --task t-2'
cap worktree-merge-refusal "$S_ACT" "worktree merge tanpa --approve (ditolak)" REAL "locus worktree merge --task t-2"
cap worktree-remove "$S_ACT" "worktree remove + list" REAL "locus worktree remove --task t-2; locus worktree list"
cap launch-dry "$S_ACT" "launch tanpa --approve (dry, tidak spawn apa pun)" REAL "locus launch --agent sweet --task t-1"
cap launch-approve-failure "$S_ACT" "launch --approve headless (engine chain apa adanya)" REAL \
  "locus launch --agent sweet --headless --prompt 'halo' --approve --timeout 20"
cap verify-claim-only "$S_ACT" "verify klaim saja (ditolak, QA-AG-11)" REAL "locus verify t-1 --claim 'parser selesai'"
cap verify-no-approve "$S_ACT" "verify --test-cmd tanpa --approve (tidak menjalankan apa pun)" REAL \
  "locus verify t-1 --claim 'parser selesai' --test-cmd 'true'"
cap task-done-refusal "$S_ACT" "task done tanpa verdict PASS (ditolak)" REAL "locus task done t-1 --summary 'parser selesai'"
echo "parser v2" >> "$SANDBOX/proj/parser.txt"
cap verify-pass "$S_ACT" "verify PASS (bukti file + test-cmd dijalankan ulang)" REAL \
  "locus verify t-1 --claim 'parser selesai' --files parser.txt --test-cmd 'grep -q v2 parser.txt' --approve"
cap task-list-after-verify "$S_ACT" "task list setelah verify PASS" REAL "locus task list; locus board"
cap coordinate "$S_ACT" "coordinate (routing deterministik)" REAL "locus coordinate; locus task list"
cap memory-delete-restore "$S_ACT" "memory delete lalu restore dari backup" REAL \
  'locus memory delete 1 --yes; locus memory search parser --agent sweet; locus memory restore "$HOME/memory-backup.db" --yes; locus memory search parser --agent sweet'
locus agents rename sweet >/dev/null 2>&1
locus state >/dev/null 2>&1; cp "$LOCUS_HOME/state.json" "$SANDBOX/state-final.json"

S_ERR="6. Keadaan error"
cap err-unknown-command "$S_ERR" "perintah tidak dikenal" REAL "locus bogus"
cap err-task-missing "$S_ERR" "task start id tidak ada" REAL "locus task start t-999"
cap err-memory-namespace "$S_ERR" "memory search tanpa namespace" REAL "locus memory search parser"
cap err-launch-agent "$S_ERR" "launch agent tidak dikenal" REAL "locus launch --agent bogus"
# Home rusak: tasks.toml korup.
mkdir -p "$SANDBOX/home-broken/.locus"
cp "$LOCUS_HOME/config.toml" "$SANDBOX/home-broken/.locus/" 2>/dev/null
cp "$LOCUS_HOME/memory.db" "$SANDBOX/home-broken/.locus/" 2>/dev/null
printf 'tasks = "corrupt"\n' > "$SANDBOX/home-broken/.locus/tasks.toml"
printf 'inbox = 42\n' > "$SANDBOX/home-broken/.locus/inbox.toml"
cap err-doctor-broken "$S_ERR" "doctor dengan tasks/inbox korup" REAL \
  'LOCUS_HOME="$HOME/../home-broken/.locus" locus doctor'
cap err-board-broken "$S_ERR" "board dengan tasks korup" REAL \
  'LOCUS_HOME="$HOME/../home-broken/.locus" locus board'

S_HERDR="7. Herdr — percobaan headless (apa adanya)"
cap herdr-attempt "$S_HERDR" "herdr/herdr-app/hc check + shot (Xvfb tersedia?)" REAL \
  "command -v herdr herdr-app hc xvfb-run; echo ---; herdr-app check; echo ---; xvfb-run -a herdr-app shot"

# --- Render PNG + mock workspace + INDEX.md ---------------------------------
SANDBOX="$SANDBOX" OUT="$OUT" MANIFEST="$MANIFEST" REV="$REV" DATE="$DATE" python3 - <<'PY'
import json, os, textwrap
from PIL import Image, ImageDraw, ImageFont

OUT, SB = os.environ["OUT"], os.environ["SANDBOX"]
IMG, TXT = f"{OUT}/images", f"{OUT}/transcripts"
REV, DATE = os.environ["REV"], os.environ["DATE"]
MONO = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
MONOB = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"
SANS = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
SANSB = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
BG, PANEL, FG, DIM, ACC, WARN, BAD, OK = "#101418", "#171d24", "#e6edf3", "#8b98a5", "#58a6ff", "#d29922", "#f85149", "#3fb950"

def font(path, size): return ImageFont.truetype(path, size)

def wrap_lines(text, cols):
    out = []
    for line in text.split("\n"):
        if len(line) <= cols: out.append(line)
        else: out.extend(textwrap.wrap(line, cols, subsequent_indent="    ") or [""])
    return out

def render_transcript(cid, title, label):
    text = open(f"{TXT}/{cid}.txt").read().rstrip("\n")
    lines = wrap_lines(text, 112)
    truncated = len(lines) > 64
    if truncated: lines = lines[:63] + ["[... terpotong di gambar; teks penuh di transcript]"]
    f, fb = font(MONO, 15), font(MONOB, 15)
    cw = f.getlength("M"); lh = 21
    W = int(cw * 114) + 32; H = lh * (len(lines) + 2) + 28
    im = Image.new("RGB", (W, H), BG); d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, 34], fill=PANEL)
    tag = "REAL OUTPUT · RENDERED TRANSCRIPT" if label == "REAL" else label
    d.text((14, 9), f"locus terminal — {title}", font=fb, fill=FG)
    d.text((W - 14 - d.textlength(tag, font=fb), 9), tag, font=fb, fill=ACC if label == "REAL" else WARN)
    y = 46
    for line in lines:
        color = FG
        if line.startswith("$ "): color = OK
        elif line.startswith("#"): color = DIM
        elif line.startswith("[exit 0]"): color = OK
        elif line.startswith("[exit"): color = BAD
        elif "unavailable" in line or "BROKEN" in line or "corrupt" in line: color = WARN
        d.text((16, y), line, font=f, fill=color); y += lh
    im.save(f"{IMG}/{cid}.png")

rows = [l.rstrip("\n").split("\t") for l in open(os.environ["MANIFEST"]) if l.strip()]
for cid, section, title, label in rows:
    render_transcript(cid, title, label)

# ---- Mock workspace Herdr ---------------------------------------------------
def load(name):
    try: return json.load(open(f"{SB}/{name}"))
    except Exception: return None
empty, populated, final = load("state-empty.json"), load("state-populated.json"), load("state-final.json")

def agents_of(st): return (st or {}).get("agents") or []
def tasks_of(st): return (st or {}).get("tasks") or []
def inbox_of(st): return (st or {}).get("inbox") or []

def status_word(a):
    s = a.get("status") or "unavailable"
    return "dormant" if s == "idle" else s

def center_lines(view, st):
    if st is None:
        return ["LOCUS state unavailable (~/.locus/state.json unreadable; no live data shown)", "",
                "Tidak ada angka yang ditampilkan — bukan nol, bukan kosong-sehat."]
    if view == "Terminal":
        lines = ["[tab aktif — tidak ada binding layout ke terminal Coordinator bernama]", ""]
        try: lines += open(f"{TXT}/status-populated.txt").read().split("\n")[4:]
        except Exception: pass
        return lines
    if view in ("Board", "Kanban"):
        cols = ["backlog", "todo", "in_progress", "blocked", "review", "done"] if view == "Board" \
            else ["todo", "in_progress", "blocked", "review", "done"]
        lines = [view, ""]
        for c in cols:
            items = [t for t in tasks_of(st) if t.get("state") == c]
            lines.append(f"== {c.upper()} ({len(items)}) ==")
            lines += [f"  {t.get('id')} [{t.get('priority','unavailable')}]"
                      + (f" @{t.get('assignee')}" if view == "Kanban" else "")
                      + f" {t.get('title')}" for t in items] or ["  - none"]
        gh = st.get("github") or {}
        lines += ["", f"GitHub: {gh.get('status', 'unavailable')} (snapshot cache; PR/issue list "
                      + ("unavailable" if not gh.get("prs") else "ada") + ")"]
        return lines
    if view == "Inbox":
        pend = [i for i in inbox_of(st) if i.get("status") == "pending"]
        lines = ["Inbox", "", f"pending decisions: {len(pend)}"]
        lines += [f"- [{i.get('kind')}] {i.get('id')} {i.get('title')}"
                  + (f" (from {i.get('agent_id')})" if i.get("agent_id") else "")
                  + (f" — {i.get('summary')}" if i.get("summary") else "") for i in pend]
        if not pend: lines += ["all clear", "no pending decisions in current state"]
        return lines
    if view == "Summary":
        u = st.get("usage") or {}
        lines = ["Summary", "",
                 f"agents in state: {len(agents_of(st))}",
                 f"tasks in state: {len(tasks_of(st))}",
                 f"inbox items in state: {len(inbox_of(st))}",
                 f"workers: {u.get('workers_active', 'unavailable')}/{u.get('workers_limit', 'unavailable')}",
                 "tokens: unavailable", "cost (USD): unavailable"]
        gh = st.get("github") or {}
        lines.append(f"GitHub: {gh.get('status', 'unavailable')}")
        return lines
    if view in ("PR", "Issues"):
        gh = st.get("github") or {}
        key = "prs" if view == "PR" else "issues"
        if not gh.get(key):
            return [view, "", f"GitHub unavailable (status: {gh.get('status', 'unavailable')})",
                    f"- {'PR' if view=='PR' else 'issue'} list unavailable",
                    "", "Topbar: placeholder muted, klik tidak melakukan apa-apa",
                    "(belum ada mod PR/Issues; data hanya dari cache `locus github`)."]
        return [view] + [f"- #{x.get('number')} {x.get('title')}" for x in gh[key]]
    if view == "Settings":
        return ["Settings", "", "Placeholder muted di topbar — belum ada mod Settings.",
                "Klik tidak melakukan apa-apa (tidak memalsukan panel).",
                "", "Konfigurasi nyata: ~/.locus/config.toml (edit manual)."]
    return [view]

def draw_panel(d, box, title, lines, accent=ACC):
    x0, y0, x1, y1 = box
    d.rectangle(box, fill=PANEL, outline="#2a333d")
    d.text((x0 + 12, y0 + 8), title, font=font(SANSB, 15), fill=accent)
    f = font(MONO, 13.5); y = y0 + 36
    cols = max(10, int((x1 - x0 - 24) / f.getlength("M")))
    for line in lines:
        for part in wrap_lines(line, cols):
            if y > y1 - 20: return
            color = WARN if ("unavailable" in part or "STALE" in part or "placeholder" in part.lower()) else FG
            if part.startswith("=="): color = ACC
            d.text((x0 + 12, y), part, font=f, fill=color); y += 19

VIEWS = ["Terminal", "Board", "Inbox", "PR", "Issues", "Kanban", "Summary", "Settings"]

def render_workspace(cid, view, st, note, stale=False):
    W, H = 1600, 1000
    im = Image.new("RGB", (W, H), BG); d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, 30], fill="#3a2d10")
    d.text((12, 7), "MOCK STATE — rekonstruksi layout Herdr (bukan screenshot herdr-app) · " + note,
           font=font(SANSB, 14), fill=WARN)
    # topbar 44px
    d.rectangle([0, 30, W, 74], fill=PANEL, outline="#2a333d")
    d.text((14, 42), "Workspace: locus ▾", font=font(SANSB, 16), fill=FG)
    x = 230
    for v in VIEWS:
        w = d.textlength(v, font=font(SANS, 15)) + 22
        if v == view: d.rectangle([x, 38, x + w, 66], fill="#1f3a5f")
        d.text((x + 11, 43), v, font=font(SANSB if v == view else SANS, 15),
               fill=FG if v == view else (DIM if v in ("PR", "Issues", "Settings") else FG))
        x += w + 6
    state_tag = "state: unavailable" if st is None else ("state: STALE" if stale else "state: fresh")
    d.text((W - 330, 43), f"Coordinator   {state_tag}", font=font(SANS, 15),
           fill=BAD if st is None else (WARN if stale else OK))
    top, bottom = 74, H - 28
    # agents sidebar 240
    alines = []
    if st is None: alines = ["roster unavailable (no state.json)"]
    else:
        for a in agents_of(st):
            alines += [f"{a.get('name') or a.get('id')}", f"  {status_word(a)}"
                       + (f" · {a.get('current_task_id')}" if a.get("current_task_id") else ""), ""]
        alines += ["Click an agent to show it", "in the inspector.", "", "Herdr terminals: unavailable"]
    draw_panel(d, [0, top, 240, bottom], "Agents", alines)
    # center
    clines = center_lines(view, st)
    if stale and st: clines = [f"STALE LOCUS state from {st.get('updated_at')} (not live)", ""] + clines
    draw_panel(d, [240, top, W - 280, bottom], view, clines)
    # inspector 280
    sel = next((a for a in agents_of(st) if a.get("id") == (st or {}).get("selected_agent_id")), None) \
        or (agents_of(st)[0] if agents_of(st) else None)
    if st is None or sel is None:
        ilines = ["agent: unavailable", "role: unavailable", "status: unavailable",
                  "engine: unavailable", "model: unavailable", "context: unavailable",
                  "memory: unavailable", "MCP: unavailable"]
    else:
        mem = sel.get("memory") or {}
        ilines = [f"agent: {sel.get('name')}", f"role: {sel.get('role') or 'unavailable'}",
                  f"status: {status_word(sel)}", f"engine: {sel.get('engine') or 'unavailable'}",
                  f"model: {sel.get('model') or 'unavailable'}", "context: unavailable",
                  f"memory: {mem.get('entries', 'unavailable')} entries", "MCP: unavailable"]
        if sel.get("current_task_title"): ilines += ["", f"task: {sel['current_task_title']}"]
    draw_panel(d, [W - 280, top, W, bottom], "Inspector", ilines)
    # statusbar 28
    d.rectangle([0, bottom, W, H], fill=PANEL, outline="#2a333d")
    u = (st or {}).get("usage") or {}
    working = sum(1 for a in agents_of(st) if a.get("status") == "working")
    sb = ("LOCUS state unavailable — no live data shown" if st is None else
          f"workers {u.get('workers_active','unavailable')}/{u.get('workers_limit','unavailable')}"
          f" · working {working} · tokens unavailable · cost unavailable"
          + (f" · STALE {st.get('updated_at')}" if stale else f" · updated {st.get('updated_at')}"))
    d.text((12, bottom + 6), sb, font=font(MONO, 13.5), fill=WARN if (st is None or stale) else DIM)
    im.save(f"{IMG}/{cid}.png")

mock_rows = []
def mock(cid, section, title, view, st, note, stale=False):
    render_workspace(cid, view, st, note, stale)
    with open(f"{TXT}/{cid}.txt", "w") as fh:
        fh.write(f"# {title}\n# label: MOCK STATE\n# dicapture: {DATE} dari locus @ {REV}\n\n"
                 f"Rekonstruksi layout herdr/app/layouts/locus.json (topbar 44px, agents 240px,\n"
                 f"center stack, inspector 280px, statusbar 28px) dengan label dari\n"
                 f"herdr/app/mods/*/main.js. Data: state.json asli hasil capture ini\n"
                 f"({note}). Ini BUKAN screenshot herdr-app: binary herdr/herdr-app/hc\n"
                 f"tidak ada di mesin capture (lihat herdr-attempt.txt), dan menurut\n"
                 f"herdr/README.md `herdr-app shot` belum terimplementasi di Linux.\n"
                 f"Angka yang tidak dilaporkan engine ditampilkan unavailable.\n")
    mock_rows.append([cid, section, title, "MOCK"])

S_VIEW = "8. Workspace views (MOCK dari state.json asli)"
for v in VIEWS:
    mock(f"view-{v.lower()}", S_VIEW, f"Workspace view {v} (terisi)", v, populated,
         "state setelah task/inbox/memory dibuat via CLI")
S_STATE = "9. Keadaan workspace (MOCK)"
mock("state-empty-board", S_STATE, "Board kosong (baru init)", "Board", empty, "state.json tepat setelah init")
mock("state-empty-inbox", S_STATE, "Inbox kosong / all clear", "Inbox", empty, "state.json tepat setelah init")
mock("state-dormant", S_STATE, "Semua agent dormant", "Terminal", empty, "state.json tepat setelah init")
mock("state-approval-pending", S_STATE, "Approval pending di Inbox", "Inbox", populated,
     "inbox i-1 kind=approval pending, dibuat via CLI")
working = json.loads(json.dumps(populated)) if populated else None
if working:
    for a in working["agents"]:
        if a["id"] == "sweet": a["status"] = "working"
mock("state-working", S_STATE, "Worker working (status diedit di salinan state)", "Board", working,
     "salinan state asli, status sweet diubah assigned->working khusus gambar ini")
mock("state-stale", S_STATE, "State STALE (>120 detik)", "Summary", populated,
     "state asli ditampilkan dengan label STALE seperti aturan mods", stale=True)
mock("state-unavailable", S_STATE, "State unavailable (state.json tidak terbaca)", "Board", None,
     "tanpa state.json; mods menampilkan unavailable, bukan nol")
mock("state-final-summary", S_STATE, "Summary keadaan akhir capture", "Summary", final,
     "state.json akhir setelah verify PASS + coordinate")

# Mods individual (panel yang sama, diperbesar)
S_MOD = "10. Mods Herdr satu per satu (MOCK)"
MODS = [("locus-topbar", "Terminal"), ("locus-agents", "Terminal"), ("locus-inspector", "Terminal"),
        ("locus-statusbar", "Terminal"), ("locus-board", "Board"), ("locus-inbox", "Inbox"),
        ("locus-kanban", "Kanban"), ("locus-summary", "Summary")]
for mod, view in MODS:
    cid = f"mod-{mod}"
    # Gambar panel tunggal: pakai render workspace lalu crop region mod.
    render_workspace(cid, view, populated, f"mod {mod} di layout penuh")
    im = Image.open(f"{IMG}/{cid}.png")
    box = {"locus-topbar": (0, 30, 1600, 74), "locus-agents": (0, 74, 240, 972),
           "locus-inspector": (1320, 74, 1600, 972), "locus-statusbar": (0, 972, 1600, 1000),
           }.get(mod, (240, 74, 1320, 972))
    crop = im.crop(box)
    scale = max(1, 1100 // max(1, crop.width))
    if scale > 1: crop = crop.resize((crop.width * scale, crop.height * scale), Image.NEAREST)
    banner = Image.new("RGB", (crop.width, crop.height + 30), BG)
    bd = ImageDraw.Draw(banner); bd.rectangle([0, 0, crop.width, 30], fill="#3a2d10")
    bd.text((10, 7), f"MOCK STATE — mod {mod} (crop rekonstruksi layout, bukan screenshot herdr-app)",
            font=font(SANSB, 14), fill=WARN)
    banner.paste(crop, (0, 30)); banner.save(f"{IMG}/{cid}.png")
    with open(f"{TXT}/{cid}.txt", "w") as fh:
        fh.write(f"# Mod {mod}\n# label: MOCK STATE\n# dicapture: {DATE} dari locus @ {REV}\n\n"
                 f"Crop panel {mod} dari rekonstruksi layout (lihat view-{view.lower()}.txt).\n"
                 f"Source mod: herdr/app/mods/{mod}/main.js + mod.json.\n"
                 f"Bukan screenshot herdr-app.\n")
    mock_rows.append([cid, S_MOD, f"Mod {mod}", "MOCK"])

# ---- INDEX.md ----------------------------------------------------------------
all_rows = rows + mock_rows
sections = []
for r in all_rows:
    if r[1] not in sections: sections.append(r[1])
with open(f"{OUT}/INDEX.md", "w") as fh:
    fh.write(f"""# Tangkapan terminal Locus

Galeri seluruh halaman terminal Locus: semua perintah/subcommand CLI beserta
output aslinya, layout Herdr + 8 mods, dan 8 workspace views dalam berbagai
keadaan. Dicapture {DATE} dari `locus` @ `{REV}` di HOME sandbox segar oleh
[`scripts/capture-terminal.sh`](../../scripts/capture-terminal.sh) — jalankan
ulang skrip itu untuk memperbarui galeri ini.

## Label kejujuran

- **REAL** — output asli binary `locus` (transcript `.txt` adalah sumber
  kebenaran, termasuk exit code). PNG-nya adalah **render transcript**
  (PIL + DejaVu Sans Mono), bukan screenshot jendela terminal.
- **MOCK STATE** — rekonstruksi layout `herdr/app/layouts/locus.json` dengan
  label dari `herdr/app/mods/*/main.js`, diisi data `state.json` asli hasil
  capture ini. Bukan screenshot herdr-app: binary `herdr`/`herdr-app`/`hc`
  tidak ada di mesin capture (percobaannya dicatat di
  [herdr-attempt](transcripts/herdr-attempt.txt)), dan `herdr-app shot`
  belum terimplementasi di Linux menurut `herdr/README.md`.
- Angka yang tidak dilaporkan engine (token, cost, model, context) selalu
  ditampilkan `unavailable` — tidak ada metrik palsu. Satu-satunya data yang
  diubah khusus gambar adalah status `working` pada
  [state-working](images/state-working.png), dan itu dinyatakan di gambarnya.
- Path sandbox diganti `<sandbox>` dan path repo `<repo>` di transcript.

## Batasan

- Tampilan visual mods di jendela Herdr sungguhan belum terverifikasi
  (headless); yang ditunjukkan di sini adalah struktur layout + teks label
  dari source mod, bukan piksel GPUI asli.
- `locus github` menunjukkan hasil nyata di mesin capture (gh belum login →
  unavailable); PR/Issues karena itu placeholder/unavailable, sesuai desain.
- `launch --approve` menunjukkan kegagalan nyata engine chain di mesin ini
  (agy tidak terpasang); tidak ada agent sungguhan yang di-spawn.
- Gambar transcript panjang dipotong di 64 baris; teks penuh selalu ada di
  transcript pasangannya.

""")
    for section in sections:
        fh.write(f"## {section}\n\n")
        for cid, sec, title, label in all_rows:
            if sec != section: continue
            fh.write(f"### {title} — `{label}`\n\n"
                     f"![{title}](images/{cid}.png)\n\n"
                     f"[transcript](transcripts/{cid}.txt)\n\n")
print(f"rendered {len(all_rows)} captures")
PY

echo "selesai: $(ls "$IMG" | wc -l) gambar, $(ls "$TXT" | wc -l) transcript -> $OUT/INDEX.md"
