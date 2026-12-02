from __future__ import annotations

import contextlib
import os
import sys
from pathlib import Path

APP_NAME = "PST Viewer"


def data_dir() -> Path:
    """Writable application data: repo ``data/`` in dev, a user directory when frozen."""
    override = os.environ.get("PST_DATA_DIR")
    if override:
        directory = Path(override).expanduser()
    elif getattr(sys, "frozen", False):
        if sys.platform == "darwin":
            directory = Path.home() / "Library" / "Application Support" / APP_NAME
        elif os.name == "nt":
            base = Path(os.environ.get("APPDATA") or Path.home())
            directory = base / APP_NAME
        else:
            base = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share")
            directory = base / "pst-viewer"
    else:
        directory = Path(__file__).resolve().parents[2] / "data"
    directory.mkdir(parents=True, exist_ok=True)
    protect_dir(directory)
    return directory


def protect_file(path: Path) -> None:
    """Restrict a data file to the current user where the platform supports it."""
    with contextlib.suppress(OSError):
        path.chmod(0o600)


def protect_dir(path: Path) -> None:
    """Restrict a data directory to the current user where the platform supports it."""
    with contextlib.suppress(OSError):
        path.chmod(0o700)
