import type { MessageSummary } from "../types";
import { parseDate } from "./format";

export interface CalendarEvent {
  item: MessageSummary;
  key: string;
  start: Date;
  end: Date | null;
}

/** Scheduling messages are not events; Outlook keeps them in the Inbox/Sent Items. */
export function isCalendarItem(item: MessageSummary): boolean {
  return item.kind === "appointment";
}

/** An event counts as past only once its whole day is over, so today stays intact. */
export function isPastEvent(event: CalendarEvent, now: Date): boolean {
  const end = event.end ?? event.start;
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return end.getTime() < startOfToday;
}

function startOfDay(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

/**
 * The local calendar days an event covers.
 *
 * A multi-day appointment belongs to every day it spans, not just its start.
 * Outlook stores an all-day end as the next midnight, so step back an instant
 * or a one-day holiday would also paint the following day.
 */
export function eventDays(event: CalendarEvent): Date[] {
  const first = startOfDay(event.start);
  const last = event.end ? startOfDay(new Date(event.end.getTime() - 1)) : first;
  const days: Date[] = [];
  for (
    let day = first;
    day.getTime() <= last.getTime();
    day = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1)
  ) {
    days.push(day);
  }
  return days;
}

function addDays(date: Date, amount: number): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + amount);
}

function dayDifference(left: Date, right: Date): number {
  const leftUtc = Date.UTC(left.getFullYear(), left.getMonth(), left.getDate());
  const rightUtc = Date.UTC(right.getFullYear(), right.getMonth(), right.getDate());
  return Math.round((leftUtc - rightUtc) / 86_400_000);
}

function startOfWeek(date: Date): Date {
  return addDays(date, -date.getDay());
}

function ruleMatches(rule: NonNullable<MessageSummary["recurrence"]>, day: Date): boolean {
  if (rule.kind === "daily") return true;
  if (rule.kind === "weekdays") {
    const weekday = day.getDay();
    return weekday >= 1 && weekday <= 5;
  }
  if (rule.kind === "weekly") return rule.weekdays.includes(day.getDay());
  return rule.month === day.getMonth() + 1 && rule.day === day.getDate();
}

/** Expand recurring appointments into concrete events inside a date range. */
export function expandEvents(
  items: MessageSummary[],
  from: Date,
  to: Date,
): CalendarEvent[] {
  const output: CalendarEvent[] = [];
  const rangeStart = startOfDay(from);
  const rangeEnd = startOfDay(to);

  for (const item of items) {
    const base = parseDate(item.start_at ?? item.sent_at);
    if (!base) continue;
    const baseEnd = parseDate(item.end_at);
    const rule = item.recurrence ?? null;
    if (!rule) {
      output.push({ item, key: item.id, start: base, end: baseEnd });
      continue;
    }

    const baseDay = startOfDay(base);
    const effective = rule.effective ? parseDate(`${rule.effective}T00:00:00`) : null;
    const until = rule.until ? parseDate(`${rule.until}T00:00:00`) : null;
    let cursor = rangeStart.getTime() > baseDay.getTime() ? rangeStart : baseDay;
    if (effective && effective.getTime() > cursor.getTime()) cursor = effective;
    const last = until && until.getTime() < rangeEnd.getTime() ? until : rangeEnd;
    const duration = baseEnd ? Math.max(0, baseEnd.getTime() - base.getTime()) : 0;
    const interval = Math.max(1, rule.interval ?? 1);
    const baseWeek = startOfWeek(baseDay);

    for (; cursor.getTime() <= last.getTime(); cursor = addDays(cursor, 1)) {
      if (!ruleMatches(rule, cursor)) continue;
      if (rule.kind === "daily" && dayDifference(cursor, baseDay) % interval !== 0) continue;
      if (
        (rule.kind === "weekly" || rule.kind === "weekdays") &&
        Math.floor(dayDifference(cursor, baseWeek) / 7) % interval !== 0
      ) {
        continue;
      }
      if (
        rule.kind === "yearly" &&
        (cursor.getFullYear() - baseDay.getFullYear()) % interval !== 0
      ) {
        continue;
      }
      const start = new Date(
        cursor.getFullYear(),
        cursor.getMonth(),
        cursor.getDate(),
        base.getHours(),
        base.getMinutes(),
        base.getSeconds(),
      );
      output.push({
        item,
        key: `${item.id}:${cursor.getTime()}`,
        start,
        end: baseEnd ? new Date(start.getTime() + duration) : null,
      });
    }
  }

  return output;
}
