#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export TMPDIR="$ROOT/.buildtmp"
export RUSTFMT_CONFIG_FILE="$ROOT/rustfmt.toml"
mkdir -p "$TMPDIR"
exec "$@"
