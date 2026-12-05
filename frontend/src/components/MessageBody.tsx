import { useEffect, useMemo, useRef, useState } from "react";
import type { MessageDetail } from "../types";
import { useArchiveApi } from "../api";
import { displayName, emailOf } from "../lib/format";
import { PdfDownload } from "./PdfDownload";
import { AddressList } from "./Address";
import { Avatar } from "./Avatar";
import { Attachments } from "./Attachments";
import { DownloadIcon, EyeIcon, MoreIcon, PaperclipIcon } from "./Icons";

interface Props {
  message: MessageDetail;
  expanded?: boolean;
  onToggle?: () => void;
  showHeader?: boolean;
}

export function MessageBody({ message, expanded = true, onToggle, showHeader = true }: Props) {
  const api = useArchiveApi();
  const [showQuoted, setShowQuoted] = useState(false);
  const [showImages, setShowImages] = useState(false);
  const [showAllRecipients, setShowAllRecipients] = useState(false);
  const articleRef = useRef<HTMLElement>(null);

  const blockedImages = useMemo(
    () => (message.body_html.match(/data-remote-src=/g) ?? []).length,
    [message.body_html],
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

  const hiddenRecipients = Math.max(message.to.length - 1, 0);
  const shownRecipients = showAllRecipients ? message.to : message.to.slice(0, 1);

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
              <PdfDownload url={api.messagePdfUrl(message.id)} className="message-tool">PDF</PdfDownload>
              <a
                className="message-tool"
                href={api.emlUrl(message.id)}
                download
                title="Save as .eml"
                aria-label="Save message as .eml"
              >
                <DownloadIcon size={14} />
              </a>
            </div>
            <div className={`message-recipients${showAllRecipients ? " expanded" : ""}`}>
              <span className="recipient-text" title={message.to.join(", ")}>
                to{" "}
                {shownRecipients.length ? (
                  <AddressList values={shownRecipients} />
                ) : (
                  "undisclosed recipients"
                )}
                {message.cc.length ? (
                  <span className="cc">
                    {" · cc "}
                    <AddressList values={message.cc} />
                  </span>
                ) : null}
              </span>
              {hiddenRecipients > 0 ? (
                <button
                  type="button"
                  className="recipient-toggle"
                  aria-expanded={showAllRecipients}
                  onClick={() => setShowAllRecipients((value) => !value)}
                >
                  {showAllRecipients ? "less" : `+${hiddenRecipients} more`}
                </button>
              ) : null}
            </div>
          </div>
        </header>
      ) : null}

      {message.unavailable ? <p className="error-text" role="alert">This item could not be read from the archive. Try a complete copy or repair a copy with Outlook.</p> : null}
      {message.body_oversized ? (
        <div className="image-notice">
          <span>This message is very large; showing its plain-text body instead of full HTML.</span>
        </div>
      ) : null}

      {message.headers ? (
        <details className="message-headers">
          <summary>Message headers</summary>
          <pre>{message.headers}</pre>
        </details>
      ) : null}

      {blockedImages > 0 ? (
        <div className="image-notice">
          <EyeIcon size={14} />
          <span>
            {blockedImages} remote image{blockedImages === 1 ? "" : "s"}{" "}
            {showImages ? "shown" : "blocked"}
          </span>
          {showImages ? null : (
            <button type="button" onClick={() => setShowImages(true)}>
              Show images
            </button>
          )}
        </div>
      ) : null}

      {message.body_kind === "html" && html ? (
        <div className="email-body" dangerouslySetInnerHTML={{ __html: html }} />
      ) : message.body_text ? (
        <pre className={`email-text ${message.body_kind === "rtf" ? "rtf" : ""}`}>{message.body_text}</pre>
      ) : attachments.length ? null : (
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
                className="email-body quoted"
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
              <a className="attachment-zip" href={api.attachmentsZipUrl(message.id)} download>
                Save all
              </a>
            ) : null}
          </div>
          <Attachments messageId={message.id} attachments={attachments} />
        </div>
      ) : null}
    </article>
  );
}
