import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Attachment } from "../types";
import { useArchiveApi } from "../api";
import { useFocusTrap } from "../lib/focus";
import { formatBytes } from "../lib/format";
import { CloseIcon, DownloadIcon, EyeIcon } from "./Icons";

interface Props {
  messageId: string;
  attachments: Attachment[];
}

function extensionOf(name: string): string {
  return name.split(".").pop()?.toLowerCase() ?? "";
}

function badge(mime: string, name: string): string {
  const extension = extensionOf(name);
  if (mime.startsWith("image/")) return "IMG";
  if (mime === "application/pdf" || extension === "pdf") return "PDF";
  if (extension === "doc" || extension === "docx") return "DOC";
  if (extension === "xls" || extension === "xlsx" || extension === "csv") return "XLS";
  if (extension === "ppt" || extension === "pptx") return "PPT";
  if (["zip", "rar", "7z", "gz"].includes(extension)) return "ZIP";
  if (extension === "msg" || extension === "eml") return "MAIL";
  if (mime.startsWith("text/")) return "TXT";
  return "FILE";
}

const OFFICE_MIMES = new Set([
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  "application/vnd.openxmlformats-officedocument.presentationml.presentation",
]);

function isImage(attachment: Attachment): boolean {
  const base = attachment.mime_type.split(";", 1)[0].trim().toLowerCase();
  return base.startsWith("image/") && base !== "image/svg+xml";
}

function isPdf(attachment: Attachment): boolean {
  return attachment.mime_type === "application/pdf" || extensionOf(attachment.name) === "pdf";
}

function isText(attachment: Attachment): boolean {
  const extension = extensionOf(attachment.name);
  return (
    attachment.mime_type.startsWith("text/") ||
    attachment.mime_type === "application/json" ||
    ["json", "csv", "txt", "md", "log", "xml", "yaml", "yml"].includes(extension)
  );
}

function isOffice(attachment: Attachment): boolean {
  const base = attachment.mime_type.split(";", 1)[0].trim().toLowerCase();
  return ["docx", "xlsx", "pptx"].includes(extensionOf(attachment.name)) || OFFICE_MIMES.has(base);
}

function isPreviewable(attachment: Attachment): boolean {
  return isImage(attachment) || isPdf(attachment) || isText(attachment) || isOffice(attachment);
}

function prettyText(text: string, attachment: Attachment): string {
  const extension = extensionOf(attachment.name);
  if (attachment.mime_type === "application/json" || extension === "json") {
    try {
      return JSON.stringify(JSON.parse(text), null, 2);
    } catch {
      return text;
    }
  }
  return text;
}

function PreviewModal({
  messageId,
  attachment,
  onClose,
}: {
  messageId: string;
  attachment: Attachment;
  onClose: () => void;
}) {
  const api = useArchiveApi();
  const contentUrl = api.attachmentUrl(messageId, attachment.id);
  const textMode = isText(attachment);
  const officeMode = isOffice(attachment);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [mediaError, setMediaError] = useState(false);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(true, dialogRef);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => {
      window.removeEventListener("keydown", onKey);
      document.body.style.overflow = previousOverflow;
    };
  }, [onClose]);

  useEffect(() => {
    if (!textMode && !officeMode) return;
    let cancelled = false;
    setText(null);
    setError(null);

    const request = officeMode
      ? api.attachmentPreview(messageId, attachment.id).then((result) =>
          result.truncated ? `${result.text}\n\n… preview truncated` : result.text,
        )
      : fetch(contentUrl).then((response) => {
          if (!response.ok) throw new Error(`Preview failed (${response.status})`);
          return response.text();
        });

    request
      .then((value) => {
        if (!cancelled) setText(officeMode ? value : prettyText(value, attachment));
      })
      .catch((reason) => {
        if (!cancelled) setError(reason instanceof Error ? reason.message : String(reason));
      });
    return () => {
      cancelled = true;
    };
  }, [attachment, contentUrl, messageId, officeMode, textMode, api]);

  return createPortal(
    <div
      className="modal-backdrop preview-backdrop"
      onMouseDown={onClose}
      role="presentation"
      onKeyDown={(event) => {
        if (event.key === "Escape") onClose();
      }}
    >
      <div
        className="modal preview-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="preview-modal-title"
        ref={dialogRef}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          // Escape has to be handled here: stopPropagation below keeps it from
          // ever reaching the window listener.
          if (event.key === "Escape") onClose();
          event.stopPropagation();
        }}
      >
        <header className="modal-header">
          <div className="preview-title">
            <h2 id="preview-modal-title">{attachment.name}</h2>
            <span>
              {formatBytes(attachment.size)} · {attachment.mime_type}
            </span>
          </div>
          <div className="preview-actions">
            <a
              className="button compact"
              href={api.attachmentUrl(messageId, attachment.id, true)}
              download={attachment.name}
            >
              <DownloadIcon size={15} />
              Download
            </a>
            <button type="button" className="icon-button" onClick={onClose} aria-label="Close preview">
              <CloseIcon size={18} />
            </button>
          </div>
        </header>
        <div className="preview-body">
          {isImage(attachment) ? (
            mediaError ? (
              <div className="preview-fallback">
                <p className="preview-error">This image could not be displayed.</p>
                <a
                  className="button compact"
                  href={api.attachmentUrl(messageId, attachment.id, true)}
                  download={attachment.name}
                >
                  <DownloadIcon size={15} />
                  Download
                </a>
              </div>
            ) : (
              <img
                className="preview-image"
                src={contentUrl}
                alt={attachment.name}
                onError={() => setMediaError(true)}
              />
            )
          ) : isPdf(attachment) ? (
            mediaError ? (
              <div className="preview-fallback">
                <p className="preview-error">This PDF could not be previewed inline.</p>
                <a
                  className="button compact"
                  href={api.attachmentUrl(messageId, attachment.id, true)}
                  download={attachment.name}
                >
                  <DownloadIcon size={15} />
                  Download
                </a>
              </div>
            ) : (
              <iframe
                className="preview-frame"
                src={contentUrl}
                title={attachment.name}
                onError={() => setMediaError(true)}
              />
            )
          ) : textMode || officeMode ? (
            error ? (
              <p className="preview-error">{error}</p>
            ) : text === null ? (
              <p className="preview-loading">Loading preview…</p>
            ) : (
              <pre className="preview-text">{text}</pre>
            )
          ) : (
            <p className="preview-error">This file type cannot be previewed here.</p>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}

export function Attachments({ messageId, attachments }: Props) {
  const api = useArchiveApi();
  const [preview, setPreview] = useState<Attachment | null>(null);

  return (
    <>
      <div className="attachment-grid">
        {attachments.map((attachment) => {
          const previewable = isPreviewable(attachment);
          return (
            <div className="attachment-chip" key={attachment.id}>
              <span className="attachment-badge">{badge(attachment.mime_type, attachment.name)}</span>
              <div className="attachment-meta">
                {previewable ? (
                  <button
                    type="button"
                    className="attachment-name attachment-name-button"
                    title={`Preview ${attachment.name}`}
                    onClick={() => setPreview(attachment)}
                  >
                    <span className="attachment-name-text">{attachment.name}</span>
                    <EyeIcon size={13} className="attachment-preview-cue" />
                  </button>
                ) : (
                  <a
                    className="attachment-name"
                    href={api.attachmentUrl(messageId, attachment.id, true)}
                    download={attachment.name}
                    title={`Download ${attachment.name}`}
                  >
                    {attachment.name}
                  </a>
                )}
                <span className="attachment-size">{formatBytes(attachment.size)}</span>
              </div>
              <a
                className="icon-button small"
                href={api.attachmentUrl(messageId, attachment.id, true)}
                download={attachment.name}
                title={`Download ${attachment.name}`}
                aria-label={`Download ${attachment.name}`}
              >
                <DownloadIcon size={15} />
              </a>
            </div>
          );
        })}
      </div>
      {preview ? (
        <PreviewModal
          key={preview.id}
          messageId={messageId}
          attachment={preview}
          onClose={() => setPreview(null)}
        />
      ) : null}
    </>
  );
}
