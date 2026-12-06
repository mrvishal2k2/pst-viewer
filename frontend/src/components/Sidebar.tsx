import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { Folder, Overview } from "../types";
import {
  CalendarIcon,
  ChevronIcon,
  CloseIcon,
  ContactIcon,
  FolderIcon,
  HelpIcon,
  InboxIcon,
  InfoIcon,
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
  sidebarRef?: RefObject<HTMLElement | null>;
  onView: (view: View) => void;
  onToggleEmpty: () => void;
  onToggleTheme: () => void;
  onOpenFile: () => void;
  onCloseNav?: () => void;
  onOpenHelp?: () => void;
  onOpenWarnings?: () => void;
}

function totalMessages(folder: Folder): number {
  return folder.message_count + folder.children.reduce((sum, child) => sum + totalMessages(child), 0);
}

interface VisibleNode {
  id: string;
  parentId: string | null;
  firstChildId: string | null;
  hasVisibleChildren: boolean;
}

export function Sidebar({
  overview,
  archiveControls,
  archiveBusy,
  view,
  hideEmpty,
  theme,
  sidebarRef,
  onView,
  onToggleEmpty,
  onToggleTheme,
  onOpenFile,
  onCloseNav,
  onOpenHelp,
  onOpenWarnings,
}: Props) {
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [dismissedNotice, setDismissedNotice] = useState<string | null>(null);
  const treeItemRefs = useRef(new Map<string, HTMLDivElement>());

  const archiveKey = overview?.status.archive_id ?? overview?.status.path ?? "";
  useEffect(() => {
    void archiveKey;
    setCollapsed({});
    setFocusedId(null);
  }, [archiveKey]);

  const counts = overview?.status.counts ?? {};
  const mailCount = (counts.mail ?? 0) + (counts.meeting ?? 0);
  // Meeting requests are mail, not calendar entries, so the count matches the grid.
  const calendarCount = counts.appointment ?? 0;

  function toggle(id: string) {
    setCollapsed((current) => ({ ...current, [id]: !current[id] }));
  }

  const rootFolders = useMemo(
    () => (overview?.folders ?? []).slice().sort((a, b) => a.name.localeCompare(b.name)),
    [overview?.folders],
  );

  const visibleNodes = useMemo(() => {
    const nodes: VisibleNode[] = [];
    const byId = new Map<string, VisibleNode>();
    function walk(folder: Folder, parentId: string | null) {
      if (hideEmpty && totalMessages(folder) === 0) return;
      const sortedChildren = folder.children.slice().sort((a, b) => a.name.localeCompare(b.name));
      const visibleChildren = sortedChildren.filter((child) => !(hideEmpty && totalMessages(child) === 0));
      const isOpen = !collapsed[folder.id];
      const node: VisibleNode = {
        id: folder.id,
        parentId,
        firstChildId: visibleChildren[0]?.id ?? null,
        hasVisibleChildren: visibleChildren.length > 0,
      };
      nodes.push(node);
      byId.set(folder.id, node);
      if (isOpen) {
        for (const child of visibleChildren) walk(child, folder.id);
      }
    }
    for (const root of rootFolders) walk(root, null);
    return { nodes, byId };
  }, [rootFolders, hideEmpty, collapsed]);

  const activeFocusId =
    (focusedId && visibleNodes.byId.has(focusedId) ? focusedId : null) ??
    (view.kind === "mail" && view.folderId && visibleNodes.byId.has(view.folderId) ? view.folderId : null) ??
    visibleNodes.nodes[0]?.id ??
    null;

  function focusNode(id: string) {
    setFocusedId(id);
    window.requestAnimationFrame(() => treeItemRefs.current.get(id)?.focus());
  }

  function renderFolder(folder: Folder, depth: number) {
    const subtree = totalMessages(folder);
    const hidden = hideEmpty && subtree === 0;
    if (hidden) return null;
    const isOpen = !collapsed[folder.id];
    const active = view.kind === "mail" && view.folderId === folder.id;
    const sortedChildren = folder.children.slice().sort((a, b) => a.name.localeCompare(b.name));
    const visibleChildren = sortedChildren.filter((child) => !(hideEmpty && totalMessages(child) === 0));
    const nodeMeta = visibleNodes.byId.get(folder.id);

    return (
      <div key={folder.id} className="folder-branch">
        <div
          ref={(element) => {
            if (element) treeItemRefs.current.set(folder.id, element);
            else treeItemRefs.current.delete(folder.id);
          }}
          className={`folder-row ${active ? "active" : ""}`}
          style={{ paddingLeft: 10 + depth * 14 }}
          role="treeitem"
          tabIndex={activeFocusId === folder.id ? 0 : -1}
          title={folder.path}
          aria-selected={active}
          aria-expanded={visibleChildren.length ? isOpen : undefined}
          onFocus={() => setFocusedId(folder.id)}
          onClick={() => {
            setFocusedId(folder.id);
            onView({ kind: "mail", folderId: folder.id });
          }}
          onKeyDown={(event) => {
            const index = visibleNodes.nodes.findIndex((item) => item.id === folder.id);
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              event.stopPropagation();
              onView({ kind: "mail", folderId: folder.id });
            } else if (event.key === "ArrowDown") {
              event.preventDefault();
              event.stopPropagation();
              const next = visibleNodes.nodes[Math.min(visibleNodes.nodes.length - 1, index + 1)];
              if (next) focusNode(next.id);
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              event.stopPropagation();
              const prev = visibleNodes.nodes[Math.max(0, index - 1)];
              if (prev) focusNode(prev.id);
            } else if (event.key === "Home") {
              event.preventDefault();
              event.stopPropagation();
              if (visibleNodes.nodes[0]) focusNode(visibleNodes.nodes[0].id);
            } else if (event.key === "End") {
              event.preventDefault();
              event.stopPropagation();
              const last = visibleNodes.nodes[visibleNodes.nodes.length - 1];
              if (last) focusNode(last.id);
            } else if (event.key === "ArrowRight") {
              event.preventDefault();
              event.stopPropagation();
              if (visibleChildren.length && !isOpen) {
                toggle(folder.id);
              } else if (visibleChildren.length && isOpen && nodeMeta?.firstChildId) {
                focusNode(nodeMeta.firstChildId);
              }
            } else if (event.key === "ArrowLeft") {
              event.preventDefault();
              event.stopPropagation();
              if (visibleChildren.length && isOpen) {
                toggle(folder.id);
              } else if (nodeMeta?.parentId) {
                focusNode(nodeMeta.parentId);
              }
            }
          }}
        >
          {visibleChildren.length ? (
            <button
              type="button"
              tabIndex={-1}
              aria-hidden="true"
              className="folder-toggle"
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
          ) : subtree > 0 ? (
            <span className="folder-count subtree" title={`${subtree.toLocaleString()} items in subfolders`}>
              {subtree}
            </span>
          ) : null}
        </div>
        {isOpen && visibleChildren.length ? (
          <div role="group">
            {sortedChildren.map((child) => renderFolder(child, depth + 1))}
          </div>
        ) : null}
      </div>
    );
  }

  const showPasswordCallout = Boolean(
    overview?.status.password_protected && dismissedNotice !== archiveKey,
  );
  const progressPercent = Math.round((overview?.status.progress ?? 0) * 100);

  return (
    <aside className="sidebar" ref={sidebarRef}>
      <div className="sidebar-top">
        <div className="brand-row">
          <div className="brand">
            <span className="brand-mark">PST</span>
            <div className="brand-text">
              <strong>PST Viewer</strong>
              <span title={overview?.status.path ?? ""}>
                {overview?.status.open ? "Read-only local viewer" : "No file open"}
              </span>
            </div>
          </div>
          {onCloseNav ? (
            <button
              type="button"
              className="icon-button small mobile-nav-close"
              onClick={onCloseNav}
              aria-label="Close navigation"
            >
              <CloseIcon size={16} />
            </button>
          ) : null}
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
          <div
            className="progress"
            role="progressbar"
            aria-valuenow={progressPercent}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-label="Archive indexing progress"
          >
            <div style={{ width: `${progressPercent}%` }} />
          </div>
        </div>
      ) : null}

      {archiveControls}
      {overview?.status.open ? (
        <div className="archive-meta">
          <span className="archive-pill">{overview.status.total.toLocaleString()} items</span>
          {overview.status.cached ? <span className="archive-pill">Cached</span> : null}
          {overview.status.encryption && overview.status.encryption !== "none" ? (
            <span className="archive-pill">
              {overview.status.encryption === "high" ? "High encryption" : "Compressible"}
            </span>
          ) : null}
        </div>
      ) : null}
      {showPasswordCallout ? (
        <div className="archive-callout" role="note">
          <InfoIcon size={15} />
          <p className="archive-notice">
            Outlook password flag detected — this older option locks Outlook&apos;s UI without
            encrypting file contents, so PST Viewer reads it locally.
          </p>
          <button
            type="button"
            className="icon-button small"
            onClick={() => setDismissedNotice(archiveKey)}
            aria-label="Dismiss password flag notice"
          >
            <CloseIcon size={13} />
          </button>
        </div>
      ) : null}
      {overview?.status.error ? <p className="sidebar-error">{overview.status.error}</p> : null}

      <nav className="sidebar-section" aria-label="Archive views">
        <button
          type="button"
          className={`nav-row ${view.kind === "all" ? "active" : ""}`}
          aria-current={view.kind === "all" ? "page" : undefined}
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
          aria-current={view.kind === "unread" ? "page" : undefined}
          onClick={() => onView({ kind: "unread" })}
        >
          <MailIcon size={17} />
          <span>Unread</span>
          <em>{counts.unread ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "calendar" ? "active" : ""}`}
          aria-current={view.kind === "calendar" ? "page" : undefined}
          onClick={() => onView({ kind: "calendar" })}
        >
          <CalendarIcon size={17} />
          <span>Calendar</span>
          <em>{calendarCount}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "contacts" ? "active" : ""}`}
          aria-current={view.kind === "contacts" ? "page" : undefined}
          onClick={() => onView({ kind: "contacts" })}
        >
          <ContactIcon size={17} />
          <span>Contacts</span>
          <em>{counts.contact ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "tasks" ? "active" : ""}`}
          aria-current={view.kind === "tasks" ? "page" : undefined}
          onClick={() => onView({ kind: "tasks" })}
        >
          <TaskIcon size={17} />
          <span>Tasks</span>
          <em>{counts.task ?? 0}</em>
        </button>
        <button
          type="button"
          className={`nav-row ${view.kind === "notes" ? "active" : ""}`}
          aria-current={view.kind === "notes" ? "page" : undefined}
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
        {rootFolders.length ? rootFolders.map((folder) => renderFolder(folder, 0)) : null}
        {!overview?.folders.length ? <p className="sidebar-hint">No archive open yet.</p> : null}
      </div>

      <div className="sidebar-footer">
        <button type="button" className="nav-row subtle" onClick={onToggleTheme}>
          {theme === "dark" ? <SunIcon size={17} /> : <MoonIcon size={17} />}
          <span>{theme === "dark" ? "Light mode" : "Dark mode"}</span>
        </button>
        {onOpenHelp ? (
          <button type="button" className="nav-row subtle" onClick={onOpenHelp}>
            <HelpIcon size={17} />
            <span>Shortcuts &amp; help</span>
          </button>
        ) : null}
        {overview?.status.warnings ? (
          <button
            type="button"
            className="sidebar-warnings-btn"
            onClick={onOpenWarnings}
            title={(overview.status.warning_samples ?? []).join("\n")}
          >
            {overview.status.warnings} read warnings — inspect
          </button>
        ) : null}
      </div>
    </aside>
  );
}
