# QA reliability + performance — 2026-12-31 (build VM, bukan laptop user)

Basis: `main` d214685, worktree `qa/relperf`, binary release dari worktree
ini (`cargo build --release -p locus-cli -j1`, 3m47s; build pertama gagal
cc OOM karena VM dipakai bersama). Host: Linux x86_64, 4 vCPU, RAM
tersedia ~0.6–1.1 GiB selama pengujian (angka absolut bisa lebih lambat
dari laptop; rasio scaling yang penting). Semua home terisolasi di
direktori scratch, data dummy, engine/gh/age di-mock kecuali disebut.
`/usr/bin/time` tidak ada: peak RSS/CPU via python3 `os.wait4` rusage
(`ru_maxrss` KiB Linux; termasuk descendant terbesar yang di-wait, jadi
angka `doctor` bisa mencerminkan child probe engine, sedangkan
`version`/`status` bersih). Ini angka proses CLI saja — bukan RSS app,
bukan Herdr, bukan engine.

Klasifikasi: VERIFIED = direproduksi di binary release ini;
MOCK-TESTED = engine/gh mock; PARTIAL = sebagian jalur/root cause belum
pasti; BLOCKED = tidak bisa diuji di VM ini; FAILED = perilaku salah
yang terverifikasi (bug di tabel).

## Ringkasan yang bagus (VERIFIED)

- SIGKILL/SIGTERM loop `task add` (40+40, home 300→5000 task) dan
  `memory add` 60 KB (30x): tidak ada file torn, `state.json` selalu
  JSON valid, perintah berikutnya pulih sendiri, tidak ada tmp
  tertinggal pada run itu. Catatan: kill kebanyakan mendarat sebelum
  fase tulis (load task besar lambat, lihat QA-PERF-01).
- flock d214685: holder mati/garbage di `.locus.lock`, waiter dibunuh,
  holder dilepas — perintah berikutnya jalan 4–13 ms, tidak wedge.
  20 `task add` paralel: 20/20 tersimpan, wall 88–122 ms.
  10 `init` paralel home sama: semua rc=0, doctor sesudahnya ok.
  `task add` saat `github` (mock gh sleep 1s) berjalan: task masuk
  list dan state.json, github rc=0.
- Corrupt config/tasks/inbox (garbage, wrong type, non-UTF8, direktori,
  unknown status, duplicate id, missing fields): rc=1, pesan menyebut
  file+baris/alasan, file tidak ditimpa, tidak ada panic.
- `state.json`/`github.json` corrupt: status/agents degradasi jujur
  ("no live state"), `locus state` regenerasi valid.
- `memory.db` garbage/truncate/direktori: doctor BROKEN rc=1, search/add
  rc=1, file tidak di-reset diam-diam.
- Backup plain round-trip; backup ke dest yang sudah ada ditolak;
  restore garbage/empty/truncate/SQLite-tanpa-`entries`/missing/dir/self
  ditolak dan entri saat ini utuh.
- Encrypted backup library (bukan CLI, QA-REL-11) dengan age v1.4.0
  nyata di `/tmp/agebin`: recipient round-trip ok, plaintext tidak bocor
  di ciphertext, identity salah dan ciphertext truncate gagal dengan
  data saat ini utuh (test `age_encrypted_backup_roundtrip_and_wrong_identity`).
- PATH kosong/bogus: doctor rc=0 semua unavailable, github rc=1
  unavailable + hint, launch rc=1 tanpa panic. gh nyata unauthenticated:
  rc=1 250 ms, status `unauthenticated`, cache `github.json` jujur
  (prs/issues null). Engine di `~/.local/bin/agy` tetap ketemu saat PATH
  kosong (fallback by design).
- Engine timeout headless (mock sleep 30 + grandchild): `--timeout 2`
  membunuh engine+grandchild, wall 2023 ms, rc=1.
- Disk full tmpfs 512K: memory add/backup rc=1 "database or disk is
  full", DB integrity tetap ok, sesudah filler dihapus task add pulih.
  RLIMIT_FSIZE memory add: rc=1, rollback, integrity ok.
- Soak 60 detik status+state: 6073 pasang, 0 error, peak RSS per bucket
  10 detik stabil 14932–15040 KiB, file tidak tumbuh. Lifecycle
  init x100 / status x1000 / state x200: FD harness 4→4, tidak ada
  proses locus tertinggal, ukuran file stabil.

## Bug reliability

| ID | Sev | Repro | Expected | Actual | Root cause (dugaan dari kode) |
|---|---|---|---|---|---|
| QA-REL-01 | HIGH | DB 10,9 MB; `RLIMIT_FSIZE=200000` (SIGXFSZ diabaikan) lalu `memory restore backup-10MB` ke home berisi marker | Restore gagal, DB lama utuh | rc=1 "database disk image is malformed", `memory.db` terpotong tepat 200000 byte, marker hilang, doctor BROKEN. FAILED | `restore_from` (locus-memory) `fs::copy` menimpa dest in-place (truncate saat open), bukan copy-ke-tmp+rename; kegagalan/kill di tengah copy menghancurkan DB lama. Kill sweep: fase verifikasi ~0,4–0,8 dtk, copy cepat sesudahnya |
| QA-REL-02 | HIGH | Mock engine (sleep 30 + grandchild sleep); `launch --headless` dan interaktif; SIGTERM lalu SIGKILL ke pid locus saja | Child engine mati bersama locus | Engine+grandchild tetap hidup (orphan) di ketiga mode; sama untuk child probe `doctor` dan `gh` saat locus di-SIGTERM. FAILED, MOCK-TESTED | Tidak ada signal handler; headless child di-`setsid` jadi sinyal terminal pun tidak sampai; interaktif `cmd.status()` tanpa cleanup. Timeout path sendiri benar (membunuh grup) |
| QA-REL-03 | MED | Backup 1 entri; tambah entri baru; `memory restore` backup lama | Peringatan/konfirmasi atau safety copy sebelum menimpa data lebih baru | rc=0 langsung, entri baru hilang (`search` no matches), tidak ada safety copy di home. FAILED | CLI restore tanpa flag konfirmasi, library tanpa pre-restore snapshot |
| QA-REL-04 | MED | SIGKILL saat `memory backup` DB 10,9 MB (delay 20–50 ms), atau backup saat tmpfs penuh / RLIMIT | Dest parsial dibersihkan, retry bisa | Dest 0 byte tertinggal; retry dest sama rc=1 "already exists" selamanya sampai manual hapus. FAILED | `VACUUM INTO` langsung ke dest final; error path tidak menghapus dest parsial |
| QA-REL-05 | MED | `locus doctor \| head -1` | Keluar diam-diam rc 0/141 | Panic "failed printing to stdout: Broken pipe", abort, pipestatus 134. FAILED | `println!` di seluruh CLI + `panic="abort"` profile release |
| QA-REL-06 | MED | Home chmod 555, jalan sebagai `nobody` | Perintah baca (`task list`, `memory search`, doctor) tetap jalan | `task list`/`memory search`/`state` rc=1 "open .locus.lock: Permission denied"; doctor rc=1 "memory.db BROKEN: attempt to write a readonly database"; status rc=0 tapi "memory: unavailable (no memory.db)" padahal DB ada dan sehat. FAILED | Lock tulis diambil untuk semua task/inbox/memory/state termasuk baca; `MemoryStore::open` selalu RW+WAL+init schema, tidak ada mode read-only; `memory_counts` menelan semua error jadi "no memory.db" |
| QA-REL-07 | MED | `tasks.toml` garbage + `state.json` garbage, lalu `doctor`; atau LOCUS_HOME berupa file biasa | Doctor rc=1 menyebut yang rusak; status gagal jelas | Doctor rc=0 (config+memory ok, state "unavailable", tasks tidak dicek sama sekali); home=file: status/agents/summary/board rc=0 menampilkan roster default + 0 task seolah home kosong valid. FAILED | Doctor hanya cek config+memory+probe+freshness state; loader memperlakukan path tak-terbaca/tidak-ada sama (defaults/kosong) tanpa validasi home adalah direktori |
| QA-REL-08 | MED | `config.toml` dikosongkan (0 byte); `memory.db` 0 byte; `tasks.toml` valid tapi tanpa `[[tasks]]` berisi kunci lain lalu `task add` | Peringatan data hilang/reset | Config kosong: doctor "ok (5 agents...)" roster default diam-diam. DB 0 byte: doctor ok 0 entri, file di-init ulang diam-diam. Kunci asing di tasks.toml hilang sesudah save berikutnya. FAILED | `Config::from_toml_str("")` = default penuh; SQLite memperlakukan file 0 byte sebagai DB baru; loader tasks mengabaikan kunci tak dikenal dan save menulis ulang hanya skema dikenal |
| QA-REL-09 | LOW | `state.json` berupa direktori; `task add` / `memory add` | Gagal total atau sukses total | rc=1 (rename state gagal) tapi task/entri sudah tersimpan — sukses parsial dilaporkan gagal; retry task sama kena duplicate. FAILED | Mutasi disimpan dulu, `write_state` sesudahnya; error state mengaburkan hasil mutasi |
| QA-REL-10 | LOW | RLIMIT/disk-full saat `task add` 2000 task; init di tmpfs 128K dua kali | Tmp dibersihkan | `tasks.tmp.<pid>` 50000/0 byte tertinggal, init gagal berulang menumpuk tmp; `atomic_write` juga tanpa fsync (durabilitas power-loss tidak dijamin — sudah didokumentasikan di test crash). FAILED (tmp), PARTIAL (power-loss tidak diuji) | Error path `fs::write` tmp tidak menghapus tmp (rename error menghapus); tidak ada sweep tmp basi |
| QA-REL-11 | LOW | Cari opsi encrypted backup di CLI: `memory --help`, `memory backup --help` | Bisa backup terenkripsi dari CLI (doctor menyebut age) | Hanya `backup <path>` plain; API recipient/identity hanya di library locus-memory, tidak terhubung ke CLI. FAILED (gap fitur) | CLI belum mengekspos `backup_encrypted_to_recipient`/`restore_encrypted_with_identity` |
| QA-REL-12 | LOW | `tasks.toml` symlink ke file lain; `state.json` symlink ke `/dev/full`; lalu mutasi | Ikuti symlink atau tolak jelas | Rename mengganti symlink jadi file biasa; target lama tidak terupdate (divergensi diam-diam). FAILED | `atomic_write` tmp+rename selalu mengganti path itu sendiri |

## Benchmark nyata (metode di atas; home kecil kecuali disebut)

| Ukuran | Angka |
|---|---|
| Binary release | 2.996.728 byte, stripped, thin LTO, dynamically linked glibc |
| `version` / `--help` median20 | 1,61 / 1,57 ms; peak RSS ~10.7 MiB; CPU ~2,8 ms |
| `status` / `status --oneline` | 3,61 / 1,92 ms; RSS ~10.7 MiB |
| `agents` / `task list` / `board` | 1,75 / 1,90 / 1,73 ms |
| `state` / `summary` / `memory search` | 3,84 / 3,24 / 3,73 ms |
| `doctor` PATH kosong | 3,72 ms median20, RSS ~10.8 MiB |
| `doctor` PATH nyata (probe codex) | 36,9 ms median10, CPU 30,8 ms, rusage RSS 24,6 MiB (termasuk child probe; bukan RSS locus saja, bukan app RSS) |
| `scripts/measure.sh` (baru) | version 2,5 ms / status 4,0 ms / doctor 36,2 ms median20, peak RSS 8,5/8,5/25,0 MiB |
| Spawn `task add` home kecil | median ~4,7 ms (x50) |
| `memory add` x50 | median 47,2 ms, 10 pertama 45,1 ms, 10 terakhir 137,6 ms (QA-PERF-03) |
| Search corpus 1k / 10k entri | "zebra" 5,14 → 15,90 ms; istilah absen 4,11 → 6,93 ms; RSS 11,4 → 14,9 MiB |
| DB growth | kosong 36.864 B; 1k entri 356.352 B; 10k entri 3.026.944 B; ~297 KB per 1k entri (body ~110 B) |
| `state.json` | 1.197 B (1 task) → 129.988 B (1k task) → 1.308.990 B (10k task); tasks.toml 142.908 → 1.456.912 B |
| Backup DB kecil / 10k | 33–38 ms / 65–112 ms |
| Lifecycle | init 5,16 ms/op (x100), status 3,39 ms/op (x1000), state 3,81 ms/op (x200) |
| Soak 60 dtk | 6073 pasang status+state, 0 error, RSS stabil (di atas) |

### Scaling task (file tasks.toml hasil generate, median 3 run)

| Task | status | task list | state | task add (1x) | status peak RSS |
|---|---|---|---|---|---|
| 100 | 5 ms | 4 ms | 5 ms | 8 ms | 10,9 MiB |
| 500 | 24 ms | 26 ms | 32 ms | 69 ms | 11,0 MiB |
| 1.000 | 80 ms | 83 ms | 83 ms | 231 ms | 11,2 MiB |
| 2.000 | 290 ms | 294 ms | 291 ms | 838 ms | 11,5 MiB |
| 5.000 | 1.785 ms | 1.812 ms | 1.794 ms | 5.301 ms | 20,1 MiB |
| 10.000 | 7.121 ms | 7.198 ms | 7.109 ms | 21.452 ms | 35,4 MiB |

`task add` sekuensial x1000 dari kosong: total 73,6 dtk, median 57,7 ms,
100 pertama 5,8 ms, 100 terakhir 182,8 ms.

## Bug performance

| ID | Sev | Repro | Expected | Actual | Root cause (dugaan) |
|---|---|---|---|---|---|
| QA-PERF-01 | HIGH | Tabel scaling di atas; 10k task `status`/`task add` | Mendekati linear; status <100 ms di 10k | Kuadratik: status 5 ms@100 → 7,1 dtk@10k (x89 per 10x data); task add 21,5 dtk@10k. FAILED | `load_tasks` memasukkan tiap task ke `TaskQueue::insert` yang scan linear (get + duplicate-check dengan normalisasi judul per perbandingan) = O(n²); `task add` membayar load itu ~3x (load, queue ulang, `write_state` load lagi). Semua perintah baca ikut membayar |
| QA-PERF-02 | MED | Mock agy/codex/opencode/gh sleep 30: `doctor`, `github`, `launch --headless --timeout 5` | Timeout total terbatas/paralel; `--timeout` mencakup probe | Doctor 30,1 dtk (3 engine x 2 probe x 5 dtk sekuensial), github 30,0 dtk (2 list x 15 dtk sekuensial), launch 15,0 dtk (probe 10 dtk di luar `--timeout 5` + run 5 dtk). FAILED, MOCK-TESTED | Probe/list dijalankan sekuensial tanpa budget total; timeout launch hanya untuk run, bukan probe |
| QA-PERF-03 | MED | `memory add` x50 berurutan home kecil | Sebanding task add (~5 ms) atau stabil | Median 47 ms, naik bertahap 45 → ~130 ms dalam 50 add (trial kedua mulai ~130 ms); backup DB kecil 33–38 ms. PARTIAL: root cause belum dibuktikan (dugaan fsync WAL per commit di filesystem VM + buka DB/schema-check/count berulang per perintah; perlu profil di laptop) | `synchronous=NORMAL` WAL tetap fsync per commit; tiap perintah membuka store + `init_schema` count entries vs FTS + `write_state` membuka lagi dan count per agent |
| QA-PERF-04 | LOW | `doctor` PATH nyata vs kosong | Doctor cepat | 36,9 ms vs 3,7 ms; probe `--version`+`--help` per engine tiap doctor tanpa cache. FAILED (kecil) | Probe selalu spawn; tidak ada cache kapabilitas |

Search memory, lifecycle, soak, spawn CLI, dan ukuran binary sehat untuk
skala personal; yang tidak sehat adalah scaling task dan timeout
sekuensial. Idle RSS/CPU Herdr+engine: BLOCKED (Herdr tidak terpasang di
VM; CLI tidak punya proses idle untuk diukur — jangan klaim target
30–100 MB/<1% dari angka CLI ini).

## BLOCKED / tidak teruji

- Herdr nyata, engine nyata (agy/opencode absen; codex hanya di-probe
  `--version/--help`, tidak di-launch), laptop target i5-13420H.
- Power-loss durability (butuh crash VM/filesystem; fsync absen dari kode).
- age passphrase mode library (prompt terminal interaktif; recipient/
  identity terverifikasi nyata). Encrypted backup lewat CLI: tidak ada
  permukaannya (QA-REL-11).
- Windows/macOS lock path dan RSS satuan macOS di measure.sh (kode
  disiapkan, tidak dijalankan di sini).
- Disk-full di filesystem nyata user (diuji tmpfs kecil + RLIMIT_FSIZE,
  keduanya VERIFIED sebagai proksi ENOSPC/EFBIG).

## Perubahan scope QA ini

- `scripts/measure.sh`: home terisolasi sementara (sebelumnya
  `locus status` menyentuh home asli user), median20 version/status/
  doctor, peak RSS+CPU via wait4, label jujur soal probe doctor dan
  bukan-app-RSS (sebelumnya sampling /proc yang praktis tidak pernah
  dapat sampel dari proses sependek ini).
- `crates/locus-cli/tests/qa_reliability.rs`: 8 test (corrupt
  config/tasks/state/db, restore invalid, home-file/config-dir, PATH
  kosong, lock basi+waiter dibunuh, age round-trip nyata bila age ada).
  `cargo test -p locus-cli`: semua hijau (unit + hardening_crash 4 +
  qa_reliability 8), age dari `/tmp/agebin` di PATH saat run ini.
- Laporan ini. Source produk tidak diubah; bug di atas untuk fixer.
