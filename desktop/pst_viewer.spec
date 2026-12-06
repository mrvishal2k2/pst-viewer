# -*- mode: python ; coding: utf-8 -*-
import sys
from pathlib import Path

from PyInstaller.utils.hooks import collect_data_files, collect_submodules

ROOT = Path(SPECPATH).resolve().parent
NAME = "PST Viewer"
ICON = str(ROOT / "desktop" / ("icon.icns" if sys.platform == "darwin" else "icon.ico"))

datas = [
    (str(ROOT / "frontend" / "dist"), "frontend/dist"),
    (str(ROOT / "LICENSE"), "."),
    (str(ROOT / "NOTICE"), "."),
    (str(ROOT / "licenses"), "licenses"),
    (str(ROOT / "backend" / "app" / "pst" / "fonts"), "backend/app/pst/fonts"),
]
datas += collect_data_files("webview")

hiddenimports = (
    collect_submodules("uvicorn")
    + collect_submodules("webview")
    + ["pypff", "backend.app.main"]
    + (["backend.app.api.macos_picker", "desktop.file_dialog"] if sys.platform == "darwin" else [])
)

a = Analysis(
    [str(ROOT / "desktop" / "main.py")],
    pathex=[str(ROOT)],
    binaries=[],
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=["tkinter", "pytest", "httpx2"],
    noarchive=False,
)

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name=NAME,
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=False,
    disable_windowed_traceback=False,
    argv_emulation=(sys.platform == "darwin"),
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
    icon=ICON,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    strip=False,
    upx=False,
    upx_exclude=[],
    name=NAME,
)

if sys.platform == "darwin":
    app = BUNDLE(
        coll,
        name=f"{NAME}.app",
        icon=ICON,
        bundle_identifier="ai.pstviewer.desktop",
        info_plist={
            "CFBundleName": NAME,
            "CFBundleDisplayName": NAME,
            "CFBundleShortVersionString": "0.1.0",
            "CFBundleVersion": "1",
            "LSMinimumSystemVersion": "11.0",
            "LSApplicationCategoryType": "public.app-category.productivity",
            "NSHighResolutionCapable": True,
            "NSAppleEventsUsageDescription": (
                "Used to open the system file picker for Outlook data files."
            ),
            "CFBundleDocumentTypes": [
                {
                    "CFBundleTypeName": "Outlook Data File",
                    "CFBundleTypeRole": "Viewer",
                    "CFBundleTypeExtensions": ["pst", "ost"],
                    "LSHandlerRank": "Alternate",
                }
            ],
        },
    )
