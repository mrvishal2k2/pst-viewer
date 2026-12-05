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

export function AddressList({
  values,
  limit,
  separator = ", ",
}: {
  values: string[];
  limit?: number;
  separator?: string;
}) {
  const shown = limit === undefined ? values : values.slice(0, limit);
  return (
    <>
      {shown.map((value, index) => (
        <span key={`${value}-${index}`}>
          {index > 0 ? separator : null}
          <Address value={value} />
        </span>
      ))}
    </>
  );
}
