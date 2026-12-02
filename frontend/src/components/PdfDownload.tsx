import { useState } from "react";
import type { ReactNode } from "react";
import { downloadFile } from "../api";

export function PdfDownload({url, children, className = "button compact"}: {
  url:string; children?:ReactNode; className?:string;
}) {
  const [busy,setBusy] = useState(false);
  const [error,setError] = useState<string | null>(null);
  async function save() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try { await downloadFile(url); }
    catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setBusy(false); }
  }
  return (
    <span className="pdf-download">
      <button type="button" className={className} disabled={busy} onClick={() => void save()}>
        {busy ? "Creating PDF…" : children ?? "Save PDF"}
      </button>
      {error ? <span className="error-text" role="alert">{error}</span> : null}
    </span>
  );
}
