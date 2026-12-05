import { describe, expect, it } from "vitest";
import type { MessageSummary } from "../types";
import { eventDays, expandEvents, isCalendarItem, isPastEvent } from "./recurrence";

function localIso(year: number, month: number, day: number, hour = 9): string {
  return new Date(year, month - 1, day, hour, 0, 0).toISOString();
}

function summary(overrides: Partial<MessageSummary> = {}): MessageSummary {
  return {
    id: "m1",
    folder_id: "f1",
    folder_path: "Calendar",
    subject: "Standup",
    sender_name: "Alice",
    sender_email: "alice@example.com",
    sent_at: localIso(2026, 1, 5),
    received_at: null,
    is_read: true,
    importance: "normal",
    kind: "appointment",
    message_class: "IPM.Appointment",
    size: 1,
    has_attachments: false,
    attachment_count: 0,
    attachment_names: [],
    snippet: "",
    to: [],
    cc: [],
    start_at: localIso(2026, 1, 5),
    end_at: localIso(2026, 1, 5),
    location: "",
    organizer: "",
    is_recurring: false,
    is_all_day: false,
    flag_status: "",
    contact_name: "",
    contact_email: "",
    contact_phone: "",
    contact_mobile: "",
    contact_company: "",
    contact_title: "",
    contact_department: "",
    contact_office: "",
    contact_manager: "",
    task_status: "",
    task_percent: null,
    task_owner: "",
    is_complete: false,
    completed_at: null,
    recurrence: null,
    ...overrides,
  };
}

function dayKeys(dates: Date[]): string[] {
  return dates.map(
    (date) =>
      `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(
        date.getDate(),
      ).padStart(2, "0")}`,
  );
}

describe("expandEvents", () => {
  it("keeps non-recurring appointments as single events", () => {
    const events = expandEvents([summary()], new Date(2026, 0, 1), new Date(2026, 0, 31));
    expect(events).toHaveLength(1);
    expect(events[0].key).toBe("m1");
  });

  it("expands weekly rules on the listed weekdays", () => {
    const item = summary({
      is_recurring: true,
      recurrence: {
        kind: "weekly",
        weekdays: [1, 3],
        month: null,
        day: null,
        effective: null,
        until: null,
        text: "every Monday and Wednesday",
      },
    });
    const events = expandEvents([item], new Date(2026, 0, 5), new Date(2026, 0, 18));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-01-05",
      "2026-01-07",
      "2026-01-12",
      "2026-01-14",
    ]);
    expect(events.every((event) => event.item.id === "m1")).toBe(true);
    expect(new Set(events.map((event) => event.key)).size).toBe(events.length);
  });

  it("respects the until date and keeps the clock time", () => {
    const item = summary({
      is_recurring: true,
      recurrence: {
        kind: "daily",
        weekdays: [],
        month: null,
        day: null,
        effective: null,
        until: "2026-01-07",
        text: "every day",
      },
    });
    const events = expandEvents([item], new Date(2026, 0, 1), new Date(2026, 0, 31));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-01-05",
      "2026-01-06",
      "2026-01-07",
    ]);
    expect(events[0].start.getHours()).toBe(9);
  });

  it("expands yearly rules on the given month and day", () => {
    const item = summary({
      is_recurring: true,
      start_at: localIso(2026, 12, 22),
      end_at: null,
      recurrence: {
        kind: "yearly",
        weekdays: [],
        month: 12,
        day: 22,
        effective: null,
        until: null,
        text: "Occurs every December 22",
      },
    });
    const events = expandEvents([item], new Date(2026, 11, 1), new Date(2028, 11, 31));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-12-22",
      "2027-12-22",
      "2028-12-22",
    ]);
  });

  it("honours a two-day interval", () => {
    const item = summary({
      is_recurring: true,
      recurrence: {
        kind: "daily",
        interval: 2,
        weekdays: [],
        month: null,
        day: null,
        effective: null,
        until: null,
        text: "every 2 days",
      },
    });
    const events = expandEvents([item], new Date(2026, 0, 1), new Date(2026, 0, 12));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-01-05",
      "2026-01-07",
      "2026-01-09",
      "2026-01-11",
    ]);
  });

  it("honours a two-week interval on the listed weekdays", () => {
    const item = summary({
      is_recurring: true,
      recurrence: {
        kind: "weekly",
        interval: 2,
        weekdays: [1],
        month: null,
        day: null,
        effective: null,
        until: null,
        text: "every 2 weeks on Monday",
      },
    });
    const events = expandEvents([item], new Date(2026, 0, 1), new Date(2026, 1, 2));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-01-05",
      "2026-01-19",
      "2026-02-02",
    ]);
  });

  it("starts recurring events at the base occurrence", () => {
    const item = summary({
      is_recurring: true,
      recurrence: {
        kind: "weekdays",
        weekdays: [1, 2, 3, 4, 5],
        month: null,
        day: null,
        effective: null,
        until: null,
        text: "every weekday",
      },
    });
    const events = expandEvents([item], new Date(2026, 0, 1), new Date(2026, 0, 9));
    expect(dayKeys(events.map((event) => event.start))).toEqual([
      "2026-01-05",
      "2026-01-06",
      "2026-01-07",
      "2026-01-08",
      "2026-01-09",
    ]);
  });
});

describe("calendar filtering", () => {
  it("treats only appointments as calendar entries", () => {
    expect(isCalendarItem(summary({ kind: "appointment" }))).toBe(true);
    expect(isCalendarItem(summary({ kind: "meeting" }))).toBe(false);
    expect(isCalendarItem(summary({ kind: "mail" }))).toBe(false);
  });

  it("treats an event as past only once its day has ended", () => {
    const now = new Date(2026, 0, 10, 12, 0, 0);

    // Earlier today: the calendar keeps today intact.
    const [earlierToday] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 10, 9), end_at: localIso(2026, 1, 10, 10) })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(isPastEvent(earlierToday, now)).toBe(false);

    const [yesterday] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 9, 9), end_at: localIso(2026, 1, 9, 10) })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(isPastEvent(yesterday, now)).toBe(true);

    const [later] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 12, 14), end_at: localIso(2026, 1, 12, 15) })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(isPastEvent(later, now)).toBe(false);
  });

  it("uses the start time when an event has no end", () => {
    const now = new Date(2026, 0, 10, 12, 0, 0);
    const [event] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 8, 9), end_at: null })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(isPastEvent(event, now)).toBe(true);
  });
});

describe("eventDays", () => {
  it("keeps a single-day event on one day", () => {
    const [event] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 10, 9), end_at: localIso(2026, 1, 10, 10) })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(dayKeys(eventDays(event))).toEqual(["2026-01-10"]);
  });

  it("covers every day of a multi-day event", () => {
    const [event] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 12, 13), end_at: localIso(2026, 1, 15, 17) })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(dayKeys(eventDays(event))).toEqual([
      "2026-01-12",
      "2026-01-13",
      "2026-01-14",
      "2026-01-15",
    ]);
  });

  it("does not spill an all-day event onto the following day", () => {
    // Outlook ends an all-day appointment at the next midnight.
    const allDay = summary({
      is_all_day: true,
      start_at: localIso(2026, 1, 10, 0),
      end_at: localIso(2026, 1, 11, 0),
    });
    const [event] = expandEvents([allDay], new Date(2026, 0, 1), new Date(2026, 0, 31));
    expect(dayKeys(eventDays(event))).toEqual(["2026-01-10"]);
  });

  it("falls back to the start day when there is no end", () => {
    const [event] = expandEvents(
      [summary({ start_at: localIso(2026, 1, 10, 9), end_at: null })],
      new Date(2026, 0, 1),
      new Date(2026, 0, 31),
    );
    expect(dayKeys(eventDays(event))).toEqual(["2026-01-10"]);
  });
});
