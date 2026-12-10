#!/usr/bin/env bash
set -euo pipefail

BIN="./target/release/indodax-smc-bot"
CONFIG="config.toml"
PAIRS="btcidr,ethidr,solidr,xrpidr,adaidr"
OUT="studi-backtest-$(date +%Y%m%d-%H%M).txt"

if [ ! -x "$BIN" ]; then
  echo "biner $BIN tidak ditemukan. Jalankan dulu: ./build.sh cargo build --release"
  exit 1
fi

jalankan() {
  local nama="$1" dari="$2" sampai="$3"
  echo "=================================================="
  echo "REZIM: $nama  ($dari sampai $sampai)"
  echo "PAIR : $PAIRS"
  echo "=================================================="
  "$BIN" --config "$CONFIG" --mode backtest --symbols "$PAIRS" --from "$dari" --to "$sampai" --export-csv
  echo
}

{
  echo "Studi backtest SMC Indodax"
  echo "Dijalankan: $(date)"
  echo "Pair      : $PAIRS"
  echo
  jalankan "bull awal 2024" 2024-01-01 2024-03-31
  jalankan "koreksi 2024" 2024-04-01 2024-06-30
  jalankan "menyamping 2024" 2024-07-01 2024-09-30
  jalankan "bull akhir 2024" 2024-10-01 2024-12-31
} 2>&1 | tee "$OUT"

echo
echo "Selesai. Simpan berkas ini dan kirimkan isinya: $OUT"
echo "Berkas CSV transaksi ada di: exports/"
