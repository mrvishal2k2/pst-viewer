import { useEffect, useMemo, useRef, useState } from "react";
import type { MessageDetail } from "../types";
import { displayName, formatBytes, formatFullDate, plural } from "../lib/format";
import { PdfDownload } from "./PdfDownload";
import { useArchiveApi } from "../api";
import { Avatar } from "./Avatar";
import { ContactDetails, EventDetails, TaskDetails } from "./ItemDetails";
import { MessageBody } from "./MessageBody";
import { ArrowLeftIcon, MailIcon } from "./Icons";

interface Props {
  pdfUrl?: string;
  title: string;
  subtitle?: string;
  messages: MessageDetail[];
  loading: boolean;
  error: string | null;
  onClose: () => void;
}

function hasContent(message: MessageDetail): boolean {
  return Boolean(
    message.unavailable ||
      message.body_html ||
      message.body_text ||
      message.attachments.some((attachment) => !attachment.inline),
  );
}

export function Reader({ title, subtitle, messages, loading, error, onClose, pdfUrl }: Props) {
  const api = useArchiveApi();
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const sectionRef = useRef<HTMLElement>(null);

  useEffect(() => {
    const latest = messages[messages.length - 1];
    setExpanded(new Set(latest ? [latest.id] : []));
  }, [messages]);

  useEffect(() => {
    if (loading || error || !messages.length) return;
    sectionRef.current?.focus({ preventScroll: true });
  }, [messages, loading, error]);

  const allOpen = useMemo(
    () => messages.length > 0 && messages.every((message) => expanded.has(message.id)),
    [messages, expanded],
  );

  function toggle(id: string) {
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function toggleAll() {
    setExpanded(allOpen ? new Set() : new Set(messages.map((message) => message.id)));
  }

  if (loading) {
    return (
      <section className="reader">
        <div className="reader-loading">
          <div className="skeleton line short" />
          <div className="skeleton line" />
          <div className="skeleton line medium" />
          <div className="skeleton block" />
        </div>
      </section>
    );
  }

  if (error) {
    return (
      <section className="reader">
        <div className="reader-error">
          <h2>This item could not be opened</h2>
          <p>{error}</p>
        </div>
      </section>
    );
  }

  if (!messages.length) {
    return (
      <section className="reader reader-empty">
        <div className="reader-placeholder">
          <MailIcon size={30} />
          <h2>Select a conversation</h2>
          <p>Messages open here, with replies stacked in order.</p>
        </div>
      </section>
    );
  }

  const single = messages[0];
  const isConversation = messages.length > 1;
  const isContact = single.kind === "contact";
  const isTask = single.kind === "task";
  const isAppointment = single.kind === "appointment";
  const isNote = single.kind === "note";
  const hideMessageHeader = isContact || isTask || isAppointment || isNote;

  return (
    <section className="reader" ref={sectionRef} tabIndex={-1}>
      <header className="reader-head">
        <button type="button" className="icon-button reader-back" onClick={onClose} aria-label="Close">
          <ArrowLeftIcon />
        </button>
        <div className="reader-title">
          <h1 title={title || single.subject}>{title || single.subject}</h1>
          <div className="reader-subtitle">
            {isConversation
              ? plural(messages.length, "message")
              : isNote
                ? formatFullDate(single.sent_at ?? single.received_at)
                : single.folder_path}
            {single.has_attachments ? ` · ${plural(single.attachment_count, "attachment")}` : ""}
          </div>
        </div>
        <PdfDownload url={pdfUrl ?? api.messagePdfUrl(single.id)} />
        <button type="button" className="button compact" onClick={() => window.print()}>
          Print
        </button>
        {isConversation ? (
          <button type="button" className="button compact" onClick={toggleAll}>
            {allOpen ? "Collapse all" : "Expand all"}
          </button>
        ) : null}
      </header>

      <div className="reader-scroll">
        {isContact ? (
          <ContactDetails message={single} />
        ) : isTask ? (
          <TaskDetails message={single} />
        ) : (
          <EventDetails message={single} />
        )}

        {messages.map((message, index) => {
          const open = expanded.has(message.id) || messages.length === 1;
          const isLast = index === messages.length - 1;
          if (!hasContent(message) && messages.length === 1 && hideMessageHeader) {
            return null;
          }
          return (
            <div className={`message-stack ${open ? "open" : ""}`} key={message.id}>
              {open ? (
                <MessageBody message={message} showHeader={!hideMessageHeader} />
              ) : (
                <button type="button" className="collapsed-message" onClick={() => toggle(message.id)}>
                  <Avatar name={message.sender_name} size={28} />
                  <span className="collapsed-name">{displayName(message.sender_name)}</span>
                  <span className="collapsed-snippet">{message.snippet || "No preview text"}</span>
                  <span className="collapsed-date">{formatFullDate(message.sent_at)}</span>
                </button>
              )}
              {open && !isLast ? (
                <button type="button" className="collapse-hint" onClick={() => toggle(message.id)}>
                  Collapse this message
                </button>
              ) : null}
            </div>
          );
        })}

        <footer className="reader-footer">
          <span>{subtitle || single.folder_path}</span>
          <span>{formatBytes(single.size)}</span>
        </footer>
      </div>
    </section>
  );
}
