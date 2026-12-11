# Bot Trading Spot Indodax dengan Smart Money Concepts

Bot trading spot Indodax yang ditulis sepenuhnya dalam Rust. Sinyal berasal dari port Rust indikator TradingView **Smart Money Concepts [LuxAlgo]**. Bot hanya membuka posisi beli pada pasar spot, dan sinyal bearish dipakai untuk keluar dari posisi.

**Peringatan risiko:** trading aset kripto dapat menghilangkan seluruh modal Anda. Perangkat lunak ini disediakan apa adanya, tanpa jaminan keuntungan, tanpa jaminan bebas kesalahan, dan tanpa tanggung jawab atas kerugian yang timbul. Mulailah dari mode paper, uji strategi dengan data historis, lalu gunakan mode live hanya dengan dana yang siap Anda kehilangan.

---

## 1. Ringkasan fitur

| Kelompok | Isi |
| --- | --- |
| Klien bursa | REST publik dan privat dengan tanda tangan HMAC, sinkronisasi waktu server, pembatas laju, pengukur bandwidth, WebSocket pasar dan WebSocket privat, `newClientOrderId` idempoten |
| Sinyal | Port Smart Money Concepts (swing 50, internal 5, EQH/EQL 3, ATR 200, order block dengan filter volatilitas, mitigasi close atau high/low, zona premium dan discount) |
| Strategi | Satu timeframe (bawaan 15 menit, bisa 30m/1h/4h/1d), tren swing wajib bullish (swing 50), pemicu entry BOS atau CHoCH bullish internal (internal 5) dengan order block bullish pada candle yang sama, entry di zona order block (top, mid, bottom), filter zona discount opsional, stop loss di bawah low order block dikurangi buffer ATR, take profit kelipatan RR, partial take profit dan trailing opsional, keluar saat CHoCH bearish swing atau order block posisi termitigasi |
| Risiko | Persentase risiko global dan per koin yang bisa diubah dari dashboard, ukuran posisi memperhitungkan fee maker dan taker dari `/api/pairs`, pembulatan ke `quantity_increment`, validasi `trade_min_base_currency` dan `trade_min_traded_currency`, dibatasi saldo IDR bebas, peringatan merah tanpa memblokir, kill switch |
| Penyimpanan | SQLite terpisah per mode, 15 tabel, penanda mode pada tabel meta, cache data pasar opsional |
| Mode | Paper dengan simulasi pengisian dari harga nyata, live dengan rekonsiliasi order dan saldo, backtest dengan data history_v2 |
| Dashboard | ratatui dan crossterm, 8 panel, tombol Tab, panah, n, m, c, r, p, k, ?, q |
| Keamanan | Kunci API hanya dari variabel lingkungan atau `.env`, tidak pernah dicetak atau disimpan, `zeroize`, `rust_decimal` untuk seluruh uang dan kuantitas |

---

## 2. Arsitektur

```
crates/
  api/        klien REST dan WebSocket Indodax, tanda tangan, pembatas laju, pengukur bandwidth
  smc/        port Rust indikator Smart Money Concepts [LuxAlgo]
  strategy/   aturan entry dan exit di atas mesin SMC
  risk/       ukuran posisi, batas risiko portofolio, kill switch
  storage/    SQLite, repositori, cache data pasar, penyimpanan backtest
  engine/     mode paper, live, backtest, pemindai multi koin, statistik
  tui/        dashboard ratatui delapan panel
  app/        berkas utama, konfigurasi, orkestrasi
```

Aliran data satu siklus:

1. WebSocket `market:summary-24h` memperbarui harga dan volume seluruh pair. Jika WebSocket putus, REST `/api/summaries` dipakai sebagai cadangan setiap 60 detik.
2. Pemindai memberi peringkat pair IDR berdasarkan volume 24 jam, membatasi jumlah pair aktif, membuang pair stablecoin (USDT, USDC, DAI, dan sejenisnya) secara bawaan, dan selalu menyertakan pair yang sedang diposisikan.
3. Setiap pair aktif mengambil candle pada satu timeframe aktif (`timeframe`, bawaan 15 menit) secara bertahap. Hanya candle yang sudah tutup yang diproses, dan data disimpan pada `data/market_cache.db` sehingga permintaan berikutnya hanya mengambil candle baru.
4. Strategi memperbarui struktur swing dan internal dari candle yang sama, membentuk setup order block internal saat swing bullish, lalu menunggu harga menyentuh level entry.
5. Ukuran posisi dihitung dari ekuitas, persentase risiko, jarak entry ke stop loss, dan fee bursa.
6. Mode paper mensimulasikan pengisian order beli bertipe limit ketika harga menyentuh level, sedangkan mode live mengirim order sungguhan ke bursa.
7. Posisi dipantau setiap candle timeframe aktif yang tutup: stop loss, take profit, partial take profit, trailing, CHoCH bearish swing, dan mitigasi order block posisi.
8. Seluruh kejadian ditulis ke basis data mode aktif, lalu dashboard membaca satu struktur keadaan bersama.

---

## 3. Kebutuhan sistem

- Rust 1.85 atau lebih baru, dengan `cargo` dan `rustc`.
- Komponen `rustfmt` dan `clippy` bila ingin menjalankan pemeriksaan format dan lint: `rustup component add rustfmt clippy`. Tanpa komponen ini, `cargo fmt` dan `cargo clippy` tidak tersedia, sedangkan `cargo build` dan `cargo test` tetap berjalan.
- Linux x86_64, macOS, atau Windows. Pengembangan dan pengujian dilakukan pada Linux x86_64 dengan Rust 1.85.1.
- RAM minimal 2 GB untuk build. Pada mesin 2 GB, gunakan satu pekerjaan kompilasi (`jobs = 1`, sudah diatur pada `.cargo/config.toml`) dan jangan menjalankan build rilis bersamaan dengan proses lain.
- Koneksi internet ke `indodax.com`, `api.indodax.com`, `ws3.indodax.com`, dan `pws.indodax.com`.

## 4. Membangun

Dari direktori proyek, setelah diekstrak di mana pun:

```bash
./build.sh cargo build --release
./target/release/indodax-smc-bot --config config.toml --mode paper
```

`build.sh` hanya menyiapkan `TMPDIR` lokal (`.buildtmp/`) dan berkas konfigurasi rustfmt; seluruh path bersifat relatif terhadap letak proyek, sehingga proyek dapat dipindah tanpa menyunting konfigurasi. Bila tidak ingin memakai skrip, jalankan `cargo build --release` langsung; `TMPDIR` akan mengikuti setelan `[env]` pada `.cargo/config.toml`.

Untuk mesin dengan memori terbatas, jalankan `cargo build` tanpa `--release` lebih dahulu, lalu `cargo build --release` setelah yakin kompilasi berjalan lancar. Bila penaut kehabisan memori, tambahkan `-C link-arg=-fuse-ld=lld` pada `rustflags` di `.cargo/config.toml` dan pasang `lld` lewat pengelola paket distribusi Anda.

Perintah pemeriksaan mutu:

```bash
./build.sh cargo fmt --all -- --check
./build.sh cargo clippy --workspace --all-targets -- -D warnings
./build.sh cargo test --workspace
./build.sh cargo audit
```

Dua perintah pertama memerlukan komponen tambahan: `rustup component add rustfmt clippy`. `cargo audit` memerlukan `cargo install cargo-audit --locked`.

## 5. Konfigurasi

Buat berkas `config.toml` dari contoh bawaan:

```bash
./target/debug/indodax-smc-bot --write-default-config --config config.toml
```

Berkas contoh lengkap sudah disertakan pada paket ini. Bagian penting:

| Bagian | Kunci penting | Arti |
| --- | --- | --- |
| akar | `mode`, `data_dir` | mode awal dan direktori data |
| `[api]` | `public_base_url`, `private_base_url`, `public_requests_per_minute` | alamat bursa dan batas permintaan |
| `[websocket]` | `market_enabled`, `private_enabled`, `market_urls`, `private_url` | aliran data langsung |
| `[strategy]` | `entry_mode`, `timeframe`, `risk_reward`, `stop_buffer_atr`, `max_order_block_age_bars`, `limit_order_ttl_bars`, `require_discount_zone`, `require_bullish_swing`, `exit_on_bearish_choch`, `exit_on_order_block_mitigation`, `cooldown_bars_after_exit` | aturan sinyal |
| `[strategy.partial_tp]` | `enabled`, `r_multiple`, `fraction` | penjualan sebagian pada kelipatan R |
| `[strategy.trailing]` | `enabled`, `activate_at_r`, `distance_atr` | trailing stop berbasis ATR |
| `[risk]` | `risk_percent`, `per_coin`, `warn_risk_percent`, `max_total_open_risk_percent`, `block_above_max_total_risk`, `fallback_fee_*` | manajemen risiko |
| `[execution]` | `initial_equity_idr`, `tick_interval_ms`, `snapshot_interval_ms`, `max_open_positions`, `entry_order_ttl_bars`, `paper_slippage_percent`, `candle_lookback` | perilaku eksekusi |
| `[scanner]` | `enabled`, `max_pairs`, `min_volume_idr_24h`, `summary_refresh_ms`, `exclude_pairs`, `exclude_stablecoins` | pemindai multi koin |
| `[market_cache]` | `enabled`, `path` | cache data pasar |
| `[backtest]` | `symbols`, `initial_equity_idr`, `from`, `to`, `export_dir` | pengaturan backtest |
| `[dashboard]` | `refresh_ms`, `risk_step` | tampilan |

Nilai uang dan kuantitas ditulis sebagai teks desimal, misalnya `"1"`, `"0.25"`, `"10000000"`, supaya tidak terkena galat pembulatan bilangan pecahan biner.

`timeframe` menerima persis `15m`, `30m`, `1h`, `4h`, atau `1d` (huruf besar-kecil bebas). Nilai lain ditolak dengan pesan jelas. `candle_lookback` harus lebih besar dari kebutuhan pemanasan engine (`swing_length + atr_length`).

Konfigurasi lama tidak lagi didukung. Jika `config.toml` masih memuat `bias_timeframe`, `entry_timeframe`, `candle_lookback_entry`, `candle_lookback_bias`, `smc_bias`, `smc_entry`, atau `require_bullish_bias`, bot berhenti dengan pesan migrasi:

| Kunci lama | Kunci baru |
| --- | --- |
| `bias_timeframe`, `entry_timeframe` | `timeframe` |
| `candle_lookback_entry`, `candle_lookback_bias` | `candle_lookback` |
| `smc_bias`, `smc_entry` | `smc` |
| `require_bullish_bias` | `require_bullish_swing` |

Variabel lingkungan pada berkas `.env` di direktori kerja:

```
INDODAX_API_KEY=isi_kunci_anda
INDODAX_API_SECRET=isi_secret_anda
INDODAX_LIVE_ACK=YA
```

`INDODAX_LIVE_ACK=YA` wajib diisi sebelum mode live dapat berjalan. Berkas `.env` sudah masuk `.gitignore` dan tidak boleh dibagikan.

## 6. Membuat kunci API Indodax

1. Masuk ke akun Indodax, buka menu pengaturan akun, lalu pilih bagian kunci API.
2. Buat kunci baru. Beri nama misalnya `bot-smc`.
3. Aktifkan izin baca saldo dan izin perdagangan spot. Jangan aktifkan izin penarikan dana.
4. Batasi kunci API dengan alamat IP server bot bila tersedia.
5. Salin kunci dan rahasia ke berkas `.env`. Rahasia hanya ditampilkan sekali.
6. Simpan dana hanya sebesar yang siap dirisikokan pada akun tersebut.

## 7. Menjalankan mode paper

Mode paper tidak memerlukan kunci API, tidak mengirim order sungguhan, dan menulis ke `data/paper.db`.

```bash
./target/release/indodax-smc-bot --config config.toml --mode paper
```

Dashboard akan tampil. Tekan `q` untuk berhenti dengan rapi, atau jalankan tanpa dashboard:

```bash
./target/release/indodax-smc-bot --config config.toml --mode paper --headless
```

Pengisian order beli disimulasikan ketika harga terakhir menyentuh harga limit. Fee maker dipakai untuk order beli bertipe limit, fee taker untuk order jual bertipe pasar, dan selip harga `paper_slippage_percent` diterapkan pada penjualan. Presisi harga dan kuantitas mengikuti metadata pair yang sama dengan mode live.

## 8. Menjalankan mode live

Ikuti daftar periksa berikut sebelum menjalankan mode live:

1. Bot sudah diuji pada mode paper minimal beberapa hari dan hasilnya Anda pahami.
2. Backtest pada data historis menunjukkan perilaku yang Anda terima, termasuk drawdown.
3. Kunci API tidak memiliki izin penarikan dana.
4. `risk_percent` masuk akal, misalnya 0,5 sampai 1 persen per posisi.
5. Dana di akun hanya sebesar yang siap dirisikokan.

```bash
INDODAX_LIVE_ACK=YA ./target/release/indodax-smc-bot --config config.toml --mode live --confirm-live
```

Tanpa `--confirm-live` dan tanpa `INDODAX_LIVE_ACK=YA`, bot menolak berjalan. Mode live menulis ke `data/live.db`, membaca saldo dari `/api/v2/account`, dan merekonsiliasi order dari `/api/v2/openOrders` saat mulai. Order yang tidak dikenali dibatalkan. Setiap order memakai `newClientOrderId` unik berbentuk `pair-tujuan-nomor`, misalnya `btcidr-entry-7`, sehingga pengiriman ulang tidak menciptakan posisi ganda.

## 9. Backtest

```bash
./target/release/indodax-smc-bot --config config.toml --mode backtest --symbols btcidr,ethidr \
  --from 2024-01-01 --to 2024-03-31 --export-csv
```

Perilaku:

- Data diunduh dari `/tradingview/history_v2` dan disimpan pada cache `data/market_cache.db`, sehingga pengujian berikutnya tidak mengunduh ulang.
- Bot mengunduh `candle_lookback` candle pemanasan sebelum tanggal mulai, sehingga indikator sudah siap saat rentang uji dimulai. Candle pemanasan tidak menghasilkan transaksi, dan tidak ada transaksi bertanggal sebelum `from`.
- `/tradingview/history_v2` mengembalikan paling banyak sekitar 865 candle untuk resolusi 15 menit. Bot mengunduh per potongan 800 candle dan melanjutkan dari candle terjauh yang diterima, sehingga tidak ada celah data.
- Candle timeframe aktif diproses berurutan; keputusan setiap candle hanya memakai candle yang sudah tutup sebelumnya.
- Jika satu candle menyentuh stop loss dan take profit sekaligus, stop loss diutamakan.
- Hasil disimpan pada `data/backtest.db` pada tabel `backtest_runs`, `backtest_trades`, dan potret konfigurasi.
- Ekspor CSV ditulis ke `exports/backtest-<id>.csv`.
- Untuk hanya mengunduh data tanpa menjalankan pengujian, tambahkan `--fetch-only`.

## 10. Dashboard

Delapan panel:

1. **Header** menampilkan mode, jam, lama berjalan, status WebSocket, latensi, bandwidth, kuota permintaan, risiko global dan risiko terbuka.
2. **Keuangan**: ekuitas, saldo bebas, dana terkunci, nilai posisi, laba belum terealisasi, laba hari ini, minggu ini, bulan ini, total, fee, risiko terbuka.
3. **Posisi**: pair, kuantitas, harga masuk, harga terakhir, stop loss, take profit, laba, nilai R.
4. **Pemindai**: peringkat pair, harga, volume 24 jam, bias swing pada timeframe aktif, struktur terakhir, jarak ke order block, status strategi.
5. **Order dan transaksi**: order aktif dan pengisian terakhir beserta fee.
6. **Statistik performa**: jumlah transaksi, menang dan kalah, rasio menang, profit factor, ekspektasi, rata-rata R, laba kotor, rugi kotor, drawdown, Sharpe, total fee.
7. **Ekuitas dan drawdown**: grafik percikan ekuitas dan drawdown, ditambah ringkasan bulan terakhir.
8. **Log dan bandwidth**: bar kuota permintaan, byte masuk dan keluar, serta catatan kejadian terakhir.

Tombol:

| Tombol | Fungsi |
| --- | --- |
| `Tab`, panah kiri dan kanan | pindah panel |
| panah atas dan bawah, `j` | gulir panel |
| `n`, `m` | pilih pair pada daftar pemindai |
| `+`, `-` | ubah risiko global sebesar 0,25 persen |
| `c`, `C` | ubah risiko pair terpilih sebesar 0,25 persen |
| `p` | jeda atau lanjutkan membuka posisi baru |
| `k` | kill switch dan batalkan seluruh order masuk |
| `r` | paksa muat ulang data pasar |
| `?` | tampilkan bantuan |
| `q` | keluar dengan rapi |

## 11. Basis data dan berkas

| Berkas | Isi |
| --- | --- |
| `data/paper.db` | basis data mode paper |
| `data/live.db` | basis data mode live |
| `data/backtest.db` | hasil backtest |
| `data/market_cache.db` | cache candle |
| `logs/bot-<mode>.log` | catatan kejadian mode aktif |
| `exports/*.csv` | ekspor transaksi backtest |

Tabel pada basis data mode: `positions`, `orders`, `fills`, `equity_snapshots`, `signals`, `order_blocks`, `journal`, `fees`, `daily_pnl`, `bot_state`, `meta`, `schema_version`, `backtest_runs`, `backtest_trades`, dan `cache_meta` pada basis data cache. Tabel `meta` menyimpan pemilik mode. Berkas basis data mode paper menolak dibuka pada mode live dan sebaliknya.

## 12. Aturan strategi

Seluruh keputusan diambil pada SATU timeframe aktif (`timeframe`, bawaan `15m`, didukung `15m`, `30m`, `1h`, `4h`, `1d`).

1. Tren: struktur swing (panjang 50) harus bullish pada candle tertutup terbaru. Tren netral atau bearish berarti tanpa entry sama sekali.
2. Pemicu: BOS atau CHoCH bullish dari struktur internal (panjang 5) yang disertai order block bullish baru pada candle yang sama. Entry terjadi paling cepat pada candle berikutnya setelah setup.
3. Harga entry mengikuti `entry_mode`: `OB_TOP` di batas atas, `OB_MID` di tengah, `OB_BOTTOM` di batas bawah order block internal. Filter zona discount opsional menolak entry di zona premium.
4. Stop loss berada di bawah low order block dikurangi `stop_buffer_atr` kali ATR. Take profit dihitung dari kelipatan `risk_reward`.
5. Setup dibatalkan jika: break swing bearish, CHoCH internal bearish, order block acuan setup termitigasi, usia order block melewati `max_order_block_age_bars`, atau harga close menyentuh atau melewati stop.
6. Posisi ditutup saat stop loss, take profit, partial take profit, trailing stop, CHoCH bearish swing, atau order block internal milik posisi sendiri termitigasi. Mitigasi order block milik setup lain tidak menutup posisi.
7. Durasi `max_order_block_age_bars`, `entry_order_ttl_bars`, dan `cooldown_bars_after_exit` dihitung per candle, jadi durasi waktunya berubah mengikuti timeframe aktif. Misalnya `max_order_block_age_bars = 96` berarti 24 jam pada timeframe 15 menit, tetapi 16 hari pada timeframe 4 jam.

Seluruh evaluasi memakai candle yang sudah tutup, sehingga tidak ada informasi masa depan yang bocor.

## 13. Rumus ukuran posisi

```
risiko_idr        = ekuitas x risk_percent / 100
biaya_per_unit    = harga_entry x fee_maker + harga_stop x fee_taker
kuantitas_kotor   = risiko_idr / (harga_entry - harga_stop + biaya_per_unit)
kuantitas         = pembulatan ke bawah kuantitas_kotor ke quantity_increment
nilai_order       = kuantitas x harga_entry
```

Order ditolak jika nilai di bawah `trade_min_base_currency`, kuantitas di bawah `trade_min_traded_currency`, atau dana melebihi saldo IDR bebas. Persentase risiko di atas `warn_risk_percent` memunculkan peringatan merah tanpa memblokir, dan total risiko terbuka di atas `max_total_open_risk_percent` memblokir order baru hanya jika `block_above_max_total_risk` bernilai benar.

## 14. Penghematan bandwidth

- Data pasar diambil dari satu kanal WebSocket ringkasan, bukan satu kanal per pair.
- Candle diambil bertahap berdasarkan penanda waktu terakhir pada cache, sehingga hanya candle baru yang diunduh.
- Jumlah pair aktif dibatasi `max_pairs` dan disaring berdasarkan volume 24 jam.
- Pair stablecoin terhadap IDR dibuang lebih dahulu, karena harganya menempel di kisaran sempit sehingga strukturnya hanya derau, sekaligus menghabiskan slot pair aktif yang seharusnya untuk koin bertren. Daftar basis yang dibuang: usdt, usdc, busd, tusd, dai, fdusd, usdd, pyusd, usde, usdp, gusd, usds, rlusd, dan idrt. Setel `exclude_stablecoins = false` bila ingin memindainya.
- Permintaan REST dibatasi pembatas laju, dengan prioritas untuk pair yang sedang diposisikan.
- Byte masuk dan keluar ditampilkan pada panel log.

## 15. Keamanan

- Kunci API hanya dibaca dari `INDODAX_API_KEY` dan `INDODAX_API_SECRET` pada lingkungan atau `.env`.
- Kunci disimpan pada tipe `Secret` dengan `zeroize`, tidak pernah ditulis ke log maupun basis data. Dashboard hanya menampilkan empat karakter pertama.
- Kunci hanya dibaca pada mode live. Mode paper dan backtest tidak menyentuh kredensial.
- Tidak ada `unwrap`, `expect`, atau `panic` pada jalur trading. Kesalahan diteruskan sebagai `Result` dan dicatat pada jurnal.
- Seluruh perhitungan uang memakai `rust_decimal`.
- Berhenti dengan rapi menuliskan status terakhir, melakukan checkpoint SQLite, dan menutup koneksi.

## 16. Pengujian

```bash
cargo test --workspace
```

Jumlah tes: 208 tes unit dan integrasi pada delapan crate, mencakup vektor tanda tangan resmi, paritas port SMC dengan dataset candle tetap, ukuran posisi, aturan strategi satu timeframe, perbandingan kunci order block posisi, penyimpanan SQLite, pemantauan posisi, statistik, serta pemformatan dashboard.

## 17. Lisensi dan atribusi

Kode ini dilisensikan di bawah **CC BY-NC-SA 4.0**. Modul `crates/smc` adalah port Rust dari indikator **Smart Money Concepts [LuxAlgo]** karya LuxAlgo, <https://id.tradingview.com/script/CnB3fSph-Smart-Money-Concepts-SMC-LuxAlgo/>, dengan lisensi CC BY-NC-SA 4.0, <https://creativecommons.org/licenses/by-nc-sa/4.0/>. Penggunaan komersial atas karya turunan memerlukan izin dari pemegang hak cipta asli. Atribusi juga tertulis pada berkas sumber `crates/smc/src/lib.rs`.

## 18. Pemecahan masalah

| Gejala | Sebab dan tindakan |
| --- | --- |
| `kunci API tidak ditemukan` | Isi `.env` dengan `INDODAX_API_KEY` dan `INDODAX_API_SECRET` |
| `mode live belum dikonfirmasi` | Tambahkan `--confirm-live` dan `INDODAX_LIVE_ACK=YA` |
| `berkas basis data milik mode lain` | Gunakan `data_dir` lain atau jalankan mode yang sesuai dengan berkas tersebut |
| Candle tidak bertambah | Periksa koneksi, kuota permintaan, dan pesan pada panel log |
| Dashboard tidak tampil | Pastikan terminal mendukung crossterm, atau gunakan `--headless` |
| `rust-lld: error: unknown argument '--reduce-memory-overheads'` | Argumen `--no-keep-memory` dan `--reduce-memory-overheads` hanya untuk GNU `ld`, sedangkan toolchain Anda memakai `rust-lld`. Hapus blok `[target.x86_64-unknown-linux-gnu]` beserta `rustflags` dari `.cargo/config.toml`, lalu jalankan ulang build |
| Build kehabisan memori | Setel `jobs = 1` pada `.cargo/config.toml`, pastikan `debug = 0`, atau build pada mesin dengan RAM 4 GB atau lebih |

## 19. Batasan dan hal yang belum terverifikasi

- Batas jumlah candle per permintaan `/tradingview/history_v2` tidak dinyatakan pada dokumentasi resmi. Pengamatan menunjukkan resolusi 15 menit mengembalikan paling banyak sekitar 865 candle walaupun rentang yang diminta lebih panjang, sedangkan resolusi 4 jam dapat mengembalikan lebih dari 2.400 candle. Bot menangani kedua perilaku dengan memotong 800 candle per permintaan dan melanjutkan dari candle terjauh yang diterima.
- Format kanal WebSocket privat dan nama kolom pembayaran mengikuti dokumentasi resmi, namun pengujian end-to-end dengan akun live belum dilakukan pada lingkungan pengembangan ini.
- Mode live memakai order pasar untuk keluar posisi karena dokumentasi tidak memastikan ketersediaan order stop di bursa. Pemantauan stop dilakukan oleh bot pada setiap candle tutup.
- Data backtest bergantung pada ketersediaan riwayat bursa. Semakin lama rentang, semakin lama proses unduh.

---

Dokumen pendukung: `studi-backtest-*.txt` dan `exports/*.csv` (hasil studi backtest), `checkpoint.md` pada direktori kerja (status pekerjaan).
