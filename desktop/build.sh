#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PY=".venv/bin/python"
if [[ ! -x "$PY" ]]; then
  PY=".venv/Scripts/python.exe"
fi
if [[ ! -x "$PY" ]]; then
  echo "No virtualenv found. Run ./scripts/setup.sh first." >&2
  exit 1
fi

"$PY" -m pip install -r backend/requirements.txt -r desktop/requirements.txt
npm ci --prefix frontend --include=dev
npm --prefix frontend run build
"$PY" -m PyInstaller --clean --noconfirm desktop/pst_viewer.spec

echo
echo "Built:"
echo "  dist/PST Viewer.app        (macOS)"
echo "  dist/PST Viewer/           (Windows/Linux folder build)"
