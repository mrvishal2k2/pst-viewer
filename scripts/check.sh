#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PY=".venv/bin/python"
if [[ ! -x "$PY" ]]; then
  PY=".venv/Scripts/python.exe"
fi

"$PY" -m ruff check backend
"$PY" -m mypy backend/app
"$PY" -m pytest backend/tests -q --cov=backend/app --cov-report=term --cov-fail-under=75
"$PY" -m compileall -q backend/app desktop
npm --prefix frontend run lint
npm --prefix frontend run typecheck
npm --prefix frontend run test
npm --prefix frontend run build

echo "All checks passed."
