"""Open panel for the desktop shell.

pywebview filters NSOpenPanel with filename extensions. On current macOS those
extensions become dynamic UTIs, and a dynamic UTI never matches a real file, so
a click on a .pst or .ost does not become the selection. The panel then confirms
whatever file it restored, which is the last archive this app opened.
"""

from __future__ import annotations

import threading

from backend.app.api.macos_picker import (
    _enable_delegate,
    path_from_urls,
    run_open_panel,
    url_is_choosable,
)

__all__ = ["_enable_delegate", "path_from_urls", "pick_archive", "url_is_choosable"]


def pick_archive(*, appkit=None, call_after=None) -> str:
    """Show the open panel on the GUI thread and return the clicked archive path."""
    if appkit is None or call_after is None:
        import AppKit
        from PyObjCTools import AppHelper

        appkit = AppKit
        call_after = AppHelper.callAfter

    outcome: dict[str, object] = {"path": "", "error": None}
    done = threading.Semaphore(0)

    def show() -> None:
        try:
            outcome["path"] = run_open_panel(appkit=appkit, activate=False)
        except Exception as error:
            outcome["error"] = error
        finally:
            done.release()

    call_after(show)
    done.acquire()
    error = outcome.get("error")
    if isinstance(error, Exception):
        raise error
    return str(outcome.get("path") or "")
