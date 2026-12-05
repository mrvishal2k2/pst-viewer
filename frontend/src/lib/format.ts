const MONTHS = [
  "Jan", "Feb", "Mar", "Apr", "May", "Jun",
  "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

export function parseDate(value: string | null | undefined): Date | null {
  if (!value) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

/** Local calendar day -> UTC timestamp, so server-side date filters match the UI. */
export function localDayStart(value: string): string | undefined {
  if (!value) return undefined;
  const date = new Date(`${value}T00:00:00`);
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
}

export function localDayEnd(value: string): string | undefined {
  if (!value) return undefined;
  const date = new Date(`${value}T23:59:59.999`);
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
}

export function formatListDate(value: string | null | undefined): string {
  const date = parseDate(value);
  if (!date) return "";
  const now = new Date();
  const sameDay =
    date.getDate() === now.getDate() &&
    date.getMonth() === now.getMonth() &&
    date.getFullYear() === now.getFullYear();
  if (sameDay) {
    return date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  }
  if (date.getFullYear() === now.getFullYear()) {
    return `${MONTHS[date.getMonth()]} ${date.getDate()}`;
  }
  return `${date.getDate()} ${MONTHS[date.getMonth()]} ${date.getFullYear()}`;
}

export function formatFullDate(value: string | null | undefined): string {
  const date = parseDate(value);
  if (!date) return "";
  return `${WEEKDAYS[date.getDay()]}, ${MONTHS[date.getMonth()]} ${date.getDate()}, ${date.getFullYear()}, ${date.toLocaleTimeString(
    undefined,
    { hour: "numeric", minute: "2-digit" },
  )}`;
}

export function formatTime(value: string | null | undefined): string {
  const date = parseDate(value);
  if (!date) return "";
  return date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export function formatDay(value: string | null | undefined): string {
  const date = parseDate(value);
  if (!date) return "No date";
  return `${WEEKDAYS[date.getDay()]}, ${MONTHS[date.getMonth()]} ${date.getDate()}, ${date.getFullYear()}`;
}

export function dayKey(value: string | null | undefined): string {
  const date = parseDate(value);
  if (!date) return "undated";
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(
    date.getDate(),
  ).padStart(2, "0")}`;
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0 || !Number.isFinite(bytes)) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** index;
  return `${value >= 10 || index === 0 ? Math.round(value) : value.toFixed(1)} ${units[index]}`;
}

export function initials(name: string): string {
  const cleaned = name.replace(/["']/g, "").trim();
  if (!cleaned) return "?";
  const pieces = cleaned.split(/[\s,@<>._-]+/).filter(Boolean);
  if (!pieces.length) return "?";
  if (pieces.length === 1) return pieces[0].slice(0, 2).toUpperCase();
  return (pieces[0][0] + pieces[pieces.length - 1][0]).toUpperCase();
}

export function avatarHue(seed: string): number {
  let hash = 0;
  for (let index = 0; index < seed.length; index += 1) {
    hash = (hash * 31 + seed.charCodeAt(index)) % 360;
  }
  return hash;
}

export function displayName(value: string): string {
  const match = value.match(/^(.*?)<([^>]+)>/);
  if (match) {
    const name = match[1].trim().replace(/^["']+|["']+$/g, "");
    return name || match[2].trim();
  }
  return value.trim().replace(/^["']+|["']+$/g, "");
}

/** Split a "Name <email>" address into its parts, keeping both for display. */
export function addressParts(value: string): { name: string; email: string } {
  const match = value.match(/^(.*?)<([^>]+)>/);
  if (match) {
    const name = match[1].trim().replace(/^["']+|["']+$/g, "");
    const email = match[2].trim();
    return { name: name || email, email };
  }
  const cleaned = value.trim().replace(/^["']+|["']+$/g, "");
  return { name: cleaned, email: cleaned.includes("@") ? cleaned : "" };
}

export function emailOf(value: string): string {
  const match = value.match(/<([^>]+)>/);
  return (match ? match[1] : value).trim();
}

export function participantLabel(participants: string[]): string {
  if (!participants.length) return "Unknown sender";
  const names = participants.map(displayName);
  if (names.length <= 2) return names.join(", ");
  return `${names.slice(0, 2).join(", ")} +${names.length - 2}`;
}

export function plural(count: number, singular: string, pluralForm?: string): string {
  return `${count} ${count === 1 ? singular : pluralForm ?? `${singular}s`}`;
}
