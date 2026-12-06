import { useEffect, useRef } from "react";
import type { ThreadSummary } from "../types";
import { formatListDate, participantLabel } from "../lib/format";
import { Avatar } from "./Avatar";
import { PaperclipIcon, StarIcon } from "./Icons";

interface Props {
  threads: ThreadSummary[];
  total?: number;
  selectedKey: string | null;
  loading: boolean;
  hasFilters?: boolean;
  showFolder?: boolean;
  onSelect: (thread: ThreadSummary) => void;
  onLoadMore?: () => void;
  onClearFilters?: () => void;
}

function leafFolder(path: string): string {
  const parts = path.split(/[/\\]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function ThreadList({
  threads,
  total = 0,
  selectedKey,
  loading,
  hasFilters = false,
  showFolder = false,
  onSelect,
  onLoadMore,
  onClearFilters,
}: Props) {
  const selectedRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!selectedKey) return;
    selectedRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [selectedKey]);

  if (loading && !threads.length) {
    return (
      <div className="list-skeletons" aria-busy="true">
        {Array.from({ length: 8 }).map((_, index) => (
          <div className="skeleton-row" key={index}>
            <div className="skeleton avatar" />
            <div className="skeleton-lines">
              <div className="skeleton line short" />
              <div className="skeleton line" />
              <div className="skeleton line medium" />
            </div>
          </div>
        ))}
      </div>
    );
  }

  if (!threads.length) {
    return (
      <div className="list-empty">
        <p>{hasFilters ? "No matching conversations." : "No conversations here."}</p>
        <span>
          {hasFilters
            ? "No threads match your current search or filter settings."
            : "This folder has no mail conversations."}
        </span>
        {hasFilters && onClearFilters ? (
          <button type="button" className="button compact" onClick={onClearFilters}>
            Clear filters
          </button>
        ) : null}
      </div>
    );
  }

  return (
    <div className={`thread-list ${loading ? "is-reloading" : ""}`} aria-busy={loading}>
      {threads.map((thread) => {
        const unread = thread.unread_count > 0;
        const selected = selectedKey === thread.key;
        const folderLeaf = showFolder && thread.folder_path ? leafFolder(thread.folder_path) : "";
        return (
          <button
            type="button"
            key={thread.key}
            ref={selected ? selectedRef : undefined}
            title={thread.subject}
            aria-current={selected ? "true" : undefined}
            className={`thread-row ${selected ? "selected" : ""} ${unread ? "unread" : ""}`}
            onClick={() => onSelect(thread)}
          >
            <Avatar name={thread.participants[0] ?? thread.subject} />
            <div className="thread-body">
              <div className="thread-line">
                {unread ? (
                  <>
                    <span className="unread-dot" aria-hidden="true" />
                    <span className="sr-only">Unread conversation.</span>
                  </>
                ) : null}
                <span className="thread-people">{participantLabel(thread.participants)}</span>
                {thread.message_count > 1 ? (
                  <span className="count-badge" title={`${thread.message_count} messages`}>
                    {thread.message_count}
                  </span>
                ) : null}
                {thread.important ? (
                  <>
                    <StarIcon size={13} className="important-star" filled />
                    <span className="sr-only">Important.</span>
                  </>
                ) : null}
                <span className="thread-date">{formatListDate(thread.latest_at)}</span>
              </div>
              <div className="thread-subject">{thread.subject}</div>
              <div className="thread-line snippet-line">
                <span className="thread-snippet">{thread.snippet || "No preview text"}</span>
                {folderLeaf ? (
                  <span className="folder-pill" title={thread.folder_path}>
                    {folderLeaf}
                  </span>
                ) : null}
                {thread.has_attachments ? (
                  <>
                    <PaperclipIcon size={13} className="attachment-mark" />
                    <span className="sr-only">Has attachments.</span>
                  </>
                ) : null}
              </div>
            </div>
          </button>
        );
      })}
      {onLoadMore && total > threads.length ? (
        <div className="list-more">
          <button
            type="button"
            className="button compact"
            disabled={loading}
            aria-busy={loading}
            onClick={onLoadMore}
          >
            {loading
              ? "Loading…"
              : `Show more (${(total - threads.length).toLocaleString()} remaining)`}
          </button>
        </div>
      ) : null}
    </div>
  );
}
