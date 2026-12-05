import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { useArchiveApi } from "../api";
import { useFocusTrap } from "../lib/focus";
import { PdfDownload } from "./PdfDownload";
import { CloseIcon, DownloadIcon } from "./Icons";

type QueryValue = string | number | boolean | undefined;

interface Props {
  summary: string;
  params: Record<string, QueryValue>;
  formats?: string[];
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
    description: "Appointments and meetings with their recurrence rules, for any calendar app.",
  },
  {
    format: "vcf",
    title: "Contacts (.vcf)",
    description: "Name, email, phone, company, title, and department as vCards.",
  },
];

export function ExportDialog({ summary, params, formats, onClose }: Props) {
  const api = useArchiveApi();
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(true, dialogRef);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const options = formats ? FORMATS.filter((option) => formats.includes(option.format)) : FORMATS;

  return createPortal(
    <div
      className="modal-backdrop"
      onClick={onClose}
      role="presentation"
      onKeyDown={(event) => {
        if (event.key === "Escape") onClose();
      }}
    >
      <div
        className="modal export-modal"
        role="dialog"
        aria-modal="true"
        aria-label="Export current view"
        ref={dialogRef}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          // Escape has to be handled here: stopPropagation below keeps it from
          // ever reaching the window listener above.
          if (event.key === "Escape") onClose();
          event.stopPropagation();
        }}
      >
        <header className="modal-header">
          <div className="preview-title">
            <strong>Export current view</strong>
            <span>{summary}</span>
          </div>
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close export">
            <CloseIcon size={18} />
          </button>
        </header>
        <div className="export-options">
          {options.map((option) => option.format === "pdf" ? (
            <PdfDownload key={option.format} url={api.exportUrl(params, "pdf")} className="export-option">
              <DownloadIcon size={18} /><span><strong>{option.title}</strong><small>{option.description}</small></span>
            </PdfDownload>
          ) : (
            <a
              key={option.format}
              className="export-option"
              href={api.exportUrl(params, option.format)}
              download
              onClick={() => window.setTimeout(onClose, 0)}
            >
              <DownloadIcon size={18} />
              <span>
                <strong>{option.title}</strong>
                <small>{option.description}</small>
              </span>
            </a>
          ))}
        </div>
        <p className="export-note">
          Exports the current folder, search, and filters. Up to 5,000 items per file;
          attachments are included in EML and MBOX exports. PDF exports include up to 500 items and 5 million text characters; narrow the filters for larger views.
        </p>
      </div>
    </div>,
    document.body,
  );
}
