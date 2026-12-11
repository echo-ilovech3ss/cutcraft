#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
export CUTCRAFT_ROOT="$ROOT"

echo "Starting CutCraft from $ROOT ..."
(sleep 1.5 && open "http://127.0.0.1:8420" >/dev/null 2>&1 || true) &
exec "$ROOT/cutcraft-backend"
