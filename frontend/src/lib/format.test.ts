import { describe, expect, it } from "vitest";
import {
  avatarHue,
  dayKey,
  displayName,
  emailOf,
  formatBytes,
  initials,
  localDayEnd,
  localDayStart,
  parseDate,
  participantLabel,
  plural,
} from "./format";

describe("format utilities", () => {
  it("parses valid dates and rejects invalid ones", () => {
    expect(parseDate(null)).toBeNull();
    expect(parseDate("")).toBeNull();
    expect(parseDate("not-a-date")).toBeNull();
    expect(parseDate("2026-05-05T10:00:00Z")).toBeInstanceOf(Date);
  });

  it("formats byte counts safely across units and edge cases", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(-100)).toBe("0 B");
    expect(formatBytes(Number.NaN)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(12 * 1024)).toBe("12 KB");
    expect(formatBytes(2.5 * 1024 * 1024)).toBe("2.5 MB");
  });

  it("computes initials safely even for punctuation-only strings", () => {
    expect(initials("")).toBe("?");
    expect(initials("   ")).toBe("?");
    expect(initials("<>")).toBe("?");
    expect(initials("---")).toBe("?");
    expect(initials("Alice")).toBe("AL");
    expect(initials("Alice Smith")).toBe("AS");
    expect(initials('"Bandaru, Vinay" <vinay@example.com>')).toBe("BC");
  });

  it("extracts display names and emails cleanly", () => {
    expect(displayName('"Alice Smith" <alice@example.com>')).toBe("Alice Smith");
    expect(displayName("<alice@example.com>")).toBe("alice@example.com");
    expect(displayName('"Quoted Name"')).toBe("Quoted Name");
    expect(emailOf('"Alice Smith" <alice@example.com>')).toBe("alice@example.com");
    expect(emailOf("alice@example.com")).toBe("alice@example.com");
  });

  it("formats participant labels and plurals", () => {
    expect(participantLabel([])).toBe("Unknown sender");
    expect(participantLabel(["Alice", "Bob"])).toBe("Alice, Bob");
    expect(participantLabel(["Alice", "Bob", "Charlie", "Dana"])).toBe("Alice, Bob +2");
    expect(plural(1, "message")).toBe("1 message");
    expect(plural(3, "message")).toBe("3 messages");
  });

  it("converts a local calendar day to UTC bounds", () => {
    expect(localDayStart("2026-05-05")).toBe(new Date(2026, 4, 5, 0, 0, 0).toISOString());
    expect(localDayEnd("2026-05-05")).toBe(new Date(2026, 4, 5, 23, 59, 59, 999).toISOString());
    expect(localDayStart("")).toBeUndefined();
    expect(localDayStart("not-a-date")).toBeUndefined();
    expect(localDayEnd("not-a-date")).toBeUndefined();
  });

  it("computes deterministic avatar hues and day keys", () => {
    expect(avatarHue("Alice")).toBeGreaterThanOrEqual(0);
    expect(avatarHue("Alice")).toBeLessThan(360);
    expect(dayKey(null)).toBe("undated");
    expect(dayKey("2026-05-05T12:00:00")).toBe("2026-05-05");
  });
});

