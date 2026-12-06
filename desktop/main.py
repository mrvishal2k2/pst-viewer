from __future__ import annotations

import argparse
import html
import os
import socket
import sys
import threading
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _wait_for_server(url: str, timeout: float = 40.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(f"{url}/api/health", timeout=1) as response:
                if response.status == 200:
                    return
        except OSError:
            time.sleep(0.15)
    raise RuntimeError("The local viewer did not start in time.")


def _start_server(port: int):
    import uvicorn

    from backend.app.main import app

    config = uvicorn.Config(
        app,
        host="127.0.0.1",
        port=port,
        log_level="warning",
        access_log=False,
    )
    server = uvicorn.Server(config)
    thread = threading.Thread(target=server.run, name="pst-viewer-http", daemon=True)
    thread.start()
    return server, thread


def _install_file_picker() -> None:
    """Route the web UI's "Browse…" button to a native open panel.

    The HTTP server answers on a worker thread. On macOS, the AppKit panel runs
    on the GUI thread without extension UTIs so .pst and .ost files remain
    selectable; other platforms use pywebview's dialog directly.
    """
    import webview

    from backend.app.api.routes import set_file_picker

    def picker() -> str:
        window = webview.windows[0] if webview.windows else None
        if window is None:
            return ""
        if sys.platform == "darwin":
            from desktop.file_dialog import pick_archive

            return pick_archive()
        selected = window.create_file_dialog(
            webview.OPEN_DIALOG,
            allow_multiple=False,
            file_types=("Outlook data file (*.pst;*.ost)", "All files (*.*)"),
        )
        if not selected:
            return ""
        return selected[0] if isinstance(selected, (list, tuple)) else str(selected)

    set_file_picker(picker)


def _arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="PST Viewer desktop")
    parser.add_argument("archive", nargs="?", help="PST/OST file to open")
    parser.add_argument("--port", type=int, default=0, help="HTTP port (default: random)")
    parser.add_argument("--headless", action="store_true", help="Start the server without a window")
    return parser.parse_args()


def main() -> int:
    args = _arguments()
    if args.archive:
        candidate = Path(args.archive).expanduser()
        # Preserve explicit invalid paths so the UI can show the startup error;
        # silently reopening a different archive would mislead the user.
        os.environ["PST_PATH"] = str(candidate.absolute())

    port = args.port or _free_port()
    url = f"http://127.0.0.1:{port}"
    server, thread = _start_server(port)

    try:
        _wait_for_server(url)
        if args.headless:
            print(url, flush=True)
            try:
                while thread.is_alive():
                    thread.join(timeout=1)
            except KeyboardInterrupt:
                pass
        else:
            import webview

            # Without native download handling, WKWebView navigates to PDF blobs
            # and replaces the reader with a document that has no app navigation.
            webview.settings["ALLOW_DOWNLOADS"] = True
            webview.create_window(
                "PST Viewer",
                url,
                width=1440,
                height=900,
                min_size=(900, 600),
                text_select=True,
                zoomable=True,
            )
            _install_file_picker()
            webview.start()
    except Exception as error:
        try:
            import webview
        except Exception:
            print(f"PST Viewer could not start: {error}", file=sys.stderr)
            return 1
        webview.create_window(
            "PST Viewer",
            html=(
                "<h2>PST Viewer could not start</h2>"
                f"<pre>{html.escape(str(error))}</pre>"
            ),
            width=640,
            height=320,
        )
        webview.start()
        return 1
    finally:
        server.should_exit = True
        thread.join(timeout=10)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
