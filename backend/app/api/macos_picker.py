"""Shared macOS NSOpenPanel file picker for both desktop and web modes.

macOS treats ``.pst`` and ``.ost`` as dynamic UTIs when filtered by filename
extension, which prevents selecting files other than previously opened ones.
Using ``panel:shouldEnableURL:`` without ``allowedFileTypes`` or
``allowedContentTypes`` enables any readable ``.pst``/``.ost`` file and folder.
"""

from __future__ import annotations

import importlib
import json
import os
from typing import Any

_ARCHIVE_SUFFIXES = (".pst", ".ost")
_delegates: dict[type, Any] = {}


def url_is_choosable(url: object) -> bool:
    """Directories stay enabled for navigation; archives match by extension."""
    has_directory = getattr(url, "hasDirectoryPath", None)
    if callable(has_directory) and bool(has_directory()):
        return True
    path_reader = getattr(url, "path", None)
    raw_path = path_reader() if callable(path_reader) else ""
    if isinstance(raw_path, str) and raw_path and os.path.isdir(raw_path):
        return True
    last = getattr(url, "lastPathComponent", None)
    name = str(last() if callable(last) else "").strip()
    if not name and isinstance(raw_path, str) and raw_path:
        name = os.path.basename(raw_path)
    return name.casefold().endswith(_ARCHIVE_SUFFIXES)


def path_from_urls(urls: object) -> str:
    """Return the first selected URL path, or an empty string when none is chosen."""
    if urls is None:
        return ""
    try:
        count = len(urls)  # type: ignore[arg-type]
    except TypeError:
        return ""
    if count == 0:
        return ""
    url = urls[0]  # type: ignore[index]
    reader = getattr(url, "path", None)
    raw = reader() if callable(reader) else url
    if raw is None:
        return ""
    return str(raw).rstrip("\r\n").strip()


def _enable_delegate(nsobject: type) -> Any:
    existing = _delegates.get(nsobject)
    if existing is not None:
        return existing

    class PstOpenDelegate(nsobject):  # type: ignore[valid-type, misc]
        def panel_shouldEnableURL_(self, _sender: object, url: object) -> bool:
            try:
                return bool(url_is_choosable(url))
            except Exception:
                return True

    _delegates[nsobject] = PstOpenDelegate
    return PstOpenDelegate


def run_open_panel(*, appkit: Any = None, activate: bool = False) -> str:
    """Present NSOpenPanel on the current GUI thread and return the chosen path."""
    if appkit is None:
        appkit = importlib.import_module("AppKit")

    if activate:
        app = appkit.NSApplication.sharedApplication()
        policy = getattr(appkit, "NSApplicationActivationPolicyAccessory", None)
        if policy is not None and hasattr(app, "setActivationPolicy_"):
            app.setActivationPolicy_(policy)
        if hasattr(app, "activateIgnoringOtherApps_"):
            app.activateIgnoringOtherApps_(True)

    delegate = None
    try:
        panel = appkit.NSOpenPanel.openPanel()
        panel.setTitle_("Open an Outlook data file")
        panel.setMessage_("Select a .pst or .ost file.")
        panel.setPrompt_("Open")
        panel.setCanChooseFiles_(True)
        panel.setCanChooseDirectories_(False)
        panel.setAllowsMultipleSelection_(False)
        panel.setResolvesAliases_(True)
        # Never set allowedFileTypes / allowedContentTypes: .pst is a dynamic UTI,
        # and NSOpenPanel refuses to select files whose only UTI is dynamic.
        delegate = _enable_delegate(appkit.NSObject).alloc().init()
        panel.setDelegate_(delegate)
        if hasattr(panel, "orderFrontRegardless"):
            panel.orderFrontRegardless()
        response = panel.runModal()
        ok = int(getattr(appkit, "NSModalResponseOK", 1))
        if int(response) == ok:
            return path_from_urls(panel.URLs())
        return ""
    finally:
        # Keep the delegate alive through runModal(); AppKit holds a weak reference.
        del delegate


def main() -> int:
    chosen = run_open_panel(activate=True)
    print(json.dumps({"path": chosen}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
