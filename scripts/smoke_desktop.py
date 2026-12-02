#!/usr/bin/env python3
"""Exercise the actual source/frozen server with a public fixture and disposable data.

Usage: python scripts/smoke_desktop.py 'dist/PST Viewer.app/Contents/MacOS/PST Viewer'
       python scripts/smoke_desktop.py .venv/bin/python desktop/main.py
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    root = Path(__file__).resolve().parents[1]
    fixture = root / "backend/tests/fixtures/libyal-outlook.pst"
    before = hashlib.sha256(fixture.read_bytes()).hexdigest()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    with (
        tempfile.TemporaryDirectory(prefix="pst-smoke-") as directory,
        tempfile.TemporaryFile() as log,
    ):
        data = Path(directory)
        environment = {**os.environ, "PST_DATA_DIR": str(data / "data"), "PST_PATH": str(fixture)}
        process = subprocess.Popen(
            [*sys.argv[1:], "--headless", "--port", str(port)],
            env=environment,
            stdout=log,
            stderr=log,
        )

        def request(path, method="GET", payload=None):
            content = json.dumps(payload).encode() if payload is not None else None
            req = urllib.request.Request(
                base + path, content, method=method, headers={"Content-Type": "application/json"}
            )
            with urllib.request.urlopen(req, timeout=20) as response:
                raw = response.read()
                return (
                    json.loads(raw)
                    if response.headers.get_content_type() == "application/json"
                    else raw
                )

        try:
            deadline = time.monotonic() + 90
            while True:
                if process.poll() is not None:
                    raise RuntimeError("Packaged process exited before startup")
                try:
                    status = request("/api/status")
                    if status["open"] and not status["indexing"]:
                        break
                except (OSError, ValueError):
                    pass
                if time.monotonic() >= deadline:
                    raise RuntimeError("Timed out waiting for the archive index")
                time.sleep(0.2)
            assert status["counts"]["all"] == 2, status
            first = status["archive_id"]
            original_query = "?archive_id=" + first
            record = request("/api/messages" + original_query)["items"][0]
            for path in [f"/api/messages/{record['id']}/pdf", "/api/export?format=pdf"]:
                separator = "&" if "?" in path else "?"
                pdf = request(path + separator + "archive_id=" + first)
                assert pdf.startswith(b"%PDF-"), path
                assert len(pdf) > 10_000, "Expected embedded fonts in PDF"
            copy = data / "second.ost"
            shutil.copyfile(fixture, copy)
            second = request("/api/open", "POST", {"path": str(copy)})["archive_id"]
            assert first != second
            assert request("/api/status" + original_query)["archive_id"] == first
            bad = data / "damaged.pst"
            bad.write_bytes(b"bad file")
            try:
                request("/api/open", "POST", {"path": str(bad)})
                raise AssertionError("Damaged file was accepted")
            except urllib.error.HTTPError as error:
                assert error.code == 422
            assert request("/api/archives")["active_id"] == second
            request(f"/api/archives/{first}/activate", "POST")
            assert request("/api/status")["archive_id"] == first
            request(f"/api/archives/{second}", "DELETE")
            try:
                request("/api/status?archive_id=" + second)
                raise AssertionError("Closed session was readable")
            except urllib.error.HTTPError as error:
                assert error.code == 404
            assert hashlib.sha256(fixture.read_bytes()).hexdigest() == before
            print(
                "Smoke passed: indexing, embedded-font PDFs, isolated archives, switching, damaged-file errors, close, source unchanged."
            )
        except BaseException:
            log.seek(0)
            print(log.read().decode(errors="replace")[-6000:], file=sys.stderr)
            raise
        finally:
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    main()
