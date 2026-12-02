import type { ThreadSummary } from "../types";
import { formatListDate, participantLabel } from "../lib/format";
import { Avatar } from "./Avatar";
import { PaperclipIcon, StarIcon } from "./Icons";

interface Props {
  threads: ThreadSummary[];
  total?: number;
  selectedKey: string | null;
  loading: boolean;
  onSelect: (thread: ThreadSummary) => void;
  onLoadMore?: () => void;
}

export function ThreadList({ threads, total = 0, selectedKey, loading, onSelect, onLoadMore }: Props) {
  if (loading && !threads.length) {
    return (
      <div className="list-skeletons">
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
        <p>No conversations here.</p>
        <span>Try another folder, or clear the search and filters.</span>
      </div>
    );
  }

  return (
    <div className="thread-list">
      {threads.map((thread) => {
        const unread = thread.unread_count > 0;
        return (
          <button
            type="button"
            key={thread.key}
            title={thread.subject}
            className={`thread-row ${selectedKey === thread.key ? "selected" : ""} ${unread ? "unread" : ""}`}
            onClick={() => onSelect(thread)}
          >
            <Avatar name={thread.participants[0] ?? thread.subject} />
            <div className="thread-body">
              <div className="thread-line">
                <span className="thread-people">{participantLabel(thread.participants)}</span>
                {thread.message_count > 1 ? (
                  <span className="count-badge" title={`${thread.message_count} messages`}>
                    {thread.message_count}
                  </span>
                ) : null}
                {thread.important ? <StarIcon size={13} className="important-star" filled /> : null}
                <span className="thread-date">{formatListDate(thread.latest_at)}</span>
              </div>
              <div className="thread-subject">{thread.subject}</div>
              <div className="thread-line snippet-line">
                <span className="thread-snippet">{thread.snippet || "No preview text"}</span>
                {thread.has_attachments ? (
                  <PaperclipIcon size={13} className="attachment-mark" />
                ) : null}
              </div>
            </div>
          </button>
        );
      })}
      {onLoadMore && total > threads.length ? (
        <div className="list-more">
          <button type="button" className="button compact" disabled={loading} onClick={onLoadMore}>
            {loading
              ? "Loading…"
              : `Show more (${(total - threads.length).toLocaleString()} remaining)`}
          </button>
        </div>
      ) : null}
    </div>
  );
}
