import { describe, expect, it } from "vitest";
import type { MessageSummary } from "../types";
import { expandEvents } from "./recurrence";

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
