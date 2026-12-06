import { useState } from "react";
import type { ReactNode } from "react";
import { downloadFile } from "../api";

interface Props {
  url: string;
  children?: ReactNode;
  className?: string;
  ariaLabel?: string;
  busyLabel?: string;
  hideInlineError?: boolean;
  onError?: (message: string | null) => void;
  onDone?: () => void;
}

export function PdfDownload({
  url,
  children,
  className = "button compact",
  ariaLabel,
  busyLabel = "Creating PDF…",
  hideInlineError = false,
  onError,
  onDone,
}: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  async function save() {
    if (busy) return;
    setBusy(true);
    setError(null);
    onError?.(null);
    try {
      await downloadFile(url);
      onDone?.();
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : String(reason);
      setError(message);
      onError?.(message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <span className="pdf-download">
      <button
        type="button"
        className={className}
        disabled={busy}
        aria-busy={busy}
        aria-label={ariaLabel}
        onClick={() => void save()}
      >
        {busy ? busyLabel : children ?? "Save PDF"}
      </button>
      {!hideInlineError && error ? <span className="error-text" role="alert">{error}</span> : null}
    </span>
  );
}
