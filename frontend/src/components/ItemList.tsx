import { useEffect, useRef } from "react";
import {
  dayKey,
  displayName,
  formatBytes,
  formatDay,
  formatListDate,
  formatTime,
  plural,
} from "../lib/format";
import type { MessageSummary } from "../types";
import { Avatar } from "./Avatar";
import { ContactIcon, PaperclipIcon, PinIcon } from "./Icons";

interface Props {
  items: MessageSummary[];
  total?: number;
  kind: "appointment" | "contact" | "task" | "note" | "mixed";
  selectedId: string | null;
  loading: boolean;
  hasFilters?: boolean;
  onSelect: (item: MessageSummary) => void;
  onLoadMore?: () => void;
  onClearFilters?: () => void;
}

function metaLine(item: MessageSummary, kind: Props["kind"]): string {
  if (kind === "appointment") {
    const when = item.is_all_day
      ? "All day"
      : item.start_at
        ? `${formatTime(item.start_at)} – ${formatTime(item.end_at)}`
        : "No time set";
    return item.location ? `${when} · ${item.location}` : when;
  }
  if (kind === "contact") {
    const role = [item.contact_title, item.contact_company].filter(Boolean).join(" · ");
    return role || item.contact_email || "Contact";
  }
  if (kind === "task") {
    const due = item.end_at ? `Due ${formatListDate(item.end_at)}` : "No due date";
    return [
      due,
      item.task_status,
      item.task_percent !== null ? `${Math.round(item.task_percent)}%` : "",
    ]
      .filter(Boolean)
      .join(" · ");
  }
  return formatListDate(item.sent_at) || "Note";
}

export function ItemList({
  items,
  total = 0,
  kind,
  selectedId,
  loading,
  hasFilters = false,
  onSelect,
  onLoadMore,
  onClearFilters,
}: Props) {
  const selectedRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!selectedId) return;
    selectedRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [selectedId]);

  if (loading && !items.length) {
    return (
      <div className="list-skeletons" aria-busy="true">
        {Array.from({ length: 6 }).map((_, index) => (
          <div className="skeleton-row" key={index}>
            <div className="skeleton avatar" />
            <div className="skeleton-lines">
              <div className="skeleton line short" />
              <div className="skeleton line" />
            </div>
          </div>
        ))}
      </div>
    );
  }

  if (!items.length) {
    return (
      <div className="list-empty">
        <p>{hasFilters ? "No matching items." : "Nothing in this view."}</p>
        <span>
          {hasFilters
            ? "No items match your current search or filter settings."
            : "The archive has no items of this kind."}
        </span>
        {hasFilters && onClearFilters ? (
          <button type="button" className="button compact" onClick={onClearFilters}>
            Clear filters
          </button>
        ) : null}
      </div>
    );
  }

  if (kind === "appointment") {
    const groups = new Map<string, MessageSummary[]>();
    for (const item of items) {
      const key = dayKey(item.start_at ?? item.sent_at);
      const bucket = groups.get(key) ?? [];
      bucket.push(item);
      groups.set(key, bucket);
    }
    return (
      <div className={`item-list ${loading ? "is-reloading" : ""}`} aria-busy={loading}>
        {[...groups.entries()].map(([key, group]) => (
          <section className="item-group" key={key}>
            <h2 className="item-group-title">
              {formatDay(group[0].start_at ?? group[0].sent_at)}
              <span>{plural(group.length, "event")}</span>
            </h2>
            {group.map((item) => {
              const selected = selectedId === item.id;
              return (
                <button
                  type="button"
                  key={item.id}
                  ref={selected ? selectedRef : undefined}
                  aria-current={selected ? "true" : undefined}
                  className={`item-row ${selected ? "selected" : ""}`}
                  onClick={() => onSelect(item)}
                >
                  <div className="item-time">
                    {item.is_all_day ? (
                      <strong>All day</strong>
                    ) : (
                      <>
                        <strong>{formatTime(item.start_at)}</strong>
                        <span>{formatTime(item.end_at)}</span>
                      </>
                    )}
                  </div>
                  <div className="item-main">
                    <div className="item-title">{item.subject}</div>
                    <div className="item-meta">
                      {item.location ? (
                        <span className="meta-chip">
                          <PinIcon size={12} />
                          {item.location}
                        </span>
                      ) : null}
                      {item.is_recurring ? <span className="meta-chip">Recurring</span> : null}
                      <span className="meta-chip">
                        <ContactIcon size={12} />
                        {item.organizer ? displayName(item.organizer) : "No organizer"}
                      </span>
                    </div>
                    {item.snippet ? <div className="item-snippet">{item.snippet}</div> : null}
                  </div>
                </button>
              );
            })}
          </section>
        ))}
        {onLoadMore && total > items.length ? (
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
                : `Show more (${(total - items.length).toLocaleString()} remaining)`}
            </button>
          </div>
        ) : null}
      </div>
    );
  }

  return (
    <div className={`item-list ${loading ? "is-reloading" : ""}`} aria-busy={loading}>
      {items.map((item) => {
        const selected = selectedId === item.id;
        return (
          <button
            type="button"
            key={item.id}
            ref={selected ? selectedRef : undefined}
            aria-current={selected ? "true" : undefined}
            className={[
              "item-row",
              "simple",
              selected ? "selected" : "",
              kind === "task" && item.is_complete ? "completed" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            onClick={() => onSelect(item)}
          >
            {kind === "contact" ? (
              <Avatar name={item.contact_name || item.subject || item.sender_name} size={34} />
            ) : null}
            <div className="item-main">
              <div className="item-title">
                {kind === "contact" ? item.contact_name || item.subject : item.subject}
              </div>
              <div className="item-meta">{metaLine(item, kind)}</div>
              {item.snippet && kind !== "contact" ? (
                <div className="item-snippet">{item.snippet}</div>
              ) : null}
            </div>
            <div className="item-side">
              {item.has_attachments ? (
                <span className="meta-chip">
                  <PaperclipIcon size={12} />
                  {item.attachment_count}
                </span>
              ) : null}
              {item.size ? <span className="item-size">{formatBytes(item.size)}</span> : null}
            </div>
          </button>
        );
      })}
      {onLoadMore && total > items.length ? (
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
              : `Show more (${(total - items.length).toLocaleString()} remaining)`}
          </button>
        </div>
      ) : null}
    </div>
  );
}
