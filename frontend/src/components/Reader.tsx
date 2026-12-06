import { useEffect, useMemo, useRef, useState } from "react";
import { useArchiveApi } from "../api";
import { displayName, formatBytes, formatFullDate, plural } from "../lib/format";
import type { MessageDetail } from "../types";
import { Avatar } from "./Avatar";
import {
  ArrowLeftIcon,
  CalendarIcon,
  CloseIcon,
  ContactIcon,
  MailIcon,
  NoteIcon,
  TaskIcon,
} from "./Icons";
import { ContactDetails, EventDetails, TaskDetails } from "./ItemDetails";
import { MessageBody } from "./MessageBody";
import { PdfDownload } from "./PdfDownload";

interface Props {
  pdfUrl?: string;
  title: string;
  subtitle?: string;
  messages: MessageDetail[];
  loading: boolean;
  error: string | null;
  emptyKind?: "mail" | "calendar" | "contacts" | "tasks" | "notes";
  theme?: "light" | "dark";
  focusToken?: number;
  primaryHeading?: boolean;
  onRetry?: () => void;
  onClose: () => void;
}

const EMPTY_COPY: Record<
  NonNullable<Props["emptyKind"]>,
  { heading: string; body: string }
> = {
  mail: { heading: "Select a conversation", body: "Messages open here, with replies stacked in order." },
  calendar: { heading: "Select an event", body: "Choose an appointment from the calendar or day schedule." },
  contacts: { heading: "Select a contact", body: "Contact numbers, company details, and notes appear here." },
  tasks: { heading: "Select a task", body: "Due dates, completion status, and task notes appear here." },
  notes: { heading: "Select a note", body: "Choose a note from the list to read its contents." },
};

function EmptyIcon({ kind }: { kind: NonNullable<Props["emptyKind"]> }) {
  if (kind === "calendar") return <CalendarIcon size={30} />;
  if (kind === "contacts") return <ContactIcon size={30} />;
  if (kind === "tasks") return <TaskIcon size={30} />;
  if (kind === "notes") return <NoteIcon size={30} />;
  return <MailIcon size={30} />;
}

function hasContent(message: MessageDetail): boolean {
  return Boolean(
    message.unavailable ||
      message.body_html ||
      message.body_text ||
      message.attachments.some((attachment) => !attachment.inline),
  );
}

export function Reader({
  title,
  subtitle,
  messages,
  loading,
  error,
  emptyKind = "mail",
  theme = "light",
  focusToken = 0,
  primaryHeading = false,
  onRetry,
  onClose,
  pdfUrl,
}: Props) {
  const TitleHeading = primaryHeading ? "h1" : "h2";
  const ErrorSubheading = primaryHeading ? "h2" : "h3";
  const api = useArchiveApi();
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [darkPaper, setDarkPaper] = useState(() => localStorage.getItem("pst-email-paper") !== "light");
  const headingRef = useRef<HTMLHeadingElement>(null);

  function togglePaper() {
    setDarkPaper((current) => {
      const next = !current;
      localStorage.setItem("pst-email-paper", next ? "dark" : "light");
      return next;
    });
  }

  useEffect(() => {
    const latest = messages[messages.length - 1];
    setExpanded(new Set(latest ? [latest.id] : []));
  }, [messages]);

  useEffect(() => {
    if (!focusToken || loading || error || !messages.length) return;
    headingRef.current?.focus({ preventScroll: true });
  }, [focusToken, messages.length, loading, error]);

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
      <section className="reader" aria-busy="true">
        <header className="reader-head">
          <button type="button" className="icon-button reader-back" onClick={onClose} aria-label="Close reader">
            <ArrowLeftIcon className="mobile-only-icon" />
            <CloseIcon className="desktop-only-icon" />
          </button>
          <div className="reader-title">
            <TitleHeading title={title}>{title || "Loading…"}</TitleHeading>
          </div>
        </header>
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
        <header className="reader-head">
          <button type="button" className="icon-button reader-back" onClick={onClose} aria-label="Close reader">
            <ArrowLeftIcon className="mobile-only-icon" />
            <CloseIcon className="desktop-only-icon" />
          </button>
          <div className="reader-title">
            <TitleHeading title={title}>{title || "Unable to open item"}</TitleHeading>
          </div>
        </header>
        <div className="reader-error" role="alert">
          <ErrorSubheading>This item could not be opened</ErrorSubheading>
          <p>{error}</p>
          {onRetry ? (
            <div className="reader-error-actions">
              <button type="button" className="button compact" onClick={onRetry}>
                Retry
              </button>
            </div>
          ) : null}
        </div>
      </section>
    );
  }

  if (!messages.length) {
    const empty = EMPTY_COPY[emptyKind];
    return (
      <section className="reader reader-empty">
        <div className="reader-placeholder">
          <EmptyIcon kind={emptyKind} />
          <h2>{empty.heading}</h2>
          <p>{empty.body}</p>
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
  const totalAttachments = messages.reduce((sum, message) => sum + (message.attachment_count || 0), 0);
  const totalSize = messages.reduce((sum, message) => sum + (message.size || 0), 0);
  const hasHtml = messages.some(
    (message) => (message.body_kind === "html" && Boolean(message.body_html)) || Boolean(message.quoted_html),
  );
  const useDarkPaper = theme === "dark" && darkPaper;

  return (
    <section className="reader">
      <header className="reader-head">
        <button type="button" className="icon-button reader-back" onClick={onClose} aria-label="Close reader">
          <ArrowLeftIcon className="mobile-only-icon" />
          <CloseIcon className="desktop-only-icon" />
        </button>
        <div className="reader-title">
          <TitleHeading ref={headingRef} tabIndex={-1} title={title || single.subject}>
            {title || single.subject}
          </TitleHeading>
          <div className="reader-subtitle">
            {isConversation
              ? plural(messages.length, "message")
              : isNote
                ? formatFullDate(single.sent_at ?? single.received_at)
                : single.folder_path}
            {totalAttachments > 0 ? ` · ${plural(totalAttachments, "attachment")}` : ""}
          </div>
        </div>
        <div className="reader-actions">
          {theme === "dark" && hasHtml ? (
            <button
              type="button"
              className="button compact"
              aria-pressed={darkPaper}
              onClick={togglePaper}
            >
              {darkPaper ? "Original colors" : "Dark paper"}
            </button>
          ) : null}
          <PdfDownload url={pdfUrl ?? api.messagePdfUrl(single.id)} />
          <button type="button" className="button compact" onClick={() => window.print()}>
            Print
          </button>
          {isConversation ? (
            <button type="button" className="button compact" onClick={toggleAll}>
              {allOpen ? "Collapse all" : "Expand all"}
            </button>
          ) : null}
        </div>
      </header>

      <div className="reader-scroll">
        {isContact ? <ContactDetails message={single} /> : isTask ? <TaskDetails message={single} /> : null}

        {messages.map((message) => {
          const open = expanded.has(message.id) || messages.length === 1;
          const isEvent = message.kind === "appointment" || message.kind === "meeting";
          const skipBody = !hasContent(message) && messages.length === 1 && hideMessageHeader;
          return (
            <div className={`message-stack ${open ? "open" : ""}`} key={message.id}>
              {isEvent && (open || messages.length === 1) ? <EventDetails message={message} /> : null}
              {skipBody ? null : open ? (
                <MessageBody
                  message={message}
                  showHeader={!hideMessageHeader}
                  showPdfTool={isConversation}
                  collapsible={isConversation}
                  darkPaper={useDarkPaper}
                  onCollapse={() => toggle(message.id)}
                />
              ) : (
                <button type="button" className="collapsed-message" onClick={() => toggle(message.id)}>
                  <Avatar name={message.sender_name} size={28} />
                  <span className="collapsed-name">{displayName(message.sender_name)}</span>
                  <span className="collapsed-snippet">{message.snippet || "No preview text"}</span>
                  <span className="collapsed-date">{formatFullDate(message.sent_at)}</span>
                </button>
              )}
            </div>
          );
        })}

        <footer className="reader-footer">
          <span>{subtitle || single.folder_path}</span>
          <span>{formatBytes(totalSize)}</span>
        </footer>
      </div>
    </section>
  );
}
