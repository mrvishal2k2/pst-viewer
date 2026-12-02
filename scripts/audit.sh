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

# Keep the audit tool out of the pinned runtime set.
"$PY" -m pip install --quiet --upgrade pip-audit
echo "== Python (runtime)"
"$PY" -m pip_audit -r backend/requirements.txt
echo "== Python (development)"
"$PY" -m pip_audit -r backend/requirements-dev.txt

echo "== npm (frontend, including dev dependencies)"
# NODE_ENV=production makes npm omit dev dependencies unless asked explicitly.
npm --prefix frontend audit --include=dev --audit-level=high

echo "No known advisories."
