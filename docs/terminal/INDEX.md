# Tangkapan terminal Locus

## UI native Herdr — `NATIVE SCREENSHOT` (2026-12-31, branch ui-native)

Screenshot **jendela herdr-app 0.1.21 sungguhan** (GPUI, Xvfb + lavapipe
software Vulkan di VM; bukan render transcript, bukan mock): layout
`locus` + 11 mods, tema Tokyo Night default, state di-seed lewat CLI
`locus` asli di HOME sandbox (3 task, 2 inbox, GitHub belum terhubung
sehingga PR/Issues jujur unavailable), view diganti dengan klik nyata
pada dropdown Workspace. Metode + bukti lengkap:
`docs/research/herdr-native-ui.md`.

- [Terminal 1920×1200](images/native-terminal-1920x1200.png) ·
  [1920×1080](images/native-terminal-1920x1080.png) ·
  [1366×768](images/native-terminal-1366x768.png)
- [Dropdown Workspace](images/native-dropdown-1920x1200.png) ·
  [Board](images/native-board-1920x1200.png) ·
  [Inbox](images/native-inbox-1920x1200.png) ·
  [PR](images/native-pr-1920x1200.png) ·
  [Issues](images/native-issues-1920x1200.png)
- [Kanban](images/native-kanban-1920x1200.png) ·
  [Summary](images/native-summary-1920x1200.png) ·
  [Summary 1366×768](images/native-summary-1366x768.png) ·
  [Settings](images/native-settings-1920x1200.png)
- [Tema Dracula](images/native-dracula-1920x1200.png) — dipilih dari
  Settings, tersimpan di `~/.locus/ui.json`, terminal host ikut berganti.

Label di bawah ini berlaku untuk galeri CLI lama: **REAL** = output
asli binary (PNG = render transcript), **MOCK STATE** = rekonstruksi
layout lama sebelum UI native ada. Keduanya bukan screenshot jendela;
yang native hanya seksi ini.


Galeri seluruh halaman terminal Locus: semua perintah/subcommand CLI beserta
output aslinya, layout Herdr + 8 mods, dan 8 workspace views dalam berbagai
keadaan. Dicapture 2026-12-31 15:37 WIB dari `locus` @ `80b300f` di HOME sandbox segar oleh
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

## 1. Bantuan & versi (help semua perintah)

### locus --help (bantuan utama) — `REAL`

![locus --help (bantuan utama)](images/01-help-top.png)

[transcript](transcripts/01-help-top.txt)

### locus version — `REAL`

![locus version](images/02-version.png)

[transcript](transcripts/02-version.txt)

### locus init --help — `REAL`

![locus init --help](images/help-init.png)

[transcript](transcripts/help-init.txt)

### locus doctor --help — `REAL`

![locus doctor --help](images/help-doctor.png)

[transcript](transcripts/help-doctor.txt)

### locus agents --help — `REAL`

![locus agents --help](images/help-agents.png)

[transcript](transcripts/help-agents.txt)

### locus status --help — `REAL`

![locus status --help](images/help-status.png)

[transcript](transcripts/help-status.txt)

### locus task --help — `REAL`

![locus task --help](images/help-task.png)

[transcript](transcripts/help-task.txt)

### locus verify --help — `REAL`

![locus verify --help](images/help-verify.png)

[transcript](transcripts/help-verify.txt)

### locus inbox --help — `REAL`

![locus inbox --help](images/help-inbox.png)

[transcript](transcripts/help-inbox.txt)

### locus memory --help — `REAL`

![locus memory --help](images/help-memory.png)

[transcript](transcripts/help-memory.txt)

### locus board --help — `REAL`

![locus board --help](images/help-board.png)

[transcript](transcripts/help-board.txt)

### locus kanban --help — `REAL`

![locus kanban --help](images/help-kanban.png)

[transcript](transcripts/help-kanban.txt)

### locus summary --help — `REAL`

![locus summary --help](images/help-summary.png)

[transcript](transcripts/help-summary.txt)

### locus github --help — `REAL`

![locus github --help](images/help-github.png)

[transcript](transcripts/help-github.txt)

### locus launch --help — `REAL`

![locus launch --help](images/help-launch.png)

[transcript](transcripts/help-launch.txt)

### locus mcp --help — `REAL`

![locus mcp --help](images/help-mcp.png)

[transcript](transcripts/help-mcp.txt)

### locus approval --help — `REAL`

![locus approval --help](images/help-approval.png)

[transcript](transcripts/help-approval.txt)

### locus message --help — `REAL`

![locus message --help](images/help-message.png)

[transcript](transcripts/help-message.txt)

### locus coordinate --help — `REAL`

![locus coordinate --help](images/help-coordinate.png)

[transcript](transcripts/help-coordinate.txt)

### locus state --help — `REAL`

![locus state --help](images/help-state.png)

[transcript](transcripts/help-state.txt)

### locus worktree --help — `REAL`

![locus worktree --help](images/help-worktree.png)

[transcript](transcripts/help-worktree.txt)

### locus version --help — `REAL`

![locus version --help](images/help-version.png)

[transcript](transcripts/help-version.txt)

### Subcommand tanpa argumen / tidak dikenal — `REAL`

![Subcommand tanpa argumen / tidak dikenal](images/help-subcommands.png)

[transcript](transcripts/help-subcommands.txt)

## 2. Sebelum init & init (HOME segar)

### status sebelum init — `REAL`

![status sebelum init](images/pre-status.png)

[transcript](transcripts/pre-status.txt)

### board/kanban/summary sebelum init — `REAL`

![board/kanban/summary sebelum init](images/pre-board.png)

[transcript](transcripts/pre-board.txt)

### agents sebelum init — `REAL`

![agents sebelum init](images/pre-agents.png)

[transcript](transcripts/pre-agents.txt)

### memory search sebelum init — `REAL`

![memory search sebelum init](images/pre-memory.png)

[transcript](transcripts/pre-memory.txt)

### doctor sebelum init — `REAL`

![doctor sebelum init](images/pre-doctor.png)

[transcript](transcripts/pre-doctor.txt)

### init di HOME segar — `REAL`

![init di HOME segar](images/init.png)

[transcript](transcripts/init.txt)

### init kedua (idempotent) — `REAL`

![init kedua (idempotent)](images/init-again.png)

[transcript](transcripts/init-again.txt)

## 3. Keadaan kosong (setelah init, belum ada data)

### doctor (probe engine/Herdr/gh nyata di mesin ini) — `REAL`

![doctor (probe engine/Herdr/gh nyata di mesin ini)](images/doctor.png)

[transcript](transcripts/doctor.txt)

### agents — semua dormant — `REAL`

![agents — semua dormant](images/agents-dormant.png)

[transcript](transcripts/agents-dormant.txt)

### status kosong — `REAL`

![status kosong](images/status-empty.png)

[transcript](transcripts/status-empty.txt)

### task list kosong — `REAL`

![task list kosong](images/task-list-empty.png)

[transcript](transcripts/task-list-empty.txt)

### inbox list kosong — `REAL`

![inbox list kosong](images/inbox-list-empty.png)

[transcript](transcripts/inbox-list-empty.txt)

### board kosong — `REAL`

![board kosong](images/board-empty.png)

[transcript](transcripts/board-empty.txt)

### kanban kosong — `REAL`

![kanban kosong](images/kanban-empty.png)

[transcript](transcripts/kanban-empty.txt)

### summary kosong — `REAL`

![summary kosong](images/summary-empty.png)

[transcript](transcripts/summary-empty.txt)

### approval list kosong — `REAL`

![approval list kosong](images/approval-list-empty.png)

[transcript](transcripts/approval-list-empty.txt)

### mcp list (belum dikonfigurasi) — `REAL`

![mcp list (belum dikonfigurasi)](images/mcp-list-unconfigured.png)

[transcript](transcripts/mcp-list-unconfigured.txt)

### worktree list kosong — `REAL`

![worktree list kosong](images/worktree-list-empty.png)

[transcript](transcripts/worktree-list-empty.txt)

## 4. Keadaan terisi (data dibuat lewat CLI asli)

### task add x3 (assignee, priority, depends) — `REAL`

![task add x3 (assignee, priority, depends)](images/task-add.png)

[transcript](transcripts/task-add.txt)

### task list terisi — `REAL`

![task list terisi](images/task-list.png)

[transcript](transcripts/task-list.txt)

### task start t-1 — `REAL`

![task start t-1](images/task-start.png)

[transcript](transcripts/task-start.txt)

### board terisi — `REAL`

![board terisi](images/board.png)

[transcript](transcripts/board.txt)

### kanban terisi — `REAL`

![kanban terisi](images/kanban.png)

[transcript](transcripts/kanban.txt)

### agents — sweet assigned, lain dormant — `REAL`

![agents — sweet assigned, lain dormant](images/agents-assigned.png)

[transcript](transcripts/agents-assigned.txt)

### status terisi — `REAL`

![status terisi](images/status-populated.png)

[transcript](transcripts/status-populated.txt)

### coordinate --dry-run — `REAL`

![coordinate --dry-run](images/coordinate-dry.png)

[transcript](transcripts/coordinate-dry.txt)

### inbox add (approval + decision) lalu list — `REAL`

![inbox add (approval + decision) lalu list](images/inbox-add.png)

[transcript](transcripts/inbox-add.txt)

### memory add + search — `REAL`

![memory add + search](images/memory-add-search.png)

[transcript](transcripts/memory-add-search.txt)

### memory export-core + consolidate — `REAL`

![memory export-core + consolidate](images/memory-export-consolidate.png)

[transcript](transcripts/memory-export-consolidate.txt)

### memory backup — `REAL`

![memory backup](images/memory-backup.png)

[transcript](transcripts/memory-backup.txt)

### message send + list — `REAL`

![message send + list](images/message-send-list.png)

[transcript](transcripts/message-send-list.txt)

### agents rename lalu roster — `REAL`

![agents rename lalu roster](images/agents-rename.png)

[transcript](transcripts/agents-rename.txt)

### github (gh nyata; hasil apa adanya di mesin ini) — `REAL`

![github (gh nyata; hasil apa adanya di mesin ini)](images/github.png)

[transcript](transcripts/github.txt)

### summary terisi — `REAL`

![summary terisi](images/summary-populated.png)

[transcript](transcripts/summary-populated.txt)

### state (tulis ulang state.json) — `REAL`

![state (tulis ulang state.json)](images/state.png)

[transcript](transcripts/state.txt)

### isi state.json (kontrak untuk mods Herdr) — `REAL`

![isi state.json (kontrak untuk mods Herdr)](images/state-json.png)

[transcript](transcripts/state-json.txt)

### inbox resolve i-2 lalu list — `REAL`

![inbox resolve i-2 lalu list](images/inbox-resolve.png)

[transcript](transcripts/inbox-resolve.txt)

## 5. GitHub, launch, verify, worktree

### worktree create + list + status — `REAL`

![worktree create + list + status](images/worktree-create-list.png)

[transcript](transcripts/worktree-create-list.txt)

### worktree merge tanpa --approve (ditolak) — `REAL`

![worktree merge tanpa --approve (ditolak)](images/worktree-merge-refusal.png)

[transcript](transcripts/worktree-merge-refusal.txt)

### worktree remove + list — `REAL`

![worktree remove + list](images/worktree-remove.png)

[transcript](transcripts/worktree-remove.txt)

### launch tanpa --approve (dry, tidak spawn apa pun) — `REAL`

![launch tanpa --approve (dry, tidak spawn apa pun)](images/launch-dry.png)

[transcript](transcripts/launch-dry.txt)

### launch --approve headless (engine chain apa adanya) — `REAL`

![launch --approve headless (engine chain apa adanya)](images/launch-approve-failure.png)

[transcript](transcripts/launch-approve-failure.txt)

### verify klaim saja (ditolak, QA-AG-11) — `REAL`

![verify klaim saja (ditolak, QA-AG-11)](images/verify-claim-only.png)

[transcript](transcripts/verify-claim-only.txt)

### verify --test-cmd tanpa --approve (tidak menjalankan apa pun) — `REAL`

![verify --test-cmd tanpa --approve (tidak menjalankan apa pun)](images/verify-no-approve.png)

[transcript](transcripts/verify-no-approve.txt)

### task done tanpa verdict PASS (ditolak) — `REAL`

![task done tanpa verdict PASS (ditolak)](images/task-done-refusal.png)

[transcript](transcripts/task-done-refusal.txt)

### verify PASS (bukti file + test-cmd dijalankan ulang) — `REAL`

![verify PASS (bukti file + test-cmd dijalankan ulang)](images/verify-pass.png)

[transcript](transcripts/verify-pass.txt)

### task list setelah verify PASS — `REAL`

![task list setelah verify PASS](images/task-list-after-verify.png)

[transcript](transcripts/task-list-after-verify.txt)

### coordinate (routing deterministik) — `REAL`

![coordinate (routing deterministik)](images/coordinate.png)

[transcript](transcripts/coordinate.txt)

### memory delete lalu restore dari backup — `REAL`

![memory delete lalu restore dari backup](images/memory-delete-restore.png)

[transcript](transcripts/memory-delete-restore.txt)

## 6. Keadaan error

### perintah tidak dikenal — `REAL`

![perintah tidak dikenal](images/err-unknown-command.png)

[transcript](transcripts/err-unknown-command.txt)

### task start id tidak ada — `REAL`

![task start id tidak ada](images/err-task-missing.png)

[transcript](transcripts/err-task-missing.txt)

### memory search tanpa namespace — `REAL`

![memory search tanpa namespace](images/err-memory-namespace.png)

[transcript](transcripts/err-memory-namespace.txt)

### launch agent tidak dikenal — `REAL`

![launch agent tidak dikenal](images/err-launch-agent.png)

[transcript](transcripts/err-launch-agent.txt)

### doctor dengan tasks/inbox korup — `REAL`

![doctor dengan tasks/inbox korup](images/err-doctor-broken.png)

[transcript](transcripts/err-doctor-broken.txt)

### board dengan tasks korup — `REAL`

![board dengan tasks korup](images/err-board-broken.png)

[transcript](transcripts/err-board-broken.txt)

## 7. Herdr — percobaan headless (apa adanya)

### herdr/herdr-app/hc check + shot (Xvfb tersedia?) — `REAL`

![herdr/herdr-app/hc check + shot (Xvfb tersedia?)](images/herdr-attempt.png)

[transcript](transcripts/herdr-attempt.txt)

## 8. Workspace views (MOCK dari state.json asli)

### Workspace view Terminal (terisi) — `MOCK`

![Workspace view Terminal (terisi)](images/view-terminal.png)

[transcript](transcripts/view-terminal.txt)

### Workspace view Board (terisi) — `MOCK`

![Workspace view Board (terisi)](images/view-board.png)

[transcript](transcripts/view-board.txt)

### Workspace view Inbox (terisi) — `MOCK`

![Workspace view Inbox (terisi)](images/view-inbox.png)

[transcript](transcripts/view-inbox.txt)

### Workspace view PR (terisi) — `MOCK`

![Workspace view PR (terisi)](images/view-pr.png)

[transcript](transcripts/view-pr.txt)

### Workspace view Issues (terisi) — `MOCK`

![Workspace view Issues (terisi)](images/view-issues.png)

[transcript](transcripts/view-issues.txt)

### Workspace view Kanban (terisi) — `MOCK`

![Workspace view Kanban (terisi)](images/view-kanban.png)

[transcript](transcripts/view-kanban.txt)

### Workspace view Summary (terisi) — `MOCK`

![Workspace view Summary (terisi)](images/view-summary.png)

[transcript](transcripts/view-summary.txt)

### Workspace view Settings (terisi) — `MOCK`

![Workspace view Settings (terisi)](images/view-settings.png)

[transcript](transcripts/view-settings.txt)

## 9. Keadaan workspace (MOCK)

### Board kosong (baru init) — `MOCK`

![Board kosong (baru init)](images/state-empty-board.png)

[transcript](transcripts/state-empty-board.txt)

### Inbox kosong / all clear — `MOCK`

![Inbox kosong / all clear](images/state-empty-inbox.png)

[transcript](transcripts/state-empty-inbox.txt)

### Semua agent dormant — `MOCK`

![Semua agent dormant](images/state-dormant.png)

[transcript](transcripts/state-dormant.txt)

### Approval pending di Inbox — `MOCK`

![Approval pending di Inbox](images/state-approval-pending.png)

[transcript](transcripts/state-approval-pending.txt)

### Worker working (status diedit di salinan state) — `MOCK`

![Worker working (status diedit di salinan state)](images/state-working.png)

[transcript](transcripts/state-working.txt)

### State STALE (>120 detik) — `MOCK`

![State STALE (>120 detik)](images/state-stale.png)

[transcript](transcripts/state-stale.txt)

### State unavailable (state.json tidak terbaca) — `MOCK`

![State unavailable (state.json tidak terbaca)](images/state-unavailable.png)

[transcript](transcripts/state-unavailable.txt)

### Summary keadaan akhir capture — `MOCK`

![Summary keadaan akhir capture](images/state-final-summary.png)

[transcript](transcripts/state-final-summary.txt)

## 10. Mods Herdr satu per satu (MOCK)

### Mod locus-topbar — `MOCK`

![Mod locus-topbar](images/mod-locus-topbar.png)

[transcript](transcripts/mod-locus-topbar.txt)

### Mod locus-agents — `MOCK`

![Mod locus-agents](images/mod-locus-agents.png)

[transcript](transcripts/mod-locus-agents.txt)

### Mod locus-inspector — `MOCK`

![Mod locus-inspector](images/mod-locus-inspector.png)

[transcript](transcripts/mod-locus-inspector.txt)

### Mod locus-statusbar — `MOCK`

![Mod locus-statusbar](images/mod-locus-statusbar.png)

[transcript](transcripts/mod-locus-statusbar.txt)

### Mod locus-board — `MOCK`

![Mod locus-board](images/mod-locus-board.png)

[transcript](transcripts/mod-locus-board.txt)

### Mod locus-inbox — `MOCK`

![Mod locus-inbox](images/mod-locus-inbox.png)

[transcript](transcripts/mod-locus-inbox.txt)

### Mod locus-kanban — `MOCK`

![Mod locus-kanban](images/mod-locus-kanban.png)

[transcript](transcripts/mod-locus-kanban.txt)

### Mod locus-summary — `MOCK`

![Mod locus-summary](images/mod-locus-summary.png)

[transcript](transcripts/mod-locus-summary.txt)

