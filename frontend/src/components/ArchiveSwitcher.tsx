import type { ArchiveSnapshot } from "../types";

interface Props {
  snapshot: ArchiveSnapshot | null;
  busy: boolean;
  error: string | null;
  onSwitch: (id: string) => void;
  onClose: (id: string) => void;
}

function parentSegment(path: string): string {
  const parts = path.split(/[/\\]/).filter(Boolean);
  return parts.length >= 2 ? parts[parts.length - 2] : "";
}

export function ArchiveSwitcher({ snapshot, busy, error, onSwitch, onClose }: Props) {
  const archives = snapshot?.archives ?? [];
  if (!archives.length && !busy && !error && !snapshot?.startup_error) {
    return null;
  }

  const nameCounts = new Map<string, number>();
  for (const archive of archives) {
    const label = archive.name ?? archive.path ?? "Archive";
    nameCounts.set(label, (nameCounts.get(label) ?? 0) + 1);
  }
  const activeArchive = archives.find((item) => item.archive_id === snapshot?.active_id);

  return (
    <div className="archive-switcher" aria-busy={busy}>
      {archives.length ? (
        <>
          <label htmlFor="archive-select">
            Open archives ({archives.length}/{snapshot?.max_open ?? 5})
          </label>
          <div className="archive-controls">
            <select
              id="archive-select"
              value={snapshot?.active_id ?? ""}
              disabled={busy}
              title={activeArchive?.path ?? ""}
              onChange={(event) => onSwitch(event.target.value)}
            >
              {archives.map((archive) => {
                const name = archive.name ?? archive.path ?? "Archive";
                const dup = (nameCounts.get(name) ?? 0) > 1;
                const parent = dup && archive.path ? parentSegment(archive.path) : "";
                return (
                  <option
                    key={archive.archive_id}
                    value={archive.archive_id ?? ""}
                    title={archive.path ?? name}
                  >
                    {parent ? `${name} (${parent})` : name}
                  </option>
                );
              })}
            </select>
            <button
              type="button"
              className="button compact"
              disabled={busy || !snapshot?.active_id}
              onClick={() => snapshot?.active_id && onClose(snapshot.active_id)}
              title="Close active archive"
            >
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
