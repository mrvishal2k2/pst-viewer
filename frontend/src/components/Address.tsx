import { useEffect, useState, type ReactNode } from "react";
import { addressParts } from "../lib/format";

/** Render "Name <email>" as a name plus its address, so neither is lost. */
export function Address({ value, plain = false }: { value: string; plain?: boolean }) {
  const { name, email } = addressParts(value);
  if (!email || email === name) return <span className="address">{name}</span>;
  if (plain) return <span className="address">{email}</span>;
  return (
    <span className="address" title={email}>
      <span className="address-name">{name}</span>
      <span className="address-email">{email}</span>
    </span>
  );
}

/**
 * A list of addresses that wraps.
 *
 * Each entry is its own inline-block and carries its own separator. The old
 * version put separators in as bare text nodes between entries inside a
 * `nowrap` + ellipsis container, so everything after the first address was
 * clipped away with no way to reach it.
 */
export function AddressList({
  values,
  limit,
  separator = ",",
}: {
  values: string[];
  limit?: number;
  separator?: string;
}) {
  const shown = limit === undefined ? values : values.slice(0, limit);
  return (
    <>
      {shown.map((value, index) => (
        <span className="address-item" key={`${value}-${index}`}>
          <Address value={value} />
          {index < shown.length - 1 ? <span className="address-sep">{separator}</span> : null}
        </span>
      ))}
    </>
  );
}

/**
 * Addresses that wrap onto as many lines as they need, with a toggle once the
 * list gets long. A 400-attendee meeting invitation still needs a way in, so
 * the toggle expands in place rather than being a bare "+394" dead end.
 */
export function AddressDetails({
  values,
  label,
  collapsedLimit = 4,
  empty = "undisclosed recipients",
}: {
  values: string[];
  label?: ReactNode;
  collapsedLimit?: number;
  empty?: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const [printing, setPrinting] = useState(false);
  useEffect(() => {
    const onBefore = () => setPrinting(true);
    const onAfter = () => setPrinting(false);
    window.addEventListener("beforeprint", onBefore);
    window.addEventListener("afterprint", onAfter);
    return () => {
      window.removeEventListener("beforeprint", onBefore);
      window.removeEventListener("afterprint", onAfter);
    };
  }, []);
  const canExpand = values.length > collapsedLimit;
  const shown = expanded || printing || !canExpand ? values : values.slice(0, collapsedLimit);
  const hidden = values.length - collapsedLimit;

  if (!values.length) {
    return (
      <div className="address-details">
        {label}
        <span className="address-items">{empty}</span>
      </div>
    );
  }

  return (
    <div
      className={`address-details${expanded ? " expanded" : ""}${values.length > 30 ? " long" : ""}`}
    >
      {label}
      <span className="address-items">
        <AddressList values={shown} />
        {canExpand && !expanded ? <span className="address-sep">…</span> : null}
      </span>
      {canExpand ? (
        <button
          type="button"
          className="recipient-toggle"
          aria-expanded={expanded}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? "Show less" : `+${hidden.toLocaleString()} more`}
        </button>
      ) : null}
    </div>
  );
}
