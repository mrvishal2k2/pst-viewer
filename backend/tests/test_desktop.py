from __future__ import annotations

import sys
from types import SimpleNamespace

from desktop import main as desktop


def test_desktop_downloads_use_save_dialog_instead_of_navigating(monkeypatch):
    settings = {"ALLOW_DOWNLOADS": False}
    observed = []
    webview = SimpleNamespace(
        settings=settings,
        create_window=lambda *args, **kwargs: observed.append(settings["ALLOW_DOWNLOADS"]),
        start=lambda: None,
    )
    monkeypatch.setitem(sys.modules, "webview", webview)
    monkeypatch.setattr(
        desktop, "_arguments", lambda: SimpleNamespace(archive=None, port=8099, headless=False)
    )
    monkeypatch.setattr(
        desktop,
        "_start_server",
        lambda _: (SimpleNamespace(should_exit=False), SimpleNamespace(join=lambda **kwargs: None)),
    )
    monkeypatch.setattr(desktop, "_wait_for_server", lambda _: None)
    assert desktop.main() == 0
    assert observed == [True], (
        "Webview must enable native download handling before creating the reader window"
    )
