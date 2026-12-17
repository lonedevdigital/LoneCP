# loneCP

> **Control Panel Server Linux Native (~9 MB RAM · Single Binary 7 MB · UI ~54 kB Gzipped)**  
> Dibangun dengan **Rust** dan **Svelte 5** untuk Ubuntu 24.04 / 22.04 & Debian — tanpa biaya langganan, tanpa fitur terkunci, tanpa beban runtime Python/Node wajib, dan tanpa mengganggu aplikasi yang sedang berjalan.

![loneCP Dashboard Overview](docs/dashboard.png)

---

## Kenapa Harus Pakai loneCP?

Mayoritas control panel server di luar sana (seperti aaPanel atau panel komersial lainnya) menaruh fitur penting di balik paywall langganan, memaksa instalasi runtime Python/Node yang berat, atau memakan ratusan megabyte RAM hanya untuk membuka dashboard.

**loneCP** dirancang dari nol untuk **performa maksimal dan efisiensi resource**:

* **Sangat Ringan (~9 MB RAM Saat Jalan):** Diukur langsung di Ubuntu 24.04.5 LTS, proses `lonecp` hanya memakai **~9.05 MB (`9,272 KB` RSS)** dan single binary berukuran **7.0 MB** — sisakan 99% RAM VPS untuk aplikasi dan database kamu.
* **UI Ultra-Ringan (~54.2 kB Gzipped Initial Load):** Menggunakan Svelte 5 tanpa Virtual DOM, tanpa `cdn.tailwindcss.com`, tanpa font eksternal pemblokir render, dan grafik pure SVG. `xterm.js` hanya di-*lazy-load* saat tab **Web Terminal** dibuka.
* **Zero-Impact Update & Deploy:** Panel berjalan sebagai service `systemd` terpisah (`KillMode=process`). Restart atau self-update panel tidak pernah mematikan Nginx, PM2, MariaDB, PostgreSQL, atau Redis. Deploy aplikasi dari GitHub memakai **Atomic Symlink Staging** sehingga web live tidak pernah blank saat build berjalan.
* **100% Gratis & Tanpa Paywall:** Semua fitur — dari Auto SSL, PM2 Manager, GitHub Multi-Folder Deployer, Database Backup, File Manager, hingga Web Terminal — terbuka penuh tanpa batasan lisensi.

---

## Perbandingan Performa vs Panel Lain

| Aspek | **loneCP (Rust + Svelte 5)** | **aaPanel / BT-Panel** | **CyberPanel** |
| :--- | :--- | :--- | :--- |
| **Konsumsi RAM Panel (Idle)** | **~9 MB** *(terukur di Ubuntu 24.04)* | ~150 – 350 MB+ *(Python + deps)* | ~300 – 500 MB+ *(Python + Django + MariaDB)* |
| **Ukuran & Packaging** | **1 Binary (~7 MB)**, zero runtime dependency | Ratusan file Python + virtualenv | Stack kompleks + OpenLiteSpeed + DB internal |
| **Payload Awal Web UI** | **~54 kB gzipped** | Berat (bundle besar + banyak aset) | Berat (Django template + JS assets) |
| **Database Internal Panel** | **Bundled SQLite (WAL mode)** — panel tetap hidup walau DB user mati | SQLite | MariaDB *(jika MySQL mati, panel ikut down)* |
| **Lisensi & Fitur Terkunci** | **Gratis penuh, tanpa paywall** | Banyak fitur penting dikunci versi Pro | Beberapa fitur lanjutan berbayar |
| **Isolasi Saat Update/Restart** | Terpisah (`KillMode=process`) + Atomic Symlink Deploy | Risiko gangguan saat update runtime/dependensi | Risiko konflik saat upgrade stack |

---

## Teknologi yang Digunakan

### Backend & System Agent — **Rust**
* **Web Server, TLS & WebSocket:** `axum` + `tokio` + `axum-server` (`rustls` + `rcgen` auto self-signed ECDSA TLS)
* **Database Internal:** `rusqlite` (`bundled`, SQLite WAL mode + `busy_timeout`) — zero dependency `libsqlite3` OS
* **System Telemetry:** `sysinfo` (membaca `/proc` langsung tanpa spawn subprocess berat)
* **Web Terminal PTY:** `portable-pty` (interactive shell + cleanup otomatis anti-zombie process)
* **Keamanan & Kriptografi:** `argon2` (Argon2id), `aes-gcm` (AES-256-GCM), `hmac` + `sha2`, RFC 6238 TOTP 2FA (`qrcode` SVG), `subtle` constant-time compare
* **Embedded Static Assets:** `rust-embed` (mengemas seluruh UI ke dalam 1 binary)

### Frontend — **Svelte 5 + Tailwind CSS**
* **Framework & Build:** Svelte 5 (Runes) + TypeScript + Vite
* **Design System:** Terinspirasi `shadcn-svelte` (Dark & Light Mode, responsive sidebar drawer)
* **Zero Heavy UI Libraries:** Inline SVG icons, pure-SVG live sparkline charts, dan lazy-loaded `@xterm/xterm` (`@xterm/addon-fit`)

---

## Fitur Lengkap yang Tersedia

1. **Dashboard & Live Monitoring:** Metrik real-time CPU %, Load Average, RAM & Swap (plus **1-Click Swapfile Manager** anti-OOM), Disk (>85% warning alert), Network RX/TX, info kernel/OS, dan kontrol cepat service `systemd` (`nginx`, `mariadb`, `postgresql`, `redis`, `php-fpm`, `ufw`).
2. **GitHub Apps (Smart Deployer & Version Manager):**
   * Support repo **Public & Private** (PAT via env `GIT_CONFIG` tanpa jejak di `ps`, atau SSH Deploy Key terenkripsi).
   * **Version & Update Inspector:** Cek daftar branch, tags/releases, commit terbaru, 1-click update, dan switch/rollback versi.
   * **Multi-Folder Sub-Service:** Kelola subfolder berbeda dalam 1 repo (misal `./api` lewat PM2 + port, `./frontend` sebagai static `dist/`).
   * **`.env` Manager per Service:** Form Key-Value (mask/unmask) & Raw Editor terenkripsi AES-256-GCM.
   * **Atomic Symlink Deploy:** Build di `releases/<timestamp>` dengan `nice -n 10`, baru tukar symlink `current` + `pm2 reload` setelah build sukses 100%, lengkap dengan live deploy log bertimestamp & tombol cancel.
3. **PM2 Full Manager & Monitor:** Daftar proses (`pm2 jlist`), Start/Stop/Restart/Reload/Delete/Flush/`pm2 save`, tambah proses manual dengan port conflict checker, serta log viewer terpisah **`Stdout` vs `Stderr`** bertimestamp.
4. **Domains & SSL Manager:** Routing mode **Reverse Proxy** (WebSocket ready), **Static / SPA**, **PHP-FPM**, dan **Hybrid (`/api` + static)** dengan validasi wajib `nginx -t` + rollback otomatis, **Auto SSL Let's Encrypt (Certbot)**, Force HTTPS, raw config editor, dan Access/Error log per domain.
5. **Databases Manager:** Manajemen **MariaDB/MySQL** (support `unix_socket` Ubuntu/Debian) & **PostgreSQL** — buat/hapus database, buat user & hak akses (`localhost`/`%`), serta **1-click Backup (`.sql.gz`), Download, dan Restore**.
6. **File Manager & Code Editor:** **Project Folders Quick-Jump** (langsung lompat ke folder `github_apps` atau `domains`), search, upload multi-file, download file/folder (`.zip`), extract `.zip`/`.tar.gz` (dilindungi anti-Zip Slip), `chmod`, editor kode bernomor baris (`Ctrl+S`), dan tombol **Open in Terminal**.
7. **Software Store (Native Installer):** Instalasi berurutan melalui **1 antrean tunggal** (anti bentrok `apt/dpkg lock`) untuk `Nginx`, `Certbot`, `Node.js` (pilih versi 22/20/18), `PM2` (+ `pm2-logrotate` & startup), `PHP-FPM` (8.3/8.2/8.1), `MariaDB`, `PostgreSQL`, dan `Redis`.
8. **Firewall (UFW) & Cron Jobs:** Manajemen rule UFW dengan **proteksi otomatis port SSH aktif & port panel** agar tidak terkunci, plus scheduler Cron (`/etc/cron.d/lonecp`) dengan preset jadwal.
9. **Web Terminal:** Shell `bash` interaktif multi-tab berbasis `xterm.js` + `portable-pty`, mendukung `htop`, `nano`, `vim`, resize otomatis, parameter folder proyek (`cwd`), idle timeout, dan cleanup anti-zombie.
10. **Centralized Logs & Audit Trail:** Pusat pencarian & download log untuk **Audit Trail**, **System (`journalctl`)**, **Nginx**, **PM2**, dan **Panel Log**.
11. **Panel Settings & Keamanan:**
    * **IP-First HTTPS → Bind Domain:** Awal instalasi langsung bisa diakses lewat `https://<IP>:8443`, lalu kapan saja bisa di-bind ke subdomain sendiri + Auto SSL dan menutup port IP publik.
    * Ganti password admin, setup **2FA (TOTP QR Code)**, **Revoke All Sessions**, pengaturan retensi release, dan **Export/Restore Konfigurasi Panel Terenkripsi**.

---

## Ringkasan Keamanan Bawaan

* **Zero `sh -c` Injection:** Semua eksekusi CLI OS memakai argumen terpisah + allowlist validator ketat & penolakan metakarakter shell.
* **Autentikasi Kuat:** Hash password **Argon2id**, cookie `HttpOnly; Secure; SameSite=Strict`, `token_version` untuk revokasi instan, **TOTP 2FA**, login lockout (5x gagal → blokir 5 menit), dan global API token-bucket rate limiter (`120 req/menit` per IP) dengan trusted loopback `X-Real-IP`.
* **Anti-CSWSH WebSocket:** Semua koneksi `/ws/*` memvalidasi header `Origin` serta one-time ticket berumur 30 detik.
* **Enkripsi Secret & Log Redaction:** `.env`, GitHub PAT/SSH key, dan TOTP secret dienkripsi **AES-256-GCM** memakai `master.key` (`0600`) dan disensor otomatis dari log deploy.

---

## Instalasi di Ubuntu 24.04 / 22.04 atau Debian 11 / 12

```bash
# 1. Clone repository di server
git clone https://github.com/lonedevdigital/LoneCP.git
cd LoneCP

# 2. Install prasyarat build (jika belum ada Rust & Node.js 20+)
sudo apt-get update && sudo apt-get install -y build-essential cmake pkg-config curl git ca-certificates nodejs npm
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"

# 3. Build UI Svelte + Binary Rust
cd web && npm ci && npm run build && cd ..
cargo build --release

# 4. Pasang sebagai service systemd terisolasi
sudo bash scripts/install.sh
```

Setelah selesai, script akan menampilkan URL panel (`https://<IP_SERVER>:8443`) beserta password awal `admin`.
