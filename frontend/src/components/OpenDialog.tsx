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
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(open, dialogRef);

  useEffect(() => {
    if (!open) return;
    setError(null);
    const timer = window.setTimeout(() => input.current?.focus(), 30);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape" && !busy) onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [open, onClose, busy]);

  if (!open) return null;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!path.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      const status = await api.open(path.trim());
      onOpened(status);
      onClose();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  async function browse() {
    setError(null);
    try {
      const result = await api.pick();
      if (result.path) setPath(result.path);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onMouseDown={() => { if (!busy) onClose(); }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && !busy) onClose();
      }}
    >
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-label="Open an Outlook data file"
        ref={dialogRef}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="modal-header">
          <h2>Open an Outlook data file</h2>
          <button type="button" className="icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            <CloseIcon />
          </button>
        </header>
        <form onSubmit={submit} className="modal-body">
          <label className="field">
            <span>File path</span>
            <input
              ref={input}
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder="/path/to/archive.pst"
              disabled={busy}
              spellCheck={false}
            />
          </label>
          {recent.length ? <div className="recent-archives"><span>Recent archives</span>{recent.map((item) => (
            <button type="button" key={item.path} className="recent-archive" title={item.path}
              disabled={busy} onClick={() => setPath(item.path)}>{item.name}<small>{item.path}</small></button>
          ))}</div> : null}
          <p className="hint">
            The archive is read directly from disk and never uploaded. Extracted text is cached
            locally so the next launch is faster; remove the cache directory to delete it.
          </p>
          {error ? <p className="error-text" role="alert">{error}</p> : null}
          <div className="modal-actions">
            <button type="button" className="button" disabled={busy} onClick={browse}>
              Browse…
            </button>
            <button type="submit" className="button primary" disabled={busy || !path.trim()}>
              {busy ? "Opening…" : "Open"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
