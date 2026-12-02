#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PYTHON_BIN="${PYTHON:-}"
if [[ -z "$PYTHON_BIN" ]]; then
  for candidate in python3.12 python3.13 python3 python; do
    if command -v "$candidate" >/dev/null 2>&1; then
      PYTHON_BIN="$candidate"
      break
    fi
  done
fi

if [[ -z "$PYTHON_BIN" ]]; then
  echo "No Python interpreter found. Install Python 3.12 or 3.13." >&2
  exit 1
fi

rm -rf .venv
"$PYTHON_BIN" -m venv .venv
.venv/bin/python -m pip install --upgrade pip
.venv/bin/python -m pip install -r backend/requirements-dev.txt

# NODE_ENV=production makes npm omit devDependencies, so force them in.
npm ci --prefix frontend --include=dev
npm --prefix frontend run build

echo "Setup complete. Start the viewer with ./scripts/start.sh [path/to/file.pst]"
