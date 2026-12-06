from __future__ import annotations

import os
from contextlib import asynccontextmanager
from pathlib import Path

from fastapi import FastAPI, HTTPException, Request
from fastapi.responses import FileResponse, JSONResponse
from fastapi.staticfiles import StaticFiles

from .api.routes import router
from .archives import ArchiveManager
from .paths import data_dir
from .pst.errors import ArchiveOpenError
from .security import request_allowed

ROOT = Path(__file__).resolve().parents[2]
DIST = ROOT / "frontend" / "dist"
DATA = data_dir()


def _remembered_path() -> Path | None:
    env_path = os.environ.get("PST_PATH", "").strip()
    if env_path:
        return Path(env_path).expanduser()
    marker = DATA / "last_path"
    if marker.is_file():
        try:
            candidate = Path(marker.read_text(encoding="utf-8").strip()).expanduser()
            return candidate
        except OSError:
            return None
    return None


def _open_remembered(application: FastAPI) -> None:
    candidate = _remembered_path()
    if candidate is None:
        return
    try:
        application.state.archives.open(candidate)
    except ArchiveOpenError as error:
        application.state.archives.startup_error = error.detail()


@asynccontextmanager
async def lifespan(application: FastAPI):
    _open_remembered(application)
    try:
        yield
    finally:
        application.state.archives.close_all()


app = FastAPI(
    title="PST Viewer",
    docs_url="/api/docs",
    openapi_url="/api/openapi.json",
    lifespan=lifespan,
)


@app.middleware("http")
async def local_only(request: Request, call_next):
    if not request_allowed(
        request.headers.get("origin"),
        request.headers.get("host"),
        request.headers.get("sec-fetch-site"),
    ):
        return JSONResponse(
            {"detail": "Cross-origin requests are not allowed."}, status_code=403
        )
    response = await call_next(request)
    response.headers.setdefault("X-Content-Type-Options", "nosniff")
    response.headers.setdefault("Referrer-Policy", "no-referrer")
    response.headers.setdefault("X-Frame-Options", "SAMEORIGIN")
    response.headers.setdefault("Permissions-Policy", "camera=(), microphone=(), geolocation=()")
    response.headers.setdefault(
        "Content-Security-Policy",
        "default-src 'self'; "
        "script-src 'self'; "
        "style-src 'self' 'unsafe-inline'; "
        "img-src 'self' data: blob: http: https:; "
        "font-src 'self' data:; "
        "connect-src 'self'; "
        "frame-src 'self'; "
        "media-src 'self'; "
        "object-src 'none'; "
        "base-uri 'none'; "
        "form-action 'self'; "
        "frame-ancestors 'self'",
    )
    return response


app.state.archives = ArchiveManager()
app.state.archive = app.state.archives.empty
app.include_router(router)


if DIST.is_dir():
    assets = DIST / "assets"
    if assets.is_dir():
        app.mount("/assets", StaticFiles(directory=assets), name="assets")

    @app.get("/{full_path:path}", include_in_schema=False)
    def serve_spa(full_path: str) -> FileResponse:
        if full_path == "api" or full_path.startswith("api/"):
            raise HTTPException(status_code=404, detail="Not found")
        candidate = (DIST / full_path).resolve()
        if full_path and candidate.is_file() and DIST.resolve() in candidate.parents:
            return FileResponse(candidate)
        return FileResponse(DIST / "index.html")
