import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { downloadFile, useArchiveApi } from "../api";
import { useFocusTrap } from "../lib/focus";
import { CloseIcon, DownloadIcon } from "./Icons";

type QueryValue = string | number | boolean | undefined;

interface Props {
  summary: string;
  params: Record<string, QueryValue>;
  formats?: string[];
  totalCount?: number;
  onClose: () => void;
}

const FORMATS = [
  { format: "pdf", title: "PDF reading copy", description: "Searchable text, headers, quoted replies and attachment inventory. No remote images." },
  {
    format: "csv",
    title: "CSV index",
    description: "One row per message: folder, sender, recipients, date, size, attachments.",
  },
  {
    format: "eml-zip",
    title: "EML archive (.zip)",
    description: "Every message as a standards-based .eml file, folder structure preserved.",
  },
  {
    format: "mbox",
    title: "MBOX",
    description: "One mailbox file for Thunderbird, Apple Mail, or archival import.",
  },
  {
    format: "ics",
    title: "Calendar (.ics)",
    description: "Appointments and recurring events with their recurrence rules, for any calendar app.",
  },
  {
    format: "vcf",
    title: "Contacts (.vcf)",
    description: "Name, email, phone, company, title, and department as vCards.",
  },
];

export function ExportDialog({ summary, params, formats, totalCount, onClose }: Props) {
  const api = useArchiveApi();
  const dialogRef = useRef<HTMLDivElement>(null);
  const [busyFormat, setBusyFormat] = useState<string | null>(null);
  const [exportError, setExportError] = useState<string | null>(null);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  useFocusTrap(true, dialogRef);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const options = formats ? FORMATS.filter((option) => formats.includes(option.format)) : FORMATS;
  const pdfOverLimit = Boolean(
    totalCount !== undefined && totalCount > 500 && options.some((option) => option.format === "pdf"),
  );
  const batchOverLimit = Boolean(totalCount !== undefined && totalCount > 5000);

  async function startExport(format: string, title: string) {
    if (busyFormat) return;
    setBusyFormat(format);
    setExportError(null);
    setStatusNote(`Preparing ${title}…`);
    try {
      await downloadFile(api.exportUrl(params, format));
      setStatusNote(`Download started for ${title}.`);
    } catch (reason) {
      setStatusNote(null);
      setExportError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusyFormat(null);
    }
  }

  return createPortal(
    <div
      className="modal-backdrop"
      onMouseDown={onClose}
      role="presentation"
      onKeyDown={(event) => {
        if (event.key === "Escape") onClose();
      }}
    >
      <div
        className="modal export-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="export-modal-title"
        ref={dialogRef}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          // Escape has to be handled here: stopPropagation below keeps it from
          // ever reaching the window listener above.
          if (event.key === "Escape") onClose();
          event.stopPropagation();
        }}
      >
        <header className="modal-header">
          <div className="preview-title">
            <h2 id="export-modal-title">Export current view</h2>
            <span>{summary}</span>
          </div>
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close export">
            <CloseIcon size={18} />
          </button>
        </header>

        {pdfOverLimit || batchOverLimit ? (
          <p className="export-warning" role="note">
            {batchOverLimit
              ? "This view has over 5,000 items. Narrow the folder, search, or date range if you need a complete archive."
              : "This view has over 500 items. PDF exports reject more than 500 items; narrow your filters or choose CSV/EML/MBOX."}
          </p>
        ) : null}

        <div className="export-options">
          {options.map((option) => {
            const busy = busyFormat === option.format;
            return (
              <button
                key={option.format}
                type="button"
                className="export-option"
                disabled={Boolean(busyFormat)}
                aria-busy={busy}
                onClick={() => void startExport(option.format, option.title)}
              >
                <DownloadIcon size={18} />
                <span>
                  <strong>{busy ? `Preparing ${option.title}…` : option.title}</strong>
                  <small>{option.description}</small>
                </span>
              </button>
            );
          })}
        </div>

        {statusNote ? <p className="export-status" role="status">{statusNote}</p> : null}
        {exportError ? <p className="error-text export-feedback" role="alert">{exportError}</p> : null}

        <p className="export-note">
          Exports the current folder, search, and filters. Up to 5,000 items per file;
          attachments are included in EML and MBOX exports. PDF exports include up to 500 items and 5 million text characters.
        </p>
      </div>
    </div>,
    document.body,
  );
}
