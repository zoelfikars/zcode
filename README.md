# zcode

Aplikasi desktop untuk ngobrol dan ngoding bareng model AI, dengan provider apa pun yang kompatibel
dengan API OpenAI atau Anthropic (termasuk router seperti 9router). Dibuat dengan Rust, Tauri v2, dan Svelte 5.

## Fitur

- **Provider**: tambah dengan base URL dan API key; daftar model diambil otomatis. Tidak perlu edit JSON.
- **Sesi**: sesi project (terikat folder, dengan tools) dan chat biasa.
- **Agent**: baca, cari, edit, tulis file, dan jalankan perintah, dengan mode izin *Ask*, *Plan*, *Auto-accept edits*, dan *Allow all*.
- **Context**: pemakaian per sesi, kompaksi manual/otomatis, coba-ulang saat rate limit.
- **Instruksi project**: `AGENTS.md` atau `CLAUDE.md`.
- **Chat**: quote, edit dan regenerate (dengan pilihan mengembalikan file), thinking, `@file`, paste / drag gambar dan file teks.
- **Perluasan**: slash command, skills, subagent (read-only), dan server MCP.
- **Panel**: file explorer, perubahan git, git graph, terminal, browser.

## Menjalankan

Butuh Rust, Node.js, pnpm, dan WebView2 (sudah ada di Windows 11). Baru diuji di Windows.

```powershell
pnpm install
```

```powershell
pnpm tauri dev
```

Membuat installer (hasilnya di `target\release\bundle\nsis`; tutup dulu `zcode.exe` versi release):

```powershell
pnpm tauri build
```

## Menambah kemampuan

| Apa | Cara di aplikasi | File |
|---|---|---|
| Slash command (prompt yang kamu kirim) | `/create-command`, panduan di `/commands` | `.zcode/commands/<nama>.md` |
| Skill (panduan yang dipilih model sendiri) | `/skills` | `.zcode/skills/<nama>/SKILL.md` |
| Server MCP (tool tambahan) | `/mcp` atau Settings | disimpan di database aplikasi |

Command dan skill dibaca dari folder project maupun folder home, termasuk lokasi `.claude/` yang setara.
Command bawaan ada di `src/lib/commands.ts`.

## Data dan keamanan

- Sesi dan pengaturan: SQLite di `%APPDATA%\dev.zcode.app`.
- API key serta env/header MCP: Windows Credential Manager (layanan `zcode`), bukan di file.
- Perintah `bash`, server MCP, dan mode *Allow all* **tidak disandbox**: semuanya jalan dengan hak akses akunmu.
- Tool file dibatasi di folder project.

## Pengembangan

| Lokasi | Isi |
|---|---|
| `crates/core` | logika inti (provider, agent, tools, database), tanpa UI |
| `src-tauri` | aplikasi Tauri: command yang dipanggil UI |
| `src` | antarmuka Svelte |
| `dev` | pratinjau UI di browser biasa dengan backend tiruan |

```powershell
cargo test --workspace
```

```powershell
pnpm check
```

Pratinjau UI: jalankan `pnpm dev`, lalu buka `http://localhost:1420/dev/preview.html`.

## Belum ada

- Lampiran PDF / Office.
- MCP dengan login OAuth, resources, dan prompts.
- Subagent yang bisa mengubah file, atau berjalan paralel.
- Installer belum ditandatangani.
