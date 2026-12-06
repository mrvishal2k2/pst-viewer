import type { PointerEvent as ReactPointerEvent } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArchiveApiContext, createApi, api as rootApi, useArchiveApi } from "./api";
import { ArchiveSwitcher } from "./components/ArchiveSwitcher";
import { Calendar } from "./components/Calendar";
import { EmptyState } from "./components/EmptyState";
import { ExportDialog } from "./components/ExportDialog";
import { CloseIcon, MenuIcon, RefreshIcon, SearchIcon } from "./components/Icons";
import { ShortcutsModal, WarningsModal } from "./components/InfoModals";
import { ItemList } from "./components/ItemList";
import { OpenDialog } from "./components/OpenDialog";
import { Reader } from "./components/Reader";
import { Sidebar, type View } from "./components/Sidebar";
import { ThreadList } from "./components/ThreadList";
import { useFocusTrap } from "./lib/focus";
import { localDayEnd, localDayStart } from "./lib/format";
import type { ArchiveSnapshot, Folder, MessageDetail, MessageSummary, Overview, Status, ThreadSummary } from "./types";

type Selection =
  | { type: "thread"; key: string; title: string }
  | { type: "message"; id: string; title: string }
  | null;

type ItemViewKind = "appointment" | "contact" | "task" | "note";

type SortOrder = "newest" | "oldest" | "largest";

interface SavedWorkspaceState {
  view: View;
  search: string;
  unreadOnly: boolean;
  attachmentsOnly: boolean;
  dateFrom: string;
  dateTo: string;
  sort: SortOrder;
}

const LIST_PAGE = 500;
const CALENDAR_LIMIT = 2000;

/** Keep the list pane usable but never let it crowd out the reader. */
const LIST_MIN = 26;
const LIST_MAX = 65;

function clampWidth(percent: number): number {
  return Math.min(LIST_MAX, Math.max(LIST_MIN, Math.round(percent)));
}

const ITEM_VIEWS: Record<string, { kind: string; title: string }> = {
  // Meeting requests and responses are messages about an event, not events, so
  // the calendar asks for appointments only and does not duplicate the grid.
  calendar: { kind: "appointment", title: "Calendar" },
  contacts: { kind: "contact", title: "Contacts" },
  tasks: { kind: "task", title: "Tasks" },
  notes: { kind: "note", title: "Notes" },
};

function useDebounced<T>(value: T, delay = 220): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setDebounced(value), delay);
    return () => window.clearTimeout(timer);
  }, [value, delay]);
  return debounced;
}

function findFolder(folders: Overview["folders"], id: string | undefined): string | null {
  return findFolderRecord(folders, id)?.name ?? null;
}

function findFolderRecord(folders: Folder[], id: string | undefined): Folder | null {
  if (!id) return null;
  for (const folder of folders) {
    if (folder.id === id) return folder;
    const nested = findFolderRecord(folder.children, id);
    if (nested) return nested;
  }
  return null;
}

export default function App() {
  const [snapshot, setSnapshot] = useState<ArchiveSnapshot | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [dialog, setDialog] = useState(false);
  const [retry, setRetry] = useState(0);
  const [closedNotice, setClosedNotice] = useState<{ name: string; path: string } | null>(null);
  const operation = useRef(0);
  const working = useRef(false);
  const savedStatesRef = useRef(new Map<string, SavedWorkspaceState>());

  useEffect(() => {
    let cancelled = false;
    const token = operation.current;
    void retry; // Refresh the session inventory after opening a file.
    rootApi.archives().then((data) => { if (!cancelled && token === operation.current) setSnapshot(data); })
      .catch((reason) => { if (!cancelled && token === operation.current) setError(String(reason)); });
    return () => { cancelled = true; };
  }, [retry]);

  useEffect(() => {
    if (!closedNotice) return;
    const timer = window.setTimeout(() => setClosedNotice(null), 8000);
    return () => window.clearTimeout(timer);
  }, [closedNotice]);

  const activeId = snapshot?.active_id ?? undefined;
  const scopedApi = useMemo(() => createApi(activeId), [activeId]);

  async function update(action: () => Promise<unknown>) {
    if (working.current) return;
    working.current = true;
    const token = ++operation.current;
    setBusy(true);
    setError(null);
    try {
      await action();
      const next = await rootApi.archives();
      if (token === operation.current) setSnapshot(next);
    } catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); }
    finally { working.current = false; setBusy(false); }
  }

  function opened(status: Status) {
    ++operation.current;
    setError(null);
    setClosedNotice(null);
    setSnapshot((current) => current ? {...current, active_id: status.archive_id ?? null,
      archives: [...current.archives.filter((item) => item.archive_id !== status.archive_id), status], startup_error:null} : {active_id:status.archive_id ?? null, archives:[status], recent:[], max_open:5, startup_error:null});
    setRetry((value) => value + 1);
  }

  function closeArchive(id: string) {
    const closing = snapshot?.archives.find((item) => item.archive_id === id);
    savedStatesRef.current.delete(id);
    void update(async () => {
      await rootApi.close(id);
      if (closing?.path) {
        setClosedNotice({ name: closing.name ?? closing.path, path: closing.path });
      }
    });
  }

  const rootError = error ?? snapshot?.startup_error?.message ?? null;

  return (
    <ArchiveApiContext.Provider value={scopedApi}>
      <Workspace
        key={activeId ?? "empty"}
        initialState={activeId ? savedStatesRef.current.get(activeId) : undefined}
        onStateChange={(state) => {
          if (activeId) savedStatesRef.current.set(activeId, state);
        }}
        onOpenFile={() => { if (!working.current) setDialog(true); }}
        archiveBusy={busy}
        archiveError={rootError}
        onRetryArchives={() => setRetry((value) => value + 1)}
        archiveControls={<ArchiveSwitcher snapshot={snapshot} busy={busy} error={error}
          onSwitch={(id) => void update(() => rootApi.activate(id))}
          onClose={closeArchive} />}
      />
      <OpenDialog open={dialog} recent={snapshot?.recent ?? []}
        onClose={() => setDialog(false)} onOpened={opened} />
      {closedNotice ? (
        <div className="toast" role="status" aria-live="polite">
          <span>Closed {closedNotice.name}</span>
          <button
            type="button"
            className="toast-action"
            onClick={() => {
              const targetPath = closedNotice.path;
              setClosedNotice(null);
              void update(() => rootApi.open(targetPath));
            }}
          >
            Reopen
          </button>
          <button
            type="button"
            className="icon-button small"
            aria-label="Dismiss notification"
            onClick={() => setClosedNotice(null)}
          >
            <CloseIcon size={14} />
          </button>
        </div>
      ) : null}
    </ArchiveApiContext.Provider>
  );
}

function Workspace({
  initialState,
  onStateChange,
  onOpenFile,
  archiveControls,
  archiveBusy,
  archiveError,
  onRetryArchives,
}: {
  initialState?: SavedWorkspaceState;
  onStateChange?: (state: SavedWorkspaceState) => void;
  onOpenFile: () => void;
  archiveControls: React.ReactNode;
  archiveBusy: boolean;
  archiveError: string | null;
  onRetryArchives: () => void;
}) {
  const api = useArchiveApi();
  const [overview, setOverview] = useState<Overview | null>(null);
  const [overviewError, setOverviewError] = useState<string | null>(null);
  const [view, setView] = useState<View>(initialState?.view ?? { kind: "all" });
  const [search, setSearch] = useState(initialState?.search ?? "");
  const [unreadOnly, setUnreadOnly] = useState(initialState?.unreadOnly ?? false);
  const [attachmentsOnly, setAttachmentsOnly] = useState(initialState?.attachmentsOnly ?? false);
  const [dateFrom, setDateFrom] = useState(initialState?.dateFrom ?? "");
  const [dateTo, setDateTo] = useState(initialState?.dateTo ?? "");
  const [sort, setSort] = useState<SortOrder>(initialState?.sort ?? "newest");
  const [datesOpen, setDatesOpen] = useState(Boolean(initialState?.dateFrom || initialState?.dateTo));
  const [threads, setThreads] = useState<ThreadSummary[]>([]);
  const [items, setItems] = useState<MessageSummary[]>([]);
  const [listTotal, setListTotal] = useState(0);
  const [threadMessageTotal, setThreadMessageTotal] = useState(0);
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [selection, setSelection] = useState<Selection>(null);
  const [readerFocusToken, setReaderFocusToken] = useState(0);
  const [messages, setMessages] = useState<MessageDetail[]>([]);
  const [readerLoading, setReaderLoading] = useState(false);
  const [readerError, setReaderError] = useState<string | null>(null);
  const [exportOpen, setExportOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [warningsOpen, setWarningsOpen] = useState(false);
  const [navOpen, setNavOpen] = useState(false);
  const [hideEmpty, setHideEmpty] = useState(true);
  const [theme, setTheme] = useState<"light" | "dark">(() => {
    const requested = new URLSearchParams(window.location.search).get("theme");
    if (requested === "light" || requested === "dark") return requested;
    return (localStorage.getItem("pst-theme") as "light" | "dark") || "light";
  });
  // A ?theme= link is a one-visit preview: rendering it must not rewrite the
  // saved preference, or opening a shared URL silently changes the user's theme.
  const themeFromUrl = useRef(
    ["light", "dark"].includes(new URLSearchParams(window.location.search).get("theme") ?? ""),
  );
  const [refreshToken, setRefreshToken] = useState(0);
  const [readerRetry, setReaderRetry] = useState(0);
  const [listWidth, setListWidth] = useState(() => clampWidth(Number(localStorage.getItem("pst-list-width")) || 42));
  const [isCompactViewport, setIsCompactViewport] = useState(
    () => window.matchMedia?.("(max-width: 900px)")?.matches ?? false,
  );

  function applyListWidth(next: number) {
    const clamped = clampWidth(next);
    setListWidth(clamped);
    localStorage.setItem("pst-list-width", String(clamped));
  }
  const searchInput = useRef<HTMLInputElement>(null);
  const workspace = useRef<HTMLDivElement>(null);
  const sidebarRef = useRef<HTMLElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const listToken = useRef(0);
  const loadedLimitRef = useRef(LIST_PAGE);
  const activeResizeCleanupRef = useRef<(() => void) | null>(null);
  const debouncedSearch = useDebounced(search);

  useEffect(() => {
    const media = window.matchMedia?.("(max-width: 900px)");
    if (!media) return;
    const sync = () => setIsCompactViewport(media.matches);
    sync();
    media.addEventListener?.("change", sync);
    return () => media.removeEventListener?.("change", sync);
  }, []);

  useEffect(() => () => activeResizeCleanupRef.current?.(), []);

  useFocusTrap(navOpen, sidebarRef);

  useEffect(() => {
    if (!mainRef.current) return;
    mainRef.current.inert = navOpen;
  }, [navOpen]);

  useEffect(() => {
    onStateChange?.({ view, search, unreadOnly, attachmentsOnly, dateFrom, dateTo, sort });
  }, [onStateChange, view, search, unreadOnly, attachmentsOnly, dateFrom, dateTo, sort]);

  const itemView = ITEM_VIEWS[view.kind];
  const activeFolder = useMemo(
    () => (view.kind === "mail" ? findFolderRecord(overview?.folders ?? [], view.folderId) : null),
    [overview, view],
  );
  const folderKind = useMemo<ItemViewKind | null>(() => {
    if (!activeFolder) return null;
    const counts = activeFolder.kind_counts ?? {};
    if ((counts.mail ?? 0) + (counts.meeting ?? 0) > 0) return null;
    let best: ItemViewKind | null = null;
    let bestCount = 0;
    for (const kind of ["appointment", "contact", "task", "note"] as const) {
      const count = counts[kind] ?? 0;
      if (count > bestCount) {
        best = kind;
        bestCount = count;
      }
    }
    return best;
  }, [activeFolder]);
  const listKind: string | null = itemView?.kind ?? folderKind;
  const isThreadView = !listKind;
  const indexing = Boolean(overview?.status.indexing);
  const indexedCount = overview?.status.indexed ?? 0;
  const indexStep = indexing ? Math.floor(indexedCount / 250) : -1;
  const listSyncKey = indexing ? indexStep : indexedCount;
  const open = Boolean(overview?.status.open);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    if (!themeFromUrl.current) localStorage.setItem("pst-theme", theme);
  }, [theme]);

  const clearAllFilters = useCallback(() => {
    setUnreadOnly(false);
    setAttachmentsOnly(false);
    setDateFrom("");
    setDateTo("");
    setSearch("");
  }, []);

  const hasActiveFilters = Boolean(
    search || attachmentsOnly || dateFrom || dateTo || (unreadOnly && view.kind !== "unread"),
  );

  useEffect(() => {
    void refreshToken; // The refresh button intentionally restarts this request.
    let timer: number | undefined;
    let cancelled = false;
    let delay = 2000;

    async function load() {
      try {
        const data = await api.overview();
        if (cancelled) return;
        setOverview(data);
        setOverviewError(null);
        delay = 2000;
        if (data.status.indexing) timer = window.setTimeout(load, 700);
      } catch (reason) {
        if (cancelled) return;
        setOverviewError(reason instanceof Error ? reason.message : "Could not reach local viewer server.");
        timer = window.setTimeout(load, delay);
        delay = Math.min(delay * 2, 30000);
      }
    }

    load();
    return () => {
      cancelled = true;
      if (timer) window.clearTimeout(timer);
    };
  }, [refreshToken, api]);

  useEffect(() => {
    void view;
    void debouncedSearch;
    void unreadOnly;
    void attachmentsOnly;
    void dateFrom;
    void dateTo;
    void sort;
    void listKind;
    loadedLimitRef.current = LIST_PAGE;
  }, [view, debouncedSearch, unreadOnly, attachmentsOnly, dateFrom, dateTo, sort, listKind]);

  useEffect(() => {
    let cancelled = false;
    if (!open) {
      setThreads([]);
      setItems([]);
      setListTotal(0);
      setThreadMessageTotal(0);
      setListError(null);
      setListLoading(false);
      return;
    }
    void indexing; void listSyncKey; void refreshToken; // Reload as indexing advances or the user refreshes.
    const token = ++listToken.current;
    setListError(null);
    setListLoading(true);

    const common = {
      query: debouncedSearch || undefined,
      unread: unreadOnly ? true : undefined,
      has_attachments: attachmentsOnly ? true : undefined,
      date_from: localDayStart(dateFrom),
      date_to: localDayEnd(dateTo),
      sort,
    };

    const pageSize = view.kind === "calendar" ? CALENDAR_LIMIT : Math.max(LIST_PAGE, loadedLimitRef.current);

    const request = listKind
      ? api
          .messages({
            ...common,
            kind: listKind,
            folder_id: view.kind === "mail" ? view.folderId : undefined,
            limit: pageSize,
          })
          .then((page) => {
            if (!cancelled && token === listToken.current) {
              setItems(page.items);
              setListTotal(page.total);
            }
          })
      : api
          .threads({
            ...common,
            folder_id: view.kind === "mail" ? view.folderId : undefined,
            unread: view.kind === "unread" ? true : common.unread,
            limit: pageSize,
          })
          .then((page) => {
            if (!cancelled && token === listToken.current) {
              setThreads(page.items);
              setListTotal(page.total);
              setThreadMessageTotal(
                page.message_total ?? page.items.reduce((sum, thread) => sum + thread.message_count, 0),
              );
            }
          });

    request
      .catch((error) => {
        if (!cancelled && token === listToken.current) {
          setListError(error instanceof Error ? error.message : String(error));
        }
      })
      .finally(() => {
        if (!cancelled && token === listToken.current) setListLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [
    view,
    debouncedSearch,
    unreadOnly,
    attachmentsOnly,
    dateFrom,
    dateTo,
    sort,
    open,
    indexing,
    listSyncKey,
    refreshToken,
    listKind,
    api,
  ]);

  function loadMore() {
    if (listLoading) return;
    const token = listToken.current;
    setListLoading(true);
    setListError(null);
    const common = {
      query: debouncedSearch || undefined,
      unread: unreadOnly ? true : undefined,
      has_attachments: attachmentsOnly ? true : undefined,
      date_from: localDayStart(dateFrom),
      date_to: localDayEnd(dateTo),
      sort,
    };
    const request = listKind
      ? api
          .messages({
            ...common,
            kind: listKind,
            folder_id: view.kind === "mail" ? view.folderId : undefined,
            offset: items.length,
            limit: LIST_PAGE,
          })
          .then((page) => {
            if (token !== listToken.current) return;
            setItems((current) => {
              const next = [...current, ...page.items];
              loadedLimitRef.current = Math.max(loadedLimitRef.current, next.length);
              return next;
            });
            setListTotal(page.total);
          })
      : api
          .threads({
            ...common,
            folder_id: view.kind === "mail" ? view.folderId : undefined,
            unread: view.kind === "unread" ? true : common.unread,
            offset: threads.length,
            limit: LIST_PAGE,
          })
          .then((page) => {
            if (token !== listToken.current) return;
            setThreads((current) => {
              const next = [...current, ...page.items];
              loadedLimitRef.current = Math.max(loadedLimitRef.current, next.length);
              return next;
            });
            setListTotal(page.total);
            if (page.message_total !== undefined) setThreadMessageTotal(page.message_total);
          });
    request
      .catch((error) => {
        if (token === listToken.current) {
          setListError(error instanceof Error ? error.message : String(error));
        }
      })
      .finally(() => {
        if (token === listToken.current) setListLoading(false);
      });
  }

  useEffect(() => {
    void refreshToken;
    void readerRetry;
    if (!selection) {
      setMessages([]);
      setReaderError(null);
      setReaderLoading(false);
      return;
    }
    let cancelled = false;
    setReaderLoading(true);
    setReaderError(null);

    const request =
      selection.type === "thread"
        ? api.thread(selection.key).then((result) => result.messages)
        : api.message(selection.id).then((message) => [message]);

    request
      .then((result) => {
        if (!cancelled) setMessages(result);
      })
      .catch((error) => {
        if (!cancelled) setReaderError(error instanceof Error ? error.message : String(error));
      })
      .finally(() => {
        if (!cancelled) setReaderLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [selection, refreshToken, readerRetry, api]);

  useEffect(() => {
    void view; // Changing navigation clears the old item.
    setSelection(null);
    setNavOpen(false);
  }, [view]);

  useEffect(() => {
    if (!isThreadView) {
      setUnreadOnly(false);
      setAttachmentsOnly(false);
    }
  }, [isThreadView]);

  const orderedSelections = useMemo<Selection[]>(() => {
    if (isThreadView) {
      return threads.map((thread) => ({ type: "thread", key: thread.key, title: thread.subject }));
    }
    return items.map((item) => ({ type: "message", id: item.id, title: item.subject }));
  }, [isThreadView, threads, items]);

  const orderedRef = useRef(orderedSelections);
  orderedRef.current = orderedSelections;

  const move = useCallback(
    (direction: 1 | -1) => {
      const list = orderedRef.current;
      if (!list.length) return;
      const current = list.findIndex((entry) => {
        if (!entry || !selection) return false;
        if (entry.type === "thread" && selection.type === "thread") return entry.key === selection.key;
        if (entry.type === "message" && selection.type === "message") return entry.id === selection.id;
        return false;
      });
      const next = current === -1 ? 0 : Math.min(list.length - 1, Math.max(0, current + direction));
      setSelection(list[next]);
    },
    [selection],
  );

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.metaKey || event.ctrlKey || event.altKey || document.querySelector(".modal-backdrop")) return;
      if (event.key === "Escape" && navOpen) {
        setNavOpen(false);
        return;
      }
      const target = event.target instanceof Element ? event.target : null;
      const typing = Boolean(
        target &&
          (["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) ||
            (target instanceof HTMLElement && target.isContentEditable)),
      );
      if (event.key === "/" && !typing && open) {
        event.preventDefault();
        searchInput.current?.focus();
        return;
      }
      if (event.key === "?" && !typing) {
        event.preventDefault();
        setHelpOpen(true);
        return;
      }
      if (typing) {
        if (event.key === "Escape") searchInput.current?.blur();
        return;
      }
      const inTreeOrCalendar = Boolean(target?.closest(".folder-tree, .calendar-grid"));
      const inReader = Boolean(target?.closest(".reader"));
      if ((event.key === "ArrowDown" || event.key === "ArrowUp") && (inReader || inTreeOrCalendar)) {
        return;
      }
      if (event.key === "j" || event.key === "ArrowDown") {
        if (inTreeOrCalendar) return;
        event.preventDefault();
        move(1);
      } else if (event.key === "k" || event.key === "ArrowUp") {
        if (inTreeOrCalendar) return;
        event.preventDefault();
        move(-1);
      } else if (event.key === "Escape") {
        if (document.querySelector(".modal-backdrop")) return;
        setSelection(null);
      } else if (event.key === "u" && open && isThreadView && view.kind !== "unread") {
        setUnreadOnly((value) => !value);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [move, isThreadView, navOpen, open, view.kind]);

  function startResize(event: ReactPointerEvent) {
    event.preventDefault();
    activeResizeCleanupRef.current?.();
    const bounds = workspace.current?.getBoundingClientRect();
    if (!bounds || bounds.width <= 0) return;
    const pointerId = event.pointerId;
    const target = event.currentTarget;
    try {
      target.setPointerCapture?.(pointerId);
    } catch {
      // Synthetic pointer events in tests may lack an active browser pointer id.
    }
    const onMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== pointerId) return;
      const percent = ((moveEvent.clientX - bounds.left) / bounds.width) * 100;
      applyListWidth(percent);
    };
    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      window.removeEventListener("blur", cleanup);
      target.removeEventListener("lostpointercapture", cleanup);
      try {
        if (target.hasPointerCapture?.(pointerId)) {
          target.releasePointerCapture(pointerId);
        }
      } catch {
        // Ignore release errors when the element is detaching.
      }
      if (activeResizeCleanupRef.current === cleanup) {
        activeResizeCleanupRef.current = null;
      }
    };
    const onEnd = (endEvent: PointerEvent) => {
      if (endEvent.pointerId !== pointerId) return;
      cleanup();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
    window.addEventListener("blur", cleanup);
    target.addEventListener("lostpointercapture", cleanup);
    activeResizeCleanupRef.current = cleanup;
  }

  function selectEntry(entry: Selection) {
    setSelection(entry);
    if (window.matchMedia?.("(max-width: 900px)").matches) {
      setReaderFocusToken((token) => token + 1);
    }
  }

  const headerTitle = itemView
    ? ITEM_VIEWS[view.kind].title
    : view.kind === "all"
      ? "All mail"
      : view.kind === "unread"
        ? "Unread"
        : view.kind === "mail"
          ? (findFolder(overview?.folders ?? [], view.folderId) ?? "Mail")
          : "Mail";

  const emptyKind: "mail" | "calendar" | "contacts" | "tasks" | "notes" =
    view.kind === "calendar" || listKind === "appointment"
      ? "calendar"
      : view.kind === "contacts" || listKind === "contact"
        ? "contacts"
        : view.kind === "tasks" || listKind === "task"
          ? "tasks"
          : view.kind === "notes" || listKind === "note"
            ? "notes"
            : "mail";

  const resultCount = listTotal || (isThreadView ? threads.length : items.length);
  const searchPlaceholder = itemView
    ? `Search ${itemView.title.toLowerCase()}…`
    : view.kind === "mail"
      ? `Search in ${findFolder(overview?.folders ?? [], view.folderId) ?? "this folder"}…`
      : "Search all messages, senders, attachments…";

  const exportParams = useMemo(
    () => ({
      folder_id: view.kind === "mail" ? view.folderId : undefined,
      query: debouncedSearch || undefined,
      unread: view.kind === "unread" ? true : unreadOnly || undefined,
      has_attachments: attachmentsOnly || undefined,
      kind: view.kind === "calendar" ? "appointment,meeting" : (listKind ?? undefined),
      date_from: localDayStart(dateFrom),
      date_to: localDayEnd(dateTo),
    }),
    [view, debouncedSearch, unreadOnly, attachmentsOnly, dateFrom, dateTo, listKind],
  );

  const exportFormats = useMemo(() => {
    if (listKind?.includes("appointment")) return ["pdf", "ics", "csv"];
    if (listKind === "contact") return ["pdf", "vcf", "csv"];
    if (listKind === "task" || listKind === "note") return ["pdf", "csv"];
    return ["pdf", "csv", "eml-zip", "mbox"];
  }, [listKind]);

  const exportSummary = isThreadView
    ? `${listTotal.toLocaleString()} ${listTotal === 1 ? "conversation" : "conversations"} · ${threadMessageTotal.toLocaleString()} messages`
    : `${listTotal.toLocaleString()} ${view.kind === "calendar" ? (listTotal === 1 ? "event" : "events") : listTotal === 1 ? "item" : "items"}`;

  const bannerMessage = overviewError ?? archiveError ?? overview?.status.error ?? null;
  const dateLabel =
    dateFrom || dateTo ? `${dateFrom || "Start"} → ${dateTo || "Now"}` : "Date range";
  const showDatesBar = open && (datesOpen || Boolean(dateFrom || dateTo));

  return (
    <div className={`app ${navOpen ? "nav-open" : ""}`}>
      <Sidebar
        sidebarRef={sidebarRef}
        overview={overview}
        archiveControls={archiveControls}
        archiveBusy={archiveBusy}
        view={view}
        hideEmpty={hideEmpty}
        theme={theme}
        onView={(next) => {
          const changed =
            next.kind !== view.kind ||
            (next.kind === "mail" && view.kind === "mail" && next.folderId !== view.folderId);
          setView(next);
          if (changed) {
            setSelection(null);
            setItems([]);
            setThreads([]);
            setListTotal(0);
            setThreadMessageTotal(0);
          }
          setNavOpen(false);
        }}
        onToggleEmpty={() => setHideEmpty((value) => !value)}
        onToggleTheme={() => {
          // An explicit choice always wins and is remembered, even after a
          // ?theme= preview.
          themeFromUrl.current = false;
          setTheme((value) => (value === "dark" ? "light" : "dark"));
        }}
        onOpenFile={() => {
          onOpenFile();
          setNavOpen(false);
        }}
        onCloseNav={() => setNavOpen(false)}
        onOpenHelp={() => {
          setHelpOpen(true);
          setNavOpen(false);
        }}
        onOpenWarnings={() => {
          setWarningsOpen(true);
          setNavOpen(false);
        }}
      />
      {navOpen ? (
        <button
          type="button"
          className="nav-backdrop"
          aria-label="Close navigation"
          tabIndex={-1}
          onClick={() => setNavOpen(false)}
        />
      ) : null}

      <main className="main" ref={mainRef}>
        <header className="topbar">
          <button
            type="button"
            className="icon-button mobile-nav"
            onClick={() => setNavOpen(true)}
            aria-label="Open navigation"
          >
            <MenuIcon size={18} />
          </button>
          <div className="search-wrap">
            <SearchIcon size={17} className="search-icon" />
            <input
              ref={searchInput}
              value={search}
              disabled={!open}
              onChange={(event) => setSearch(event.target.value)}
              placeholder={searchPlaceholder}
              aria-label="Search messages"
            />
            {search ? (
              <button
                type="button"
                className="icon-button small"
                onClick={() => setSearch("")}
                aria-label="Clear search"
              >
                <CloseIcon size={15} />
              </button>
            ) : open ? (
              <span className="search-shortcut" aria-hidden="true">/</span>
            ) : null}
          </div>

          <div className="filter-row">
            {isThreadView && view.kind !== "unread" ? (
              <button
                type="button"
                className={`chip ${unreadOnly ? "active" : ""}`}
                aria-pressed={unreadOnly}
                disabled={!open}
                onClick={() => setUnreadOnly((value) => !value)}
              >
                Unread
              </button>
            ) : null}
            {isThreadView ? (
              <button
                type="button"
                className={`chip ${attachmentsOnly ? "active" : ""}`}
                aria-pressed={attachmentsOnly}
                disabled={!open}
                onClick={() => setAttachmentsOnly((value) => !value)}
              >
                Has attachments
              </button>
            ) : null}
            <button
              type="button"
              className={`chip ${datesOpen || dateFrom || dateTo ? "active" : ""}`}
              aria-expanded={showDatesBar}
              disabled={!open}
              onClick={() => setDatesOpen((value) => !value)}
            >
              {dateLabel}
            </button>
            {hasActiveFilters ? (
              <button
                type="button"
                className="chip ghost"
                disabled={!open}
                onClick={clearAllFilters}
              >
                Clear
              </button>
            ) : null}
          </div>

          <div className="topbar-actions">
            <button
              type="button"
              className="button compact"
              disabled={!open || listTotal === 0}
              onClick={() => setExportOpen(true)}
            >
              Export
            </button>
            <button
              type="button"
              className="icon-button"
              disabled={!open}
              onClick={() => setRefreshToken((value) => value + 1)}
              title="Refresh"
              aria-label="Refresh"
            >
              <RefreshIcon size={16} />
            </button>
          </div>
        </header>

        {showDatesBar ? (
          <div className="date-bar">
            <div className="date-range">
              <label className="date-filter">
                <span>From</span>
                <input
                  type="date"
                  value={dateFrom}
                  max={dateTo || undefined}
                  onChange={(event) => setDateFrom(event.target.value)}
                  aria-label="From date"
                />
              </label>
              <label className="date-filter">
                <span>To</span>
                <input
                  type="date"
                  value={dateTo}
                  min={dateFrom || undefined}
                  onChange={(event) => setDateTo(event.target.value)}
                  aria-label="To date"
                />
              </label>
            </div>
            {dateFrom || dateTo ? (
              <button
                type="button"
                className="chip ghost"
                onClick={() => {
                  setDateFrom("");
                  setDateTo("");
                }}
              >
                Clear dates
              </button>
            ) : null}
          </div>
        ) : null}

        {bannerMessage ? (
          <div className="banner-error" role="alert">
            <span>{bannerMessage}</span>
            <button
              type="button"
              className="button compact"
              onClick={() => {
                onRetryArchives();
                setRefreshToken((value) => value + 1);
              }}
            >
              Retry
            </button>
          </div>
        ) : null}

        <div
          className={`workspace ${selection ? "has-selection" : ""} ${
            !open ? "no-archive" : ""
          } ${view.kind === "calendar" ? "calendar-view" : ""}`}
          ref={workspace}
          style={{
            gridTemplateColumns:
              !open
                ? "minmax(0, 1fr)"
                : view.kind === "calendar"
                  ? selection
                    ? "minmax(0, 1fr) 6px minmax(340px, 36%)"
                    : "minmax(0, 1fr)"
                  : `${listWidth}% 6px 1fr`,
          }}
        >
          <section className="list-pane">
            {open ? (
              <div className="list-head">
                <div className="list-head-title">
                  <h1>{headerTitle}</h1>
                  {hasActiveFilters ? <span className="filtered-badge">Filtered</span> : null}
                </div>
                <div className="list-head-meta">
                  <span>
                    {indexing
                      ? `${overview?.status.indexed.toLocaleString()} of ${overview?.status.total.toLocaleString()}`
                      : isThreadView
                        ? `${resultCount.toLocaleString()} ${
                            resultCount === 1 ? "conversation" : "conversations"
                          }${
                            threadMessageTotal
                              ? ` · ${threadMessageTotal.toLocaleString()} messages`
                              : ""
                          }`
                        : `${resultCount.toLocaleString()} ${
                            view.kind === "calendar"
                              ? resultCount === 1
                                ? "calendar entry"
                                : "calendar entries"
                              : "items"
                          }`}
                  </span>
                  {view.kind !== "calendar" ? (
                    <select
                      className="list-sort"
                      aria-label="Sort order"
                      value={sort}
                      onChange={(event) => setSort(event.target.value as SortOrder)}
                    >
                      <option value="newest">Newest</option>
                      <option value="oldest">Oldest</option>
                      <option value="largest">Largest</option>
                    </select>
                  ) : null}
                </div>
              </div>
            ) : null}
            {indexing ? (
              <div
                className="progress thin"
                role="progressbar"
                aria-valuenow={Math.round((overview?.status.progress ?? 0) * 100)}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-label="Archive indexing progress"
              >
                <div style={{ width: `${Math.round((overview?.status.progress ?? 0) * 100)}%` }} />
              </div>
            ) : null}

            {listError ? <p className="list-error" role="alert">{listError}</p> : null}

            {!open ? (
              <EmptyState
                title="Open your PST archive"
                description="Point the viewer at an Outlook .pst or .ost file on this computer. Reading happens entirely on-device."
                action={{ label: "Choose a file", onClick: onOpenFile }}
              />
            ) : isThreadView ? (
              <ThreadList
                threads={threads}
                total={listTotal}
                selectedKey={selection?.type === "thread" ? selection.key : null}
                loading={listLoading}
                hasFilters={hasActiveFilters}
                showFolder={view.kind === "all" || view.kind === "unread" || Boolean(debouncedSearch)}
                onSelect={(thread) =>
                  selectEntry({ type: "thread", key: thread.key, title: thread.subject })
                }
                onLoadMore={loadMore}
                onClearFilters={clearAllFilters}
              />
            ) : view.kind === "calendar" ? (
              <Calendar
                items={items}
                total={listTotal}
                selectedId={selection?.type === "message" ? selection.id : null}
                loading={listLoading}
                hasFilters={hasActiveFilters}
                onSelect={(item) => selectEntry({ type: "message", id: item.id, title: item.subject })}
                onClearFilters={clearAllFilters}
              />
            ) : (
              <ItemList
                items={items}
                total={listTotal}
                kind={(listKind ?? "appointment") as "appointment" | "contact" | "task" | "note"}
                selectedId={selection?.type === "message" ? selection.id : null}
                loading={listLoading}
                hasFilters={hasActiveFilters}
                onSelect={(item) => selectEntry({ type: "message", id: item.id, title: item.subject })}
                onLoadMore={loadMore}
                onClearFilters={clearAllFilters}
              />
            )}
          </section>

          {open ? (
            <div
              className="splitter"
              onPointerDown={startResize}
              role="separator"
              aria-orientation="vertical"
              aria-label="Resize list and reader"
              aria-valuenow={listWidth}
              aria-valuemin={LIST_MIN}
              aria-valuemax={LIST_MAX}
              tabIndex={0}
              onKeyDown={(event) => {
                // Arrow keys nudge, Home/End jump to the limits. Stop the event so
                // the window-level j/k handler does not also move the selection.
                if (event.key === "ArrowLeft") {
                  event.preventDefault();
                  event.stopPropagation();
                  applyListWidth(listWidth - 2);
                } else if (event.key === "ArrowRight") {
                  event.preventDefault();
                  event.stopPropagation();
                  applyListWidth(listWidth + 2);
                } else if (event.key === "Home") {
                  event.preventDefault();
                  event.stopPropagation();
                  applyListWidth(LIST_MIN);
                } else if (event.key === "End") {
                  event.preventDefault();
                  event.stopPropagation();
                  applyListWidth(LIST_MAX);
                }
              }}
            />
          ) : null}

          {open ? (
            <Reader
              pdfUrl={selection?.type === "thread" ? api.threadPdfUrl(selection.key) : selection ? api.messagePdfUrl(selection.id) : undefined}
              title={selection?.title ?? ""}
              messages={messages}
              loading={readerLoading}
              error={readerError}
              emptyKind={emptyKind}
              theme={theme}
              focusToken={readerFocusToken}
              primaryHeading={isCompactViewport}
              onRetry={() => setReaderRetry((value) => value + 1)}
              onClose={() => setSelection(null)}
            />
          ) : null}
        </div>
      </main>

      {exportOpen ? (
        <ExportDialog
          summary={exportSummary}
          params={exportParams}
          formats={exportFormats}
          totalCount={listTotal}
          onClose={() => setExportOpen(false)}
        />
      ) : null}

      {helpOpen ? <ShortcutsModal onClose={() => setHelpOpen(false)} /> : null}
      {warningsOpen && overview?.status.warnings ? (
        <WarningsModal
          count={overview.status.warnings}
          samples={overview.status.warning_samples ?? []}
          onClose={() => setWarningsOpen(false)}
        />
      ) : null}
    </div>
  );
}
