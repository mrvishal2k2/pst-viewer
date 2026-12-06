import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import type { Status } from "../types";
import { api } from "../api";
import { useFocusTrap } from "../lib/focus";
import { CloseIcon } from "./Icons";

interface Props {
  open: boolean;
  onClose: () => void;
  onOpened: (status: Status) => void;
  recent?: {path:string; name:string}[];
}

export function OpenDialog({ open, onClose, onOpened, recent = [] }: Props) {
  const [path, setPath] = useState("");
  const [mode, setMode] = useState<"idle" | "picking" | "opening">("idle");
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const held = useRef(false);
  const requestToken = useRef(0);
  const browseRef = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(open, dialogRef, browseRef);
  const locked = mode !== "idle";

  useEffect(() => {
    if (!open) return;
    setPath("");
    setError(null);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape" && !held.current) onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [open, onClose]);

  if (!open) return null;

  function hold(next: "picking" | "opening") {
    held.current = true;
    setMode(next);
  }

  function release() {
    held.current = false;
    setMode("idle");
  }

  function cancelOpening() {
    if (mode !== "opening") return;
    ++requestToken.current;
    api.cancelOpen?.();
    release();
    setError("Opening cancelled.");
  }

  async function openChosen(value: string) {
    const chosen = value.trim();
    if (!chosen || held.current) return;
    const token = ++requestToken.current;
    hold("opening");
    setError(null);
    setPath(chosen);
    try {
      const status = await api.open(chosen);
      if (token !== requestToken.current) return;
      onOpened(status);
      onClose();
    } catch (failure) {
      if (token !== requestToken.current) return;
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (token === requestToken.current) release();
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    await openChosen(path);
  }

  function droppedPath(dataTransfer: DataTransfer): { path: string; fallbackName: string } {
    const file = dataTransfer.files?.[0] as (File & { path?: string }) | undefined;
    if (file?.path) return { path: file.path, fallbackName: file.name };
    const uriList = dataTransfer.getData("text/uri-list");
    if (uriList) {
      for (const raw of uriList.split(/\r?\n/)) {
        const line = raw.trim();
        if (!line || line.startsWith("#")) continue;
        if (line.startsWith("file://")) {
          try {
            return { path: decodeURIComponent(new URL(line).pathname), fallbackName: file?.name ?? "" };
          } catch {
            /* ignore malformed URI */
          }
        }
      }
    }
    const plain = dataTransfer.getData("text/plain").trim();
    if (plain && /\.(pst|ost)$/i.test(plain)) {
      return { path: plain, fallbackName: file?.name ?? "" };
    }
    return { path: "", fallbackName: file?.name ?? "" };
  }

  function handleDrop(event: React.DragEvent<HTMLDivElement>) {
    event.preventDefault();
    setDragging(false);
    if (held.current) return;
    const { path: resolved, fallbackName } = droppedPath(event.dataTransfer);
    if (resolved) {
      void openChosen(resolved);
      return;
    }
    if (fallbackName) {
      setError(
        `Browser security hides full disk paths on drop — click Browse to open "${fallbackName}".`,
      );
    }
  }

  async function browse() {
    if (held.current) return;
    const token = ++requestToken.current;
    hold("picking");
    setError(null);
    try {
      const result = await api.pick();
      if (token !== requestToken.current) return;
      const chosen = result.path?.trim() ?? "";
      if (!chosen) return;
      setPath(chosen);
      setMode("opening");
      const status = await api.open(chosen);
      if (token !== requestToken.current) return;
      onOpened(status);
      onClose();
    } catch (failure) {
      if (token !== requestToken.current) return;
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (token === requestToken.current) release();
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onMouseDown={() => { if (!held.current) onClose(); }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && !held.current) onClose();
      }}
    >
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="open-dialog-title"
        ref={dialogRef}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="modal-header">
          <h2 id="open-dialog-title">Open an Outlook data file</h2>
          <button type="button" className="icon-button" onClick={onClose} disabled={locked} aria-label="Close">
            <CloseIcon />
          </button>
        </header>
        <form onSubmit={submit} className="modal-body">
          <div
            className={`open-dropzone ${dragging ? "dragging" : ""}`}
            onDragOver={(event) => {
              event.preventDefault();
              if (!locked) setDragging(true);
            }}
            onDragLeave={() => setDragging(false)}
            onDrop={handleDrop}
          >
            <div className="open-browse-cta">
              <button
                ref={browseRef}
                type="button"
                className="button primary"
                disabled={locked}
                aria-busy={mode === "picking"}
                onClick={browse}
              >
                {mode === "picking" ? "Choosing file…" : "Browse for .pst / .ost…"}
              </button>
            </div>
            <span className="open-drop-hint">Or drop an Outlook archive path here</span>
          </div>
          {recent.length ? (
            <div className="recent-archives">
              <span>Recent archives (click to select, double-click to open)</span>
              {recent.map((item) => (
                <button
                  type="button"
                  key={item.path}
                  className="recent-archive"
                  title={item.path}
                  aria-pressed={path === item.path}
                  disabled={locked}
                  onClick={() => setPath(item.path)}
                  onDoubleClick={() => void openChosen(item.path)}
                >
                  {item.name}
                  <small>{item.path}</small>
                </button>
              ))}
            </div>
          ) : null}
          <label className="field">
            <span>File path</span>
            <input
              ref={input}
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder="/path/to/archive.pst"
              disabled={locked}
              spellCheck={false}
            />
          </label>
          <p className="hint">
            The archive is read directly from disk and never uploaded. Extracted text is cached
            locally so the next launch is faster; remove the cache directory to delete it.
          </p>
          {error ? <p className="error-text" role="alert">{error}</p> : null}
          <div className="modal-actions">
            {mode === "opening" ? (
              <button type="button" className="button" onClick={cancelOpening}>
                Cancel
              </button>
            ) : null}
            <button
              type="submit"
              className="button primary"
              disabled={locked || !path.trim()}
              aria-busy={mode === "opening"}
            >
              {mode === "opening" ? "Opening…" : "Open"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
