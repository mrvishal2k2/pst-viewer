from __future__ import annotations

import sys
from types import SimpleNamespace

import pytest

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


def test_desktop_picker_returns_the_selected_path(monkeypatch):
    from backend.app.api import routes

    window = SimpleNamespace(
        create_file_dialog=lambda *args, **kwargs: ["/tmp/archive.pst"]
    )
    webview = SimpleNamespace(OPEN_DIALOG=10, windows=[window])
    monkeypatch.setitem(sys.modules, "webview", webview)
    monkeypatch.setattr(routes, "_desktop_picker", None)

    desktop._install_file_picker()

    assert routes._desktop_picker is not None
    assert routes._desktop_picker() == "/tmp/archive.pst"


def test_desktop_picker_returns_empty_when_cancelled(monkeypatch):
    from backend.app.api import routes

    window = SimpleNamespace(create_file_dialog=lambda *args, **kwargs: None)
    webview = SimpleNamespace(OPEN_DIALOG=10, windows=[window])
    monkeypatch.setitem(sys.modules, "webview", webview)
    monkeypatch.setattr(routes, "_desktop_picker", None)

    desktop._install_file_picker()

    assert routes._desktop_picker is not None
    assert routes._desktop_picker() == ""


def test_macos_never_uses_tkinter_for_the_file_picker(monkeypatch):
    """Tk builds an NSWindow, which aborts the process off the main thread."""
    from backend.app.api import routes

    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(routes.platform, "system", lambda: "Darwin")
    monkeypatch.setattr(routes.shutil, "which", lambda name: "/usr/bin/osascript")
    monkeypatch.setattr(routes, "_pick_tkinter", lambda: pytest.fail("tkinter must not run here"))

    assert routes._available_picker() is routes._pick_native_dialog


def test_pick_route_reports_a_clear_error_without_a_picker(monkeypatch):
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes

    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(routes, "_available_picker", lambda: None)

    app = FastAPI()
    app.include_router(routes.router)
    response = TestClient(app).post("/api/pick")

    assert response.status_code == 501
    assert "type the file path" in response.json()["detail"].lower()


def test_pick_route_returns_the_desktop_selection(monkeypatch):
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes

    monkeypatch.setattr(routes, "_desktop_picker", lambda: "/tmp/archive.pst")

    app = FastAPI()
    app.include_router(routes.router)
    response = TestClient(app).post("/api/pick")

    assert response.status_code == 200
    assert response.json() == {"path": "/tmp/archive.pst"}
