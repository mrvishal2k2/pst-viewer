#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PY=".venv/bin/python"
if [[ ! -x "$PY" ]]; then
  PY=".venv/Scripts/python.exe"
fi

if [[ ! -x "$PY" ]]; then
  ./scripts/setup.sh
fi

if [[ ! -f frontend/dist/index.html ]]; then
  npm ci --prefix frontend --include=dev
  npm --prefix frontend run build
fi

if [[ $# -gt 0 ]]; then
  export PST_PATH="$1"
fi

URL="http://127.0.0.1:${PORT:-8000}"
if [[ "${NO_OPEN:-0}" != "1" ]]; then
  (
    sleep 1.5
    if [[ "$(uname -s)" == "Darwin" ]]; then
      open "$URL"
    elif command -v xdg-open >/dev/null 2>&1; then
      xdg-open "$URL"
    elif command -v cmd.exe >/dev/null 2>&1; then
      cmd.exe /c start "" "$URL"
    fi
  ) >/dev/null 2>&1 &
fi

exec "$PY" -m uvicorn backend.app.main:app \
  --host 127.0.0.1 \
  --port "${PORT:-8000}"
