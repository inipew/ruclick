# Ruclick — Hotkey Control Technical Design

**Status:** Approved (H0 closed)  
**Target:** Linux / Hyprland Wayland  
**Scope:** Runtime hotkey control  
**Baseline:** `d66c7d0` (`main`)

## 1. Tujuan

Menambahkan kemampuan menjalankan `ruclick` dalam keadaan standby, kemudian mengendalikan autoclicker melalui global keybind Hyprland tanpa menjalankan ulang proses.

### Functional requirements

1. Start autoclicking.
2. Stop autoclicking tanpa menghentikan proses `ruclick`.
3. Increase speed sebesar 20% setiap perintah.
4. Decrease speed sebesar 20% setiap perintah.
5. Menampilkan status runtime dan interval saat ini.
6. `Ctrl+C` tetap menjadi mekanisme untuk mengakhiri proses sepenuhnya.
7. Tidak menghasilkan klik selama keadaan standby.
8. Semua jalur penghentian harus memastikan tombol mouse dilepaskan.

### Non-goals

- GUI atau TUI, global keyboard listener melalui `evdev`, X11 support pada tahap pertama, background daemon, TCP server, plugin system, macro recording, perubahan posisi pointer, mouse movement injection, multiple virtual mouse devices, atau scheduler kedua.

## 2. User experience & CLI compatibility

Perilaku `ruclick start` tanpa `--standby` tetap kompatibel 100%.

Mode standby & control subcommands:

- `ruclick start --standby`
- `ruclick control start`
- `ruclick control stop`
- `ruclick control speed-up`
- `ruclick control speed-down`
- `ruclick control status`

Default Hyprland keybind contoh:

```ini
bind = SUPER, F6, exec, ruclick control start
bind = SUPER, F7, exec, ruclick control stop
bind = SUPER, F8, exec, ruclick control speed-up
bind = SUPER, F9, exec, ruclick control speed-down
```

## 3. Runtime state machine

- `Standby`: proses aktif, autoclick tidak berjalan.
- `Running`: scheduler tunggal sedang menjalankan autoclick.
- `ShuttingDown`: proses sedang melakukan cleanup.

Aturan transisi:
- `Start` saat `Standby` -> `Running`.
- `Start` saat `Running` -> no-op.
- `Stop` saat `Running` -> hentikan autoclick, release tombol jika perlu, kembali ke `Standby`.
- `Stop` saat `Standby` -> no-op.
- `SpeedUp` / `SpeedDown` -> berlaku di `Standby` maupun `Running`.
- Finite `--count` selesai saat `Running` di mode `--standby` -> kembali ke `Standby` (counter di-reset pada `Start` berikutnya).
- `Ctrl+C` -> `ShuttingDown` -> release tombol, hancurkan virtual device, tutup & hapus socket, join listener thread, exit.

## 4. Control IPC (Unix domain socket)

- Path: `$XDG_RUNTIME_DIR/ruclick/control.sock` (gagal startup jika `XDG_RUNTIME_DIR` tidak valid atau bukan milik UID proses).
- Permissions: direktori `0700`, socket `0600`.
- Stale socket cleanup: uji `UnixStream::connect`; jika terhubung, tolak startup (instance lain aktif); jika `ConnectionRefused`, pastikan tipe file adalah socket (`FileTypeExt::is_socket`) sebelum menghapus.
- Protokol teks lokal (1 request per koneksi, bounded size & timeout): `START`, `STOP`, `SPEED_UP`, `SPEED_DOWN`, `STATUS`.
- Respons: `OK state=<standby|running> button=<left|right|middle> interval_ms=<u64> count=<unlimited|u64>` atau `ERR reason=<slug>`.

## 5. Speed control (Exact integer arithmetic)

- `SpeedUp`: `interval * 4 / 5` (`* 0.8`). Jika sudah di `MIN_INTERVAL` (`10ms`), pertahankan `10ms` dan kembalikan `ERR reason=min_interval_reached`. Jika hasil `< 10ms` dari nilai `> 10ms`, clamp ke `10ms`.
- `SpeedDown`: `interval * 5 / 4` (`÷ 0.8`) menggunakan checked arithmetic dan validasi `Instant::now().checked_add(new_interval)`. Jika overflow, pertahankan interval lama dan kembalikan `ERR reason=max_interval_reached`.
- Hold duration tetap `5ms`, initial `--delay` tetap berlaku setiap kali `Start` dari `Standby`.

## 6. Dynamic scheduler & channel tunggal

- Satu `std::sync::mpsc` command channel untuk listener socket dan `ctrlc` (`RuntimeCommand::Shutdown`).
- Tidak menggunakan Tokio atau dependency eksternal tambahan; tidak ada *busy polling*.
- Perubahan kecepatan saat `Running` berlaku pada scheduling boundary berikutnya tanpa catch-up burst; jika tombol sedang pressed, selesaikan hold `5ms` dan `release` terlebih dahulu.
