import { useEffect, useMemo, useRef, useState } from "react";
import type { MessageDetail } from "../types";
import { downloadFile, useArchiveApi } from "../api";
import { displayName, emailOf } from "../lib/format";
import { PdfDownload } from "./PdfDownload";
import { AddressDetails } from "./Address";
import { Avatar } from "./Avatar";
import { Attachments } from "./Attachments";
import { AlertIcon, DownloadIcon, EyeIcon, MoreIcon, PaperclipIcon } from "./Icons";

interface Props {
  message: MessageDetail;
  expanded?: boolean;
  onToggle?: () => void;
  showHeader?: boolean;
  showPdfTool?: boolean;
  collapsible?: boolean;
  onCollapse?: () => void;
  darkPaper?: boolean;
}

export function MessageBody({
  message,
  expanded = true,
  onToggle,
  showHeader = true,
  showPdfTool = true,
  collapsible = false,
  onCollapse,
  darkPaper = false,
}: Props) {
  const api = useArchiveApi();
  const [showQuoted, setShowQuoted] = useState(false);
  const [showImages, setShowImages] = useState(false);
  const [showHeaders, setShowHeaders] = useState(false);
  const [toolError, setToolError] = useState<string | null>(null);
  const [zipBusy, setZipBusy] = useState(false);
  const [zipError, setZipError] = useState<string | null>(null);
  const articleRef = useRef<HTMLElement>(null);

  useEffect(() => {
    void message.id;
    setShowQuoted(false);
    setShowImages(false);
    setShowHeaders(false);
    setToolError(null);
    setZipError(null);
  }, [message.id]);

  const blockedImages = useMemo(
    () =>
      (message.body_html.match(/data-remote-src=/g) ?? []).length +
      (message.quoted_html.match(/data-remote-src=/g) ?? []).length,
    [message.body_html, message.quoted_html],
  );

  const html = useMemo(() => {
    if (!showImages) return message.body_html;
    return message.body_html.replace(
      /data-remote-src="([^"]*)"/g,
      (_match, src: string) => `src="${src}" data-remote-src="${src}"`,
    );
  }, [message.body_html, showImages]);

  const quotedHtml = useMemo(() => {
    if (!showQuoted || !message.quoted_html) return "";
    if (!showImages) return message.quoted_html;
    return message.quoted_html.replace(
      /data-remote-src="([^"]*)"/g,
      (_match, src: string) => `src="${src}" data-remote-src="${src}"`,
    );
  }, [message.quoted_html, showImages, showQuoted]);

  useEffect(() => {
    if (!expanded || (!html && !quotedHtml)) return;
    articleRef.current?.querySelectorAll("a").forEach((anchor) => {
      anchor.target = "_blank";
      anchor.rel = "noreferrer noopener";
    });
  }, [html, quotedHtml, expanded]);

  const attachments = message.attachments.filter((item) => !item.inline);
  const hasQuoted = Boolean(message.quoted_html || message.quoted_text);

  async function saveAllAttachments() {
    if (zipBusy) return;
    setZipBusy(true);
    setZipError(null);
    try {
      await downloadFile(api.attachmentsZipUrl(message.id));
    } catch (reason) {
      setZipError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setZipBusy(false);
    }
  }

  if (!expanded && onToggle) {
    return (
      <button type="button" className="collapsed-message" onClick={onToggle}>
        <Avatar name={message.sender_name} size={26} />
        <span className="collapsed-snippet">{message.snippet || "Show this message"}</span>
      </button>
    );
  }

  return (
    <article className="message-card" ref={articleRef}>
      {showHeader ? (
        <header className="message-head">
          <Avatar name={message.sender_name || message.sender_email} size={38} />
          <div className="message-head-main">
            <div className="message-head-line">
              <strong>{displayName(message.sender_name || message.sender_email)}</strong>
              {message.sender_email && emailOf(message.sender_email) !== displayName(message.sender_name || message.sender_email) ? (
                <span className="message-email">{emailOf(message.sender_email)}</span>
              ) : null}
              <span className="message-date">
                {message.sent_at
                  ? new Date(message.sent_at).toLocaleString(undefined, {
                      month: "short",
                      day: "numeric",
                      year: "numeric",
                      hour: "numeric",
                      minute: "2-digit",
                    })
                  : ""}
              </span>
              {showPdfTool ? (
                <PdfDownload
                  url={api.messagePdfUrl(message.id)}
                  className="message-tool"
                  ariaLabel="Save message as PDF"
                  busyLabel="…"
                  hideInlineError
                  onError={setToolError}
                >
                  PDF
                </PdfDownload>
              ) : null}
              <a
                className="message-tool"
                href={api.emlUrl(message.id)}
                download
                title="Save as .eml"
                aria-label="Save message as .eml"
              >
                <DownloadIcon size={14} />
              </a>
              {message.headers ? (
                <button
                  type="button"
                  className={`message-tool message-tool-text${showHeaders ? " active" : ""}`}
                  aria-expanded={showHeaders}
                  aria-controls={`message-headers-${message.id}`}
                  onClick={() => setShowHeaders((value) => !value)}
                  title={showHeaders ? "Hide raw message headers" : "Show raw message headers"}
                >
                  Headers
                </button>
              ) : null}
              {collapsible && onCollapse ? (
                <button
                  type="button"
                  className="message-tool message-tool-text"
                  onClick={onCollapse}
                  aria-label="Collapse message"
                  title="Collapse message"
                >
                  Collapse
                </button>
              ) : null}
            </div>
            <div className="message-recipients">
              <AddressDetails
                values={message.to}
                label={<span className="recipient-label">to</span>}
                collapsedLimit={3}
              />
              {message.cc.length ? (
                <AddressDetails
                  values={message.cc}
                  label={<span className="recipient-label cc">cc</span>}
                  collapsedLimit={2}
                />
              ) : null}
            </div>
          </div>
        </header>
      ) : null}

      {toolError ? <p className="message-tool-error" role="alert">{toolError}</p> : null}

      {showHeader && showHeaders && message.headers ? (
        <section
          id={`message-headers-${message.id}`}
          className="message-headers"
          aria-label="Message headers"
        >
          <div className="message-headers-head">
            <span>Message headers</span>
            <button
              type="button"
              className="message-headers-close"
              onClick={() => setShowHeaders(false)}
              aria-label="Hide message headers"
            >
              Hide
            </button>
          </div>
          <pre>{message.headers}</pre>
        </section>
      ) : null}

      {message.unavailable ? (
        <div className="message-alert" role="alert">
          <AlertIcon size={15} />
          <span>This item could not be read from the archive. Try a complete copy or repair a copy with Outlook.</span>
        </div>
      ) : null}
      {message.body_oversized ? (
        <div className="image-notice">
          <span>This message is very large; showing its plain-text body instead of full HTML.</span>
        </div>
      ) : null}

      {blockedImages > 0 ? (
        <div className="image-notice">
          <EyeIcon size={14} />
          <span>
            {blockedImages} remote image{blockedImages === 1 ? "" : "s"}{" "}
            {showImages ? "shown" : "blocked"}
          </span>
          <button
            type="button"
            onClick={() => {
              const next = !showImages;
              setShowImages(next);
              if (next && !message.body_html.includes("data-remote-src=") && message.quoted_html.includes("data-remote-src=")) {
                setShowQuoted(true);
              }
            }}
          >
            {showImages ? "Hide images" : "Show images"}
          </button>
        </div>
      ) : null}

      {message.body_kind === "html" && html ? (
        <div
          className={`email-body${darkPaper ? " dark-paper" : ""}`}
          dangerouslySetInnerHTML={{ __html: html }}
        />
      ) : message.body_text ? (
        <pre className={`email-text ${message.body_kind === "rtf" ? "rtf" : ""}`}>{message.body_text}</pre>
      ) : attachments.length || message.unavailable ? null : (
        <p className="email-empty">This item has no readable body.</p>
      )}

      {hasQuoted ? (
        <div className="quoted-block">
          <button type="button" className="quoted-toggle" onClick={() => setShowQuoted((value) => !value)}>
            <MoreIcon size={16} />
            {showQuoted ? "Hide trimmed content" : "Show trimmed content"}
          </button>
          {showQuoted ? (
            quotedHtml ? (
              <div
                className={`email-body quoted${darkPaper ? " dark-paper" : ""}`}
                dangerouslySetInnerHTML={{ __html: quotedHtml }}
              />
            ) : (
              <pre className="email-text quoted">{message.quoted_text}</pre>
            )
          ) : null}
        </div>
      ) : null}

      {attachments.length ? (
        <div className="message-attachments">
          <div className="attachment-heading">
            <PaperclipIcon size={14} />
            {attachments.length} attachment{attachments.length === 1 ? "" : "s"}
            {attachments.length > 1 ? (
              <button
                type="button"
                className="attachment-zip"
                disabled={zipBusy}
                aria-busy={zipBusy}
                onClick={() => void saveAllAttachments()}
              >
                {zipBusy ? "Archiving…" : "Save all"}
              </button>
            ) : null}
          </div>
          {zipError ? <p className="message-tool-error" role="alert">{zipError}</p> : null}
          <Attachments messageId={message.id} attachments={attachments} />
        </div>
      ) : null}
    </article>
  );
}
