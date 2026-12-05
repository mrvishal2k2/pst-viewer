import { useState } from "react";
import type { Folder, Overview } from "../types";
import {
  CalendarIcon,
  ChevronIcon,
  ContactIcon,
  FolderIcon,
  InboxIcon,
  MailIcon,
  MoonIcon,
  NoteIcon,
  SunIcon,
  TaskIcon,
} from "./Icons";

export type View =
  | { kind: "all" }
  | { kind: "unread" }
  | { kind: "mail"; folderId?: string }
  | { kind: "calendar" }
  | { kind: "contacts" }
  | { kind: "tasks" }
  | { kind: "notes" };

interface Props {
  archiveBusy?: boolean;
  archiveControls?: React.ReactNode;
  overview: Overview | null;
  view: View;
  hideEmpty: boolean;
  theme: "light" | "dark";
  onView: (view: View) => void;
  onToggleEmpty: () => void;
  onToggleTheme: () => void;
  onOpenFile: () => void;
}

function totalMessages(folder: Folder): number {
  return folder.message_count + folder.children.reduce((sum, child) => sum + totalMessages(child), 0);
}

export function Sidebar({
  overview,
  archiveControls,
  archiveBusy,
  view,
  hideEmpty,
  theme,
  onView,
  onToggleEmpty,
  onToggleTheme,
  onOpenFile,
}: Props) {
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const counts = overview?.status.counts ?? {};
  const mailCount = (counts.mail ?? 0) + (counts.meeting ?? 0);
  // Meeting requests are mail, not calendar entries, so the count matches the grid.
  const calendarCount = counts.appointment ?? 0;

  function toggle(id: string) {
    setCollapsed((current) => ({ ...current, [id]: !current[id] }));
  }

  function renderFolder(folder: Folder, depth: number) {
    const hidden = hideEmpty && totalMessages(folder) === 0;
    if (hidden) return null;
    const isOpen = !collapsed[folder.id];
    const active = view.kind === "mail" && view.folderId === folder.id;
    return (
      <div key={folder.id} className="folder-branch">
        <div
          className={`folder-row ${active ? "active" : ""}`}
          style={{ paddingLeft: 10 + depth * 14 }}
          role="treeitem"
          tabIndex={0}
          title={folder.path}
          aria-selected={active}
          aria-expanded={folder.children.length ? isOpen : undefined}
          onClick={() => onView({ kind: "mail", folderId: folder.id })}
          onKeyDown={(event) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              onView({ kind: "mail", folderId: folder.id });
            } else if (event.key === "ArrowRight" && isOpen === false) {
              toggle(folder.id);
            } else if (event.key === "ArrowLeft" && isOpen) {
              toggle(folder.id);
            }
          }}
        >
          {folder.children.length ? (
            <button
              type="button"
              className="folder-toggle"
              aria-label={isOpen ? "Collapse folder" : "Expand folder"}
              onClick={(event) => {
                event.stopPropagation();
                toggle(folder.id);
              }}
            >
              <ChevronIcon open={isOpen} size={14} />
            </button>
          ) : (
            <span className="folder-toggle spacer" />
          )}
          <FolderIcon size={15} className="folder-icon" />
          <span className="folder-name">{folder.name}</span>
          {folder.message_count > 0 ? (
            <span className="folder-count">{folder.message_count}</span>
          ) : null}
        </div>
        {isOpen
          ? folder.children
              .slice()
              .sort((a, b) => a.name.localeCompare(b.name))
              .map((child) => renderFolder(child, depth + 1))
          : null}
      </div>
    );
  }

  return (
    <aside className="sidebar">
      <div className="sidebar-top">
        <div className="brand">
          <span className="brand-mark">PST</span>
          <div className="brand-text">
            <strong>PST Viewer</strong>
            <span title={overview?.status.path ?? ""}>
              {overview?.status.name ?? "No file open"}
            </span>
          </div>
        </div>
        <button type="button" className="button compact" onClick={onOpenFile} disabled={archiveBusy}>
          Open file
        </button>
      </div>

      {overview?.status.indexing ? (
        <div className="index-banner">
          <div className="index-copy">
            <span>Reading archive…</span>
            <span>
              {overview.status.indexed.toLocaleString()} / {overview.status.total.toLocaleString()}
            </span>
          </div>
          <div className="progress">
            <div style={{ width: `${Math.round(overview.status.progress * 100)}%` }} />
          </div>
        </div>
      ) : null}

      {archiveControls}
      {overview?.status.password_protected ? <p className="archive-notice">Outlook password protection detected. This legacy flag does not encrypt the file; the parser reads it without a password.</p> : null}
      {overview?.status.error ? <p className="sidebar-error">{overview.status.error}</p> : null}

      <nav className="sidebar-section">
        <button
          type="button"
          className={`nav-row ${view.kind === "all" ? "active" : ""}`}
          title={`${(counts.threads ?? 0).toLocaleString()} conversations · ${mailCount.toLocaleString()} messages`}
          onClick={() => onView({ kind: "all" })}
        >
          <InboxIcon size={17} />
          <span>All mail</span>
          <em>{mailCount}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "unread" ? "active" : ""}`}
          onClick={() => onView({ kind: "unread" })}
        >
          <MailIcon size={17} />
          <span>Unread</span>
          <em>{counts.unread ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "calendar" ? "active" : ""}`}
          onClick={() => onView({ kind: "calendar" })}
        >
          <CalendarIcon size={17} />
          <span>Calendar</span>
          <em>{calendarCount}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "contacts" ? "active" : ""}`}
          onClick={() => onView({ kind: "contacts" })}
        >
          <ContactIcon size={17} />
          <span>Contacts</span>
          <em>{counts.contact ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "tasks" ? "active" : ""}`}
          onClick={() => onView({ kind: "tasks" })}
        >
          <TaskIcon size={17} />
          <span>Tasks</span>
          <em>{counts.task ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "notes" ? "active" : ""}`}
          onClick={() => onView({ kind: "notes" })}
        >
          <NoteIcon size={17} />
          <span>Notes</span>
          <em>{counts.note ?? 0}</em>
        </button>
      </nav>

      <div className="sidebar-heading">
        <span>Folders</span>
        <label className="toggle">
          <input type="checkbox" checked={hideEmpty} onChange={onToggleEmpty} />
          <span>Hide empty</span>
        </label>
      </div>

      <div className="folder-tree" role="tree" aria-label="Mail folders">
        {overview?.folders.length
          ? overview.folders
              .slice()
              .sort((a, b) => a.name.localeCompare(b.name))
              .map((folder) => renderFolder(folder, 0))
          : null}
        {!overview?.folders.length ? <p className="sidebar-hint">No archive open yet.</p> : null}
      </div>

      <div className="sidebar-footer">
        <button type="button" className="nav-row subtle" onClick={onToggleTheme}>
          {theme === "dark" ? <SunIcon size={17} /> : <MoonIcon size={17} />}
          <span>{theme === "dark" ? "Light mode" : "Dark mode"}</span>
        </button>
        {overview?.status.warnings ? (
          <p
            className="sidebar-hint"
            title={(overview.status.warning_samples ?? []).join("\n")}
          >
            {overview.status.warnings} read warnings; some content may be unavailable.
          </p>
        ) : null}
      </div>
    </aside>
  );
}
