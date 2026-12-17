# Implementation Plan: `loneCP`

Control Panel server Linux (**Ubuntu 20.04/22.04/24.04 & Debian 11/12 — Native Host**) yang super ringan, cepat, aman, bebas biaya langganan, dan bebas fitur ganda yang memicu konflik.

---

## 1. Pilar Desain Utama

| Pilar | Prinsip Implementasi |
| :--- | :--- |
| **Performa** | Single binary **Rust** (`axum` + `tokio` + `rustls`, RAM idle ~8–15 MB) + frontend **Svelte 5** ter-compile & ter-embed (`rust-embed`). Tanpa Virtual DOM, tanpa runtime Python/Node wajib, tanpa font/CDN eksternal berat, dan database internal **Bundled SQLite** (`rusqlite` + WAL mode). |
| **Keamanan** | Akses awal via IP langsung terenkripsi **HTTPS (Self-Signed ECDSA TLS via `rustls`)**, zero `sh -c` dengan input user, proteksi WebSocket (`Origin` + one-time ticket), enkripsi secret **AES-256-GCM**, Argon2id + rate limit + TOTP 2FA, deteksi port SSH aktif sebelum UFW, dan validasi `nginx -t` sebelum reload. |
| **Kemudahan** | Instalasi satu perintah (`install.sh`), akses awal langsung lewat IP server, integrasi **GitHub Smart Deployer** (pilih versi/branch/tag, multi-folder API & Frontend, `.env` manager), dan tombol **Bind Domain + Auto SSL** di Panel Settings. |
| **Kenyamanan** | UI ultra-ringan & responsif berbasis **`shadcn-svelte` + Tailwind CSS** (purged CSS, inline SVG icons, lazy-loaded Terminal/Editor), live metrics real-time, **1 pusat Log Viewer bertimestamp**, serta isolasi proses & atomic deploy/self-update tanpa mengganggu aplikasi produksi. |

---

## 2. Aturan Anti-Duplikasi (Single Source of Truth)

Agar tidak ada dua fitur yang saling menimpa konfigurasi atau memicu error, setiap domain tanggung jawab hanya memiliki **1 pemilik tunggal**:

1. **Web Server Tunggal → `internal/nginx`**
   * Hanya menggunakan **Nginx** (tidak mencampur Apache/Caddy).
   * Baik pembuatan domain manual di *Domain Manager*, pemasangan domain dari *GitHub App*, maupun *Bind Domain Panel* di *Settings*, semuanya memanggil generator & validator `internal/nginx` yang sama.
2. **Process Manager Tunggal → `internal/pm2`**
   * Node.js di-install di path sistem global (`/usr/bin` / `/usr/local/bin`) agar selalu terbaca oleh `systemd` (menghindari masalah `PATH` NVM).
   * Aplikasi backend/SSR yang dideploy dari *GitHub Deployer* otomatis didaftarkan dan dikontrol lewat `internal/pm2`. Tidak ada process runner terpisah di luar PM2.
3. **Antrean Installer Tunggal → `internal/installer`**
   * Seluruh instalasi paket OS (`Nginx`, `Certbot`, `Node.js`, `PM2`, `PHP-FPM`, `MariaDB`, `PostgreSQL`, `Redis`) berjalan melalui **1 antrean berurutan** (*sequential queue*) agar tidak pernah bentrok `dpkg/apt lock`.
4. **Log Engine Tunggal → `internal/logs`**
   * Satu engine terpadu untuk membaca, memformat timestamp, melakukan *tailing* via WebSocket, dan mengatur rotasi log (`logrotate` & `pm2-logrotate`) untuk semua sumber: Deploy, PM2 (`stdout`/`stderr`), Nginx (`access`/`error`), Installer, `journalctl`, dan Audit Panel.
5. **Satu Komponen Editor & Terminal di Frontend**
   * `CodeMirror 6` dipakai ulang untuk File Manager, `.env` Raw Editor, dan Nginx Raw Config.
   * `xterm.js` + `internal/terminal` menjadi satu-satunya engine Terminal; halaman lain (seperti File Manager atau GitHub Apps) cukup melempar parameter folder (`cwd`) tanpa membuat terminal terpisah.
6. **File Manager Tunggal Terintegrasi Project → `internal/files`**
   * Satu engine File Manager yang membaca daftar folder project langsung dari `github_apps`, `domains`, dan `pm2` sebagai shortcut (*Project Quick-Jump*), bukan membuat file browser terpisah di tiap menu.

---

## 3. Stack Teknologi

* **Target OS:** Ubuntu (20.04, 22.04, 24.04) & Debian (11, 12) — Native Host via `systemd` & `apt`.
* **Backend & Agent:** **Rust** (`2024` / `1.85+`)
  * HTTP, TLS & WebSocket: `axum` + `tokio` + `axum-server` (`rustls` + `rcgen` self-signed cert)
  * Database Internal: `rusqlite` (`bundled`, WAL mode, tanpa dependency `libsqlite3` OS)
  * System Metrics: `sysinfo` (membaca `/proc` langsung tanpa spawn proses)
  * Web Terminal PTY: `portable-pty` (Unix PTY dengan cleanup anti-zombie)
  * Keamanan & Kripto: `argon2`, `aes-gcm`, `hmac` + `sha2`, `totp-rs`
* **Frontend UI:** Svelte 5 + TypeScript + Vite + Tailwind CSS (Static Build, Zero External CDN)
  * UI Components: `shadcn-svelte` design tokens (`lonecp_design_system.md`) + inline SVG icons
  * Charts & Visuals: Pure lightweight SVG sparkline/area charts (tanpa Chart.js/ECharts)
  * Terminal & Editor: `@xterm/xterm` (`@xterm/addon-fit`) & editor kode **lazy-loaded** hanya saat halaman dibuka
* **Packaging:** `rust-embed` (`dist/`) → menghasilkan **1 file binary `lonecp`** (~8–12 MB stripped, `lto = true`).

---

## 4. Model Akses Panel (IP-First → Optional Domain Binding)

1. **Saat Instalasi Pertama (IP Mode — Default):**
   * `lonecp` langsung berjalan di port panel (default misal `:8443`) pada semua interface (`0.0.0.0`) menggunakan **Auto-Generated Self-Signed TLS Certificate** yang disimpan di `/etc/lonecp/certs/`.
   * User langsung bisa mengakses `https://<SERVER_IP>:8443` dari browser tanpa harus membeli atau mengarahkan domain terlebih dahulu.
2. **Saat Siap Pakai Domain (Di Menu `Panel Settings`):**
   * User memasukkan subdomain panel (misal `cp.domainku.com`).
   * Panel memanggil `internal/nginx` + `Certbot` untuk membuat reverse proxy HTTPS (Let's Encrypt) + WebSocket upgrade menuju internal loopback `127.0.0.1:8443`.
   * Tersedia toggle **"Hanya Izinkan Akses via Domain (Tutup Port Panel Publik)"** yang otomatis me-rebind `lonecp` ke `127.0.0.1` dan menutup port `:8443` di UFW setelah domain terverifikasi aktif.

---

## 5. Struktur Direktori Project

```text
loneCP/
├── Cargo.toml                      # Rust crate config (LTO, strip, opt-level = "z")
├── src/
│   ├── main.rs                     # CLI entrypoint (serve, reset-password, self-update, version)
│   ├── config.rs                   # Load config, master.key (AES), ECDSA self-signed TLS generator
│   ├── error.rs                    # Unified API error type & safe error sanitization
│   ├── store/                      # SQLite (WAL) init, migrations, startup job recovery, queries
│   ├── auth/                       # Argon2id, HMAC HttpOnly cookie, IP rate limit, TOTP 2FA, WS ticket
│   ├── sysmon/                     # sysinfo metrics, systemd service status, Swap manager
│   ├── installer/                  # Sequential apt/runtime installer queue (Nginx, Node, PM2, PHP, DB)
│   ├── files/                      # Safe file CRUD, symlink/Zip Slip guard, upload/download, chmod/chown
│   ├── nginx/                      # Vhost templates, atomic write + nginx -t rollback, Certbot SSL
│   ├── pm2/                        # PM2 JSON parser, lifecycle control, port checker, log streamer
│   ├── github/                     # Git ls-remote/API inspector, nice/ionice atomic symlink deploy, .env crypto
│   ├── database/                   # MariaDB/MySQL (unix_socket & TCP), PostgreSQL, Redis, dump/restore
│   ├── firewall/                   # UFW manager (auto-detect SSH port safeguard) & Cron manager
│   ├── terminal/                   # WebSocket PTY handler dengan Origin & ticket validation
│   ├── logs/                       # Unified log tailer (timestamped) & audit trail + secret redaction
│   └── api/                        # Axum router, security headers, WebSocket hubs, rust-embed frontend
├── web/                            # Svelte 5 + TypeScript + Vite + Tailwind (ultra-lightweight build)
│   ├── src/
│   │   ├── lib/
│   │   │   ├── api/                # Fetch wrapper, error handling, WebSocket client
│   │   │   ├── components/
│   │   │   │   ├── ui/             # Komponen shadcn-svelte ringan
│   │   │   │   ├── Icon.svelte     # Inline SVG icons (~3 KB, zero external icon font)
│   │   │   │   ├── SparkChart.svelte # Pure SVG real-time chart (~1 KB)
│   │   │   │   ├── CodeEditor.svelte # Lazy-loaded line-numbered code/.env editor
│   │   │   │   └── LogViewer.svelte
│   │   │   └── stores/             # Auth, theme & realtime metrics state (Svelte 5 runes)
│   │   ├── routes/                 # 12 Screen sesuai design Stitch + responsive drawer
│   │   └── App.svelte
│   └── package.json
├── scripts/
│   ├── install.sh                  # Installer otomatis Ubuntu/Debian + systemd unit + logrotate
│   └── lonecp.service              # Systemd unit terisolasi (terpisah dari PM2/Nginx user)
└── design/                         # Referensi desain Stitch & lonecp_design_system.md
```

---

## 6. Skema Database SQLite (`lonecp.db`)

| Tabel | Kolom Utama & Fungsi |
| :--- | :--- |
| `users` | `id`, `username`, `password_hash`, `totp_secret_enc`, `totp_enabled`, `token_version`, `created_at` |
| `settings` | `key`, `value` (port panel, access_mode [`ip`/`domain`], panel_domain, timezone, release_retention_count, swap_alert_mb) |
| `github_apps` | `id`, `name`, `repo_url`, `auth_type` (`public`/`pat`/`ssh`), `secret_enc`, `branch`, `target_ref`, `current_commit`, `current_tag`, `base_path`, `updated_at` |
| `app_services` | `id`, `app_id`, `name` (mis. `api`, `frontend`), `root_dir`, `service_type` (`pm2`/`static`), `install_cmd`, `build_cmd`, `start_cmd`, `output_dir`, `port`, `pm2_name`, `env_enc` |
| `deployments` | `id`, `app_id`, `ref_name`, `commit_hash`, `status` (`running`/`success`/`failed`/`interrupted`), `duration_ms`, `log_path`, `started_at`, `finished_at` |
| `domains` | `id`, `domain`, `mode` (`proxy`/`static`/`php`/`hybrid`), `upstream_port`, `root_path`, `php_version`, `app_service_id` (opsional), `ssl_enabled`, `force_https`, `ssl_expires_at` |
| `installer_jobs` | `id`, `package_name`, `action` (`install`/`uninstall`), `status`, `log_path`, `started_at`, `finished_at` |
| `audit_logs` | `id`, `timestamp`, `username`, `ip_address`, `action`, `target`, `status`, `detail` |

---

## 7. Standar Keamanan & Stabilitas Sistem (Wajib di Setiap Modul)

1. **Keamanan Eksekusi & Input:**
   * **Zero `sh -c` dengan input user:** Semua command sistem memakai `exec.CommandContext(ctx, bin, args...)` dan validasi allowlist regex (domain, nama database, nama PM2, git ref).
   * **Git Safety:** Selalu set env `GIT_TERMINAL_PROMPT=0` agar deploy tidak pernah hang menunggu password interaktif, serta blokir flag berbahaya pada git ref.
   * **Process Group Termination:** Set `SysProcAttr{Setpgid: true}` pada child process build/install agar pembatalan/timeout langsung mematikan seluruh *process tree* (tidak meninggalkan zombie process).
   * **File & Archive Guard:** Validasi `filepath.EvalSymlinks` dan proteksi *Zip Slip* saat ekstrak arsip.
2. **Keamanan Web & Auth:**
   * Password di-hash dengan **Argon2id**.
   * Session cookie `HttpOnly`, `Secure`, `SameSite=Strict` + `token_version` untuk fitur *Revoke All Sessions*.
   * Login rate limiter per IP + lockout sementara; dukungan opsional **2FA (TOTP)** di *Panel Settings*.
   * WebSocket `/ws/*` memvalidasi `Origin` header dan *short-lived one-time ticket*.
   * Rahasia (`.env`, GitHub PAT/SSH key, TOTP secret) dienkripsi **AES-256-GCM** dengan `/etc/lonecp/master.key` (`0600`).
3. **Stabilitas Produksi & Anti-Error:**
   * **Atomic Symlink Deploy:** Build dilakukan di `<base_path>/releases/<timestamp>/`; hanya jika install & build sukses 100%, symlink `<base_path>/current` dipindahkan dan `pm2 reload` dijalankan. Website live tidak pernah blank saat build berjalan.
   * **Release Retention:** Otomatis hapus folder release lama (menyimpan maksimal 3–5 versi terakhir untuk rollback cepat) agar disk tidak penuh.
   * **Log Rotation:** Otomatis pasang config `logrotate` untuk Nginx & `loneCP`, serta aktifkan `pm2-logrotate`.
   * **Startup Recovery:** Saat `lonecp` start/reboot, seluruh record di `deployments` atau `installer_jobs` yang tertinggal pada status `"running"` otomatis diubah menjadi `"interrupted"`.
   * **Port Conflict Checker:** Cek socket aktif (`ss` / `net.Listen` probe) + daftar port terdaftar sebelum membuat service PM2 atau domain baru.
   * **SSH Lockout Safeguard:** Deteksi port SSH aktif dari `/etc/ssh/sshd_config` dan socket aktif sebelum mengaktifkan UFW; cegah penghapusan rule port SSH dan port panel aktif.
   * **OOM Prevention:** Cek ketersediaan RAM + Swap sebelum build berat; sediakan **1-Click Swapfile Manager** di Dashboard/Settings untuk VPS RAM 1–2 GB.

---

## 8. Daftar Halaman UI (`web/`) — Ringkas & Terstruktur

Menu navigasi utama dibuat fokus tanpa menu ganda:

1. **Dashboard:** Grafik real-time CPU, RAM, Swap (plus tombol atur Swap), Disk, Network, Info OS, serta status cepat service utama (`nginx`, `pm2`, `mariadb`/`postgresql`, `redis`, `ufw`).
2. **GitHub Apps (Deploy & Versions):**
   * Tambah repo (URL + Public / PAT / SSH Deploy Key).
   * Inspector versi: cek Branch, Tags/Releases, Commit terbaru + badge *"Update Available"*.
   * **1-Click Update** ke terbaru atau **Switch/Rollback Versi** ke tag/commit lain.
   * Konfigurasi Sub-Service dalam 1 repo (mis. `./api` → PM2 + port, `./frontend` → Static `dist/`).
   * **`.env` Manager** per service (Form Key-Value dengan masking & Raw Editor).
   * Live Deploy Logs bertimestamp + riwayat deploy + tombol cepat *Attach Domain*.
3. **PM2 Manager:** Tabel semua proses PM2 (status, CPU, RAM, uptime, restart, mode, port), kontrol penuh (Start/Stop/Restart/Reload/Delete/Flush/Save), form tambah proses manual, dan **Live Log Viewer (`stdout` vs `stderr`) bertimestamp**.
4. **Domains & SSL:** Manajemen Domain/Subdomain (Reverse Proxy + WebSocket, Static/SPA, PHP-FPM, Hybrid `/api`), safe config editor (`nginx -t`), 1-click **Auto SSL (Certbot)** + Force HTTPS + status expired, serta Nginx Access/Error Logs per domain.
5. **Databases:** Manajemen MariaDB/MySQL (support `unix_socket` Ubuntu/Debian), PostgreSQL, dan Redis — CRUD database/user/privileges, **1-click Backup (`.sql.gz`) & Restore**.
6. **File Manager:**
   * **Project Folder Quick-Jump:** Panel/dropdown daftar project yang sudah ada (otomatis diambil dari `github_apps` termasuk folder `current/` & `releases/`, root folder `domains`, serta working directory `pm2`) sehingga bisa langsung cek folder per project dalam 1 klik.
   * **Manajemen File Lengkap:** Navigasi breadcrumb, search file/folder, create file/folder, upload (drag & drop / multi-file), download (file tunggal atau folder sebagai `.zip`), rename, copy/move, delete, compress & extract (`.zip`, `.tar.gz`), serta edit `chmod`/`chown`.
   * **Code & Config Editor:** Edit langsung di browser via `CodeMirror 6` (syntax highlighting untuk `.env`, `.js`, `.ts`, `.json`, `.php`, `.conf`, `.yaml`).
   * **Integrasi Cepat:** Tombol *"Open in Terminal"* pada folder aktif atau folder project untuk langsung membuka Web Terminal di direktori tersebut.
7. **Software Store (Installer):** Install/Uninstall terantre untuk Nginx, Certbot, Node.js (pilih versi), PM2, PHP-FPM (multi-versi), MariaDB, PostgreSQL, Redis + live log instalasi.
8. **Firewall & Cron:** Rules UFW (dengan proteksi SSH & port panel) + manajemen jadwal Cron.
9. **Web Terminal:**
   * **Full Interactive PTY Shell (`bash`):** Berbasis `xterm.js` + `creack/pty`, mendukung warna ANSI penuh serta CLI interaktif (`htop`, `nano`, `vim`, `git`, `pm2`, `tail`).
   * **Multi-Tab & Project `cwd`:** Bisa membuka beberapa tab terminal sekaligus dan mendukung parameter `?cwd=<project_path>` dari File Manager / GitHub Apps.
   * **UX & Keamanan:** Auto-resize (`fit`), copy/paste, idle session timeout, cleanup otomatis proses PTY saat tab ditutup (anti-zombie shell), validasi `Origin` + one-time ticket, serta pencatatan pembukaan sesi di Audit Log.
10. **Centralized Logs:** Halaman terpadu untuk Audit Log, System (`journalctl`), Nginx, PM2, dan Deploy Logs (semua bertimestamp, searchable, downloadable).
11. **Panel Settings:**
    * Pengaturan Akses Panel: **IP Mode** vs **Bind Domain + Auto SSL** + toggle tutup port IP publik.
    * Ubah Port Panel, Ganti Password Admin, Setup **2FA (TOTP)**, Revoke All Sessions.
    * Pengaturan Retensi Release/Backup & Export/Backup Konfigurasi `loneCP` terenkripsi.

---

## 9. Roadmap Pengerjaan (5 Fase Terukur)

### Fase 1: Pondasi Core, Auth, System Monitor & Web Terminal
* Inisialisasi repo Go + Svelte 5 + Vite + Tailwind CSS + `shadcn-svelte` + `Makefile` dev/prod build.
* Setup SQLite (`modernc.org/sqlite`), `master.key` AES-256-GCM, Self-Signed TLS untuk akses IP awal, Auth (Argon2id, HttpOnly cookie, rate limit), dan Startup Recovery.
* Implementasi `sysmon` (`gopsutil` + `systemd` status + Swap check) + Dashboard real-time via WebSocket.
* Implementasi Web Terminal (`creack/pty` + `xterm.js` + `xterm-addon-fit`) dengan dukungan multi-tab, initial working directory (`cwd`), idle timeout, clean PTY shutdown, validasi `Origin` & ticket, serta pencatatan Audit Log.
* *Target Verifikasi:* Binary tunggal bisa dijalankan di Ubuntu/Debian, diakses via `https://<IP>:8443`, login aman, metrik live jalan, dan terminal interaktif multi-tab berfungsi tanpa zombie process.

### Fase 2: File Manager, Firewall/Cron & Native Software Installer
* Implementasi `internal/files` (sanitasi path, symlink & Zip Slip guard, search, upload/download, archive `.zip`/`.tar.gz`, `chmod`/`chown`, `CodeMirror 6`).
* Integrasi **Project Folder Quick-Jump** di File Manager (membaca path project dari `github_apps`, `domains`, dan `pm2`) + tombol shortcut *"Open in Terminal"* pada folder aktif.
* Implementasi `internal/firewall` (UFW + auto-detect SSH port + Cron `/etc/cron.d/lonecp`).
* Implementasi `internal/installer` dengan antrean tunggal berurutan + live log stream untuk Nginx, Certbot, Node.js, PM2, PHP-FPM, MariaDB, PostgreSQL, Redis.
* *Target Verifikasi:* Seluruh stack server dapat di-install dari UI tanpa bentrok `apt lock`, file bisa diedit/ekstrak aman, firewall aktif tanpa mengunci SSH/panel.

### Fase 3: Domain Manager, Nginx Generator & Auto SSL + Panel Domain Binding
* Implementasi `internal/nginx` (template Reverse Proxy, Static/SPA, PHP-FPM, Hybrid) + mekanisme atomic apply & rollback `nginx -t`.
* Integrasi Certbot Auto SSL + Force HTTPS + monitoring expired date + per-domain Nginx Access/Error log viewer.
* Implementasi fitur **Bind Domain Panel** di halaman `Panel Settings` (menghubungkan ke `internal/nginx` yang sama).
* *Target Verifikasi:* Tambah domain dari UI langsung aktif dengan HTTPS, typo config otomatis ter-rollback tanpa mematikan Nginx, dan panel bisa di-bind ke domain sendiri lewat Settings.

### Fase 4: PM2 Full Manager & GitHub Smart Deployer
* Implementasi `internal/pm2` (`pm2 jlist`, Start/Stop/Restart/Reload/Delete/Flush/Save, port checker, log tailing `stdout`/`stderr` dengan `--time` timestamp).
* Implementasi `internal/github`:
  * Repo inspector (branches, tags/releases, latest commits, update detector).
  * Multi-service subfolder config (`api` / `frontend`) + encrypted `.env` editor per service.
  * Pipeline atomic symlink deploy + `GIT_TERMINAL_PROMPT=0` + Process Group timeout/cancel + release retention pruning + 1-click Rollback + live deploy log bertimestamp.
* Integrasi tombol *"Attach Domain"* dari App ke `internal/nginx`.
* *Target Verifikasi:* Tempel URL repo GitHub monorepo (API + Frontend), atur `.env`, deploy ke produksi via PM2 + Nginx SSL tanpa downtime saat rebuild, dan rollback ke versi/tag sebelumnya berjalan mulus.

### Fase 5: Database Manager, Centralized Logs, Backup & Packaging
* Implementasi `internal/database` (MariaDB/MySQL `unix_socket` + TCP, PostgreSQL, Redis, backup `.sql.gz` & restore).
* Halaman **Centralized Logs** + Audit Trail + setup `logrotate` & `pm2-logrotate`.
* Fitur **2FA (TOTP)** & **Export/Backup Config Panel** di Settings.
* Pembuatan `scripts/install.sh` untuk instalasi 1-baris di Ubuntu/Debian + unit `systemd` `lonecp.service`.
* *Target Verifikasi:* Pengujian end-to-end di VM Ubuntu 22.04/24.04 & Debian 12 bersih mulai dari `install.sh` hingga hosting aplikasi fullstack produksi.
