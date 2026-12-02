import type { ArchiveSnapshot } from "../types";

interface Props {
  snapshot: ArchiveSnapshot | null;
  busy: boolean;
  error: string | null;
  onSwitch: (id: string) => void;
  onClose: (id: string) => void;
}

export function ArchiveSwitcher({ snapshot, busy, error, onSwitch, onClose }: Props) {
  return (
    <div className="archive-switcher" aria-busy={busy}>
      {snapshot?.archives.length ? (
        <>
          <label htmlFor="archive-select">Open archives ({snapshot.archives.length}/{snapshot.max_open})</label>
          <div className="archive-controls">
            <select id="archive-select" value={snapshot.active_id ?? ""} disabled={busy}
              onChange={(event) => onSwitch(event.target.value)}>
              {snapshot.archives.map((archive) => (
                <option key={archive.archive_id} value={archive.archive_id ?? ""}>
                  {archive.name} — {archive.path}
                </option>
              ))}
            </select>
            <button type="button" className="button compact" disabled={busy || !snapshot.active_id}
              onClick={() => snapshot.active_id && onClose(snapshot.active_id)} title="Close this archive">
              Close
            </button>
          </div>
        </>
      ) : null}
      {busy ? <p className="hint" role="status">Updating archives…</p> : null}
      {error ? <p className="error-text" role="alert">{error}</p> : null}
      {snapshot?.startup_error ? <p className="error-text" role="alert">{snapshot.startup_error.message}</p> : null}
    </div>
  );
}
