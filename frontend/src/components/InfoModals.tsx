import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useFocusTrap } from "../lib/focus";
import { CloseIcon } from "./Icons";

const SHORTCUTS = [
  { keys: "/", label: "Focus search box" },
  { keys: "j / ArrowDown", label: "Next conversation or item (from list)" },
  { keys: "k / ArrowUp", label: "Previous conversation or item (from list)" },
  { keys: "u", label: "Toggle Unread filter (in mail views)" },
  { keys: "Esc", label: "Close dialog or clear current selection" },
  { keys: "ArrowLeft / ArrowRight", label: "Resize split pane when divider is focused" },
  { keys: "?", label: "Open keyboard shortcuts & archive guide" },
];

export function ShortcutsModal({ onClose }: { onClose: () => void }) {
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(true, dialogRef);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return createPortal(
    <div className="modal-backdrop" role="presentation" onMouseDown={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-modal-title"
        ref={dialogRef}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") onClose();
          event.stopPropagation();
        }}
      >
        <header className="modal-header">
          <h2 id="shortcuts-modal-title">Shortcuts &amp; archive guide</h2>
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close help">
            <CloseIcon size={18} />
          </button>
        </header>
        <div className="modal-body">
          <div className="shortcuts-grid">
            {SHORTCUTS.map((entry) => (
              <div className="shortcut-row" key={entry.keys}>
                <kbd>{entry.keys}</kbd>
                <span>{entry.label}</span>
              </div>
            ))}
          </div>
          <p className="hint">
            All reading, searching, and exports run locally on this machine in read-only mode.
            Search matches subjects, senders, bodies, and attachment names; quote phrases for exact matches.
          </p>
        </div>
      </div>
    </div>,
    document.body,
  );
}

export function WarningsModal({
  count,
  samples,
  onClose,
}: {
  count: number;
  samples: string[];
  onClose: () => void;
}) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const [copied, setCopied] = useState(false);
  useFocusTrap(true, dialogRef);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function copySamples() {
    const text = samples.length ? samples.join("\n") : `${count} read warnings recorded.`;
    try {
      await navigator.clipboard?.writeText(text);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  return createPortal(
    <div className="modal-backdrop" role="presentation" onMouseDown={onClose}>
      <div
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="warnings-modal-title"
        ref={dialogRef}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape") onClose();
          event.stopPropagation();
        }}
      >
        <header className="modal-header">
          <h2 id="warnings-modal-title">Archive read warnings ({count.toLocaleString()})</h2>
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close warnings">
            <CloseIcon size={18} />
          </button>
        </header>
        <div className="modal-body">
          <p className="hint">
            Some folders or items in this file reported read warnings during indexing and may be incomplete.
          </p>
          {samples.length ? (
            <ul className="warnings-list">
              {samples.map((sample, index) => (
                <li key={`${index}-${sample.slice(0, 24)}`}>{sample}</li>
              ))}
            </ul>
          ) : (
            <p className="hint">No individual sample lines were recorded for these warnings.</p>
          )}
          <div className="modal-actions">
            <button type="button" className="button compact" onClick={() => void copySamples()}>
              {copied ? "Copied" : "Copy details"}
            </button>
            <button type="button" className="button primary compact" onClick={onClose}>
              Done
            </button>
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}
