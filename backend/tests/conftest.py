from __future__ import annotations

import os
import time
from pathlib import Path

import pytest

from backend.app.pst.reader import PstArchive

BUNDLED_ARCHIVE = Path(__file__).resolve().parent / "fixtures" / "libyal-outlook.pst"


def _archive_path() -> Path:
    override = os.environ.get("PST_PATH", "").strip()
    return Path(override).expanduser() if override else BUNDLED_ARCHIVE


@pytest.fixture(scope="session", autouse=True)
def isolated_data_dir(tmp_path_factory):
    """Keep cache/marker writes out of the checkout and out of user data."""
    previous = os.environ.get("PST_DATA_DIR")
    os.environ["PST_DATA_DIR"] = str(tmp_path_factory.mktemp("pst-data"))
    yield
    if previous is None:
        os.environ.pop("PST_DATA_DIR", None)
    else:
        os.environ["PST_DATA_DIR"] = previous


@pytest.fixture(scope="session")
def archive_file() -> Path:
    path = _archive_path()
    if not path.is_file():
        pytest.skip(f"{path} is not available; set PST_PATH to a .pst/.ost file")
    return path


@pytest.fixture(scope="session")
def uses_bundled_archive(archive_file: Path) -> bool:
    return archive_file.resolve() == BUNDLED_ARCHIVE.resolve()


@pytest.fixture(scope="session")
def archive(archive_file: Path) -> PstArchive:
    instance = PstArchive()
    instance.open(archive_file)
    instance.start_index()
    deadline = time.time() + 180
    while instance.status()["indexing"] and time.time() < deadline:
        time.sleep(0.05)
    assert not instance.status()["indexing"], "indexing did not finish in time"
    try:
        yield instance
    finally:
        instance.close()


@pytest.fixture()
def client(archive: PstArchive):
    from fastapi import FastAPI
    from fastapi.testclient import TestClient

    from backend.app.api import routes

    app = FastAPI()
    app.state.archive = archive
    app.include_router(routes.router)
    return TestClient(app)
