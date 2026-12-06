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


def test_desktop_picker_does_nothing_before_the_window_exists(monkeypatch):
    import desktop.file_dialog as file_dialog
    from backend.app.api import routes

    monkeypatch.setitem(sys.modules, "webview", SimpleNamespace(windows=[]))
    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(file_dialog, "pick_archive", lambda: pytest.fail("panel opened with no window"))
    desktop._install_file_picker()

    assert routes._desktop_picker is not None
    assert routes._desktop_picker() == ""


def test_desktop_picker_returns_the_clicked_archive(monkeypatch):
    import desktop.file_dialog as file_dialog
    from backend.app.api import routes

    webview = SimpleNamespace(windows=[SimpleNamespace()])
    monkeypatch.setitem(sys.modules, "webview", webview)
    monkeypatch.setattr(desktop.sys, "platform", "darwin")
    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(file_dialog, "pick_archive", lambda: "/Volumes/Backup/external.pst")
    desktop._install_file_picker()

    assert routes._desktop_picker is not None
    assert routes._desktop_picker() == "/Volumes/Backup/external.pst"


class _Url:
    def __init__(self, name: str, path: str, directory: bool = False):
        self._name = name
        self._path = path
        self._directory = directory

    def lastPathComponent(self):
        return self._name

    def hasDirectoryPath(self):
        return self._directory

    def path(self):
        return self._path


class _Panel:
    def __init__(self, response: int, urls: list):
        self.response = response
        self.urls = urls
        self.delegate = None
        self.forbidden = []

    def setTitle_(self, _value):
        return None

    def setMessage_(self, _value):
        return None

    def setPrompt_(self, _value):
        return None

    def setCanChooseFiles_(self, _value):
        return None

    def setCanChooseDirectories_(self, _value):
        return None

    def setAllowsMultipleSelection_(self, _value):
        return None

    def setResolvesAliases_(self, _value):
        return None

    def setDelegate_(self, delegate):
        self.delegate = delegate

    def setAllowedFileTypes_(self, *_args):
        self.forbidden.append("allowedFileTypes")

    def setAllowedContentTypes_(self, *_args):
        self.forbidden.append("allowedContentTypes")

    def URLs(self):
        return self.urls

    def runModal(self):
        return self.response


def _appkit(panel: _Panel):
    class NSObject:
        @classmethod
        def alloc(cls):
            return cls()

        def init(self):
            return self

    class NSOpenPanel:
        @staticmethod
        def openPanel():
            return panel

    return SimpleNamespace(NSObject=NSObject, NSOpenPanel=NSOpenPanel, NSModalResponseOK=1)


def test_pick_archive_returns_the_clicked_file_not_a_restored_recent_one():
    from desktop.file_dialog import pick_archive

    external = _Url("external.pst", "/Volumes/Backup/external.pst")
    panel = _Panel(1, [external])

    def call_after(fn):
        fn()

    chosen = pick_archive(appkit=_appkit(panel), call_after=call_after)

    assert chosen == "/Volumes/Backup/external.pst"
    assert panel.forbidden == []
    assert panel.delegate.panel_shouldEnableURL_(None, external) is True
    assert panel.delegate.panel_shouldEnableURL_(None, _Url("notes.txt", "/tmp/notes.txt")) is False
    assert panel.delegate.panel_shouldEnableURL_(None, _Url("Backup", "/Volumes/Backup", directory=True)) is True


def test_pick_archive_returns_empty_when_cancelled():
    from desktop.file_dialog import pick_archive

    panel = _Panel(0, [_Url("recent.pst", "/Users/me/recent.pst")])

    def call_after(fn):
        fn()

    assert pick_archive(appkit=_appkit(panel), call_after=call_after) == ""


def test_archive_urls_match_by_extension_and_real_paths():
    from desktop.file_dialog import path_from_urls, url_is_choosable

    assert url_is_choosable(_Url("Mail.PST", "/Volumes/Backup/Mail.PST")) is True
    assert url_is_choosable(_Url("mailbox.ost", "/data/mailbox.ost")) is True
    assert url_is_choosable(_Url("archive.pst.bak", "/tmp/archive.pst.bak")) is False
    assert path_from_urls(None) == ""
    assert path_from_urls([]) == ""
    assert path_from_urls([_Url("external.pst", "/Volumes/Backup/external.pst")]) == (
        "/Volumes/Backup/external.pst"
    )


def test_appkit_delegate_enables_real_pst_urls():
    AppKit = pytest.importorskip("AppKit")
    from desktop.file_dialog import _enable_delegate

    delegate = _enable_delegate(AppKit.NSObject).alloc().init()
    pst = AppKit.NSURL.fileURLWithPath_("/Volumes/Backup/external.pst")
    text = AppKit.NSURL.fileURLWithPath_("/tmp/notes.txt")
    folder = AppKit.NSURL.fileURLWithPath_isDirectory_("/Volumes/Backup", True)

    assert bool(delegate.panel_shouldEnableURL_(None, pst)) is True
    assert bool(delegate.panel_shouldEnableURL_(None, text)) is False
    assert bool(delegate.panel_shouldEnableURL_(None, folder)) is True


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


def test_macos_picker_enables_symlinked_directories_and_activates(tmp_path):
    from backend.app.api.macos_picker import run_open_panel, url_is_choosable

    real_dir = tmp_path / "real_folder"
    real_dir.mkdir()
    link_dir = tmp_path / "link_folder"
    link_dir.symlink_to(real_dir)

    assert url_is_choosable(_Url("real_folder", str(real_dir), directory=True)) is True
    # Symlinks to directories can report hasDirectoryPath=False before resolution.
    assert url_is_choosable(_Url("link_folder", str(link_dir), directory=False)) is True
    assert url_is_choosable(_Url("archive.pst", str(tmp_path / "archive.pst"))) is True
    assert url_is_choosable(_Url("cache.OST", str(tmp_path / "cache.OST"))) is True
    assert url_is_choosable(_Url("readme.md", str(tmp_path / "readme.md"))) is False

    events: list[object] = []

    class RecordingPanel(_Panel):
        def orderFrontRegardless(self):
            events.append("orderFrontRegardless")

    class RecordingApp:
        def setActivationPolicy_(self, policy):
            events.append(("policy", policy))

        def activateIgnoringOtherApps_(self, flag):
            events.append(("activate", flag))

    class NSApplication:
        @staticmethod
        def sharedApplication():
            return RecordingApp()

    panel = RecordingPanel(1, [_Url("sample.pst", "/tmp/sample.pst")])
    appkit = _appkit(panel)
    appkit.NSApplication = NSApplication
    appkit.NSApplicationActivationPolicyAccessory = 1

    chosen = run_open_panel(appkit=appkit, activate=True)

    assert chosen == "/tmp/sample.pst"
    assert panel.forbidden == []
    assert events == [("policy", 1), ("activate", True), "orderFrontRegardless"]


def test_macos_web_pick_uses_appkit_subprocess_and_surfaces_errors(monkeypatch):
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes

    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(routes.platform, "system", lambda: "Darwin")
    monkeypatch.setattr(routes, "_has_macos_appkit", lambda: True)

    app = FastAPI()
    app.include_router(routes.router)
    client = TestClient(app)

    # Success
    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(
            returncode=0, stdout='{"path": "/tmp/picked.pst"}\n', stderr=""
        ),
    )
    ok = client.post("/api/pick")
    assert ok.status_code == 200
    assert ok.json() == {"path": "/tmp/picked.pst"}

    # Cancel
    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(returncode=0, stdout='{"path": ""}\n', stderr=""),
    )
    cancelled = client.post("/api/pick")
    assert cancelled.status_code == 200
    assert cancelled.json() == {"path": ""}

    # Failure surfaces HTTP 501 instead of silently returning ""
    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(returncode=1, stdout="", stderr="WindowServer error"),
    )
    failed = client.post("/api/pick")
    assert failed.status_code == 501
    assert "WindowServer error" in failed.json()["detail"]


def test_macos_osascript_fallback_distinguishes_cancel_from_error(monkeypatch):
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes

    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(routes.platform, "system", lambda: "Darwin")
    monkeypatch.setattr(routes, "_has_macos_appkit", lambda: False)
    monkeypatch.setattr(routes.shutil, "which", lambda name: "/usr/bin/osascript")

    app = FastAPI()
    app.include_router(routes.router)
    client = TestClient(app)

    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(returncode=0, stdout="/tmp/via-osa.pst\n", stderr=""),
    )
    assert client.post("/api/pick").json() == {"path": "/tmp/via-osa.pst"}

    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(
            returncode=1, stdout="", stderr="execution error: User canceled. (-128)"
        ),
    )
    cancelled = client.post("/api/pick")
    assert cancelled.status_code == 200
    assert cancelled.json() == {"path": ""}

    monkeypatch.setattr(
        routes.subprocess,
        "run",
        lambda *args, **kwargs: SimpleNamespace(
            returncode=1, stdout="", stderr="execution error: No user interaction allowed. (-1713)"
        ),
    )
    errored = client.post("/api/pick")
    assert errored.status_code == 501
    assert "-1713" in errored.json()["detail"]


def test_desktop_picker_uses_webview_dialog_outside_macos(monkeypatch):
    from backend.app.api import routes

    window = SimpleNamespace(create_file_dialog=lambda *args, **kwargs: ("C:\\mail\\work.pst",))
    webview = SimpleNamespace(OPEN_DIALOG=10, windows=[window])
    monkeypatch.setitem(sys.modules, "webview", webview)
    monkeypatch.setattr(routes, "_desktop_picker", None)
    monkeypatch.setattr(desktop.sys, "platform", "win32")

    desktop._install_file_picker()

    assert routes._desktop_picker is not None
    assert routes._desktop_picker() == "C:\\mail\\work.pst"


def test_open_route_accepts_quoted_and_trimmed_paths():
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes
    from backend.app.archives import ArchiveManager
    from backend.tests.conftest import BUNDLED_ARCHIVE

    manager = ArchiveManager()
    try:
        app = FastAPI()
        app.state.archives = manager
        app.include_router(routes.router)
        response = TestClient(app).post("/api/open", json={"path": f'  "{BUNDLED_ARCHIVE}"  '})
        assert response.status_code == 200
        assert response.json()["path"] == str(BUNDLED_ARCHIVE.resolve())
    finally:
        manager.close_all()
