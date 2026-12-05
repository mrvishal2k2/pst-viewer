import { useEffect, useMemo, useRef, useState } from "react";
import type { MessageSummary } from "../types";
import { formatDay, formatTime, plural } from "../lib/format";
import {
  eventDays,
  expandEvents,
  isCalendarItem,
  isPastEvent,
  type CalendarEvent,
} from "../lib/recurrence";
import { ChevronLeftIcon, ChevronRightIcon, ClockIcon, PinIcon } from "./Icons";

interface Props {
  items: MessageSummary[];
  selectedId: string | null;
  loading: boolean;
  onSelect: (item: MessageSummary) => void;
}

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

function startOfMonth(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), 1);
}

function addMonths(date: Date, amount: number): Date {
  return new Date(date.getFullYear(), date.getMonth() + amount, 1);
}

function localDayKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(
    date.getDate(),
  ).padStart(2, "0")}`;
}

function monthLabel(date: Date): string {
  return date.toLocaleDateString(undefined, { month: "long", year: "numeric" });
}

export function Calendar({ items, selectedId, loading, onSelect }: Props) {
  const today = useMemo(() => new Date(), []);
  const [cursor, setCursor] = useState(() => startOfMonth(today));
  const [selectedDay, setSelectedDay] = useState(() => localDayKey(today));
  const [showPast, setShowPast] = useState(false);
  const pastTouched = useRef(false);
  const initialised = useRef(false);

  // Appointments live in the Calendar folder; meeting requests and responses are
  // messages about an event, so they would otherwise duplicate it in the grid.
  const appointments = useMemo(() => items.filter(isCalendarItem), [items]);

  const cells = useMemo(() => {
    const first = startOfMonth(cursor);
    const start = new Date(first.getFullYear(), first.getMonth(), first.getDate() - first.getDay());
    return Array.from({ length: 42 }, (_, index) => {
      const date = new Date(start.getFullYear(), start.getMonth(), start.getDate() + index);
      return { date, key: localDayKey(date), inMonth: date.getMonth() === cursor.getMonth() };
    });
  }, [cursor]);

  const expanded = useMemo(
    () => expandEvents(appointments, cells[0].date, cells[cells.length - 1].date),
    [appointments, cells],
  );

  const events = useMemo(
    () => (showPast ? expanded : expanded.filter((event) => !isPastEvent(event, today))),
    [expanded, showPast, today],
  );

  // A month (or a whole archive) with nothing upcoming would otherwise open on an
  // empty grid, so past events stay visible until the user takes over the toggle.
  const monthStart = cursor.getTime();
  const monthEnd = addMonths(cursor, 1).getTime();
  const monthHasUpcoming = expanded.some(
    (event) =>
      event.start.getTime() >= monthStart &&
      event.start.getTime() < monthEnd &&
      !isPastEvent(event, today),
  );
  useEffect(() => {
    if (pastTouched.current || !expanded.length) return;
    setShowPast(!monthHasUpcoming);
  }, [expanded.length, monthHasUpcoming]);

  const pastCount = useMemo(
    () =>
      expanded.filter(
        (event) =>
          isPastEvent(event, today) &&
          event.start.getMonth() === cursor.getMonth() &&
          event.start.getFullYear() === cursor.getFullYear(),
      ).length,
    [expanded, today, cursor],
  );

  const byDay = useMemo(() => {
    const map = new Map<string, CalendarEvent[]>();
    const rangeStart = cells[0].key;
    const rangeEnd = cells[cells.length - 1].key;
    for (const event of events) {
      for (const day of eventDays(event)) {
        const key = localDayKey(day);
        // Every covered day outside the visible grid is irrelevant.
        if (key < rangeStart || key > rangeEnd) continue;
        const bucket = map.get(key) ?? [];
        bucket.push(event);
        map.set(key, bucket);
      }
    }
    for (const bucket of map.values()) {
      bucket.sort((left, right) => {
        if (left.item.is_all_day !== right.item.is_all_day) return left.item.is_all_day ? -1 : 1;
        return left.start.getTime() - right.start.getTime();
      });
    }
    return map;
  }, [events, cells]);

  // Changing month, Today, or opening a selected event moves the grid, so the day
  // panel must follow it instead of staying on a date that is no longer visible.
  useEffect(() => {
    const inMonth = cells.filter((cell) => cell.inMonth);
    const inMonthKeys = new Set(inMonth.map((cell) => cell.key));
    // A neighbouring month's overflow cell is visible but not part of this month.
    if (inMonthKeys.has(selectedDay)) return;
    const todayKey = localDayKey(today);
    if (inMonthKeys.has(todayKey)) {
      setSelectedDay(todayKey);
      return;
    }
    // Prefer a day that actually has something on it, then the month's first day.
    const withEvents = inMonth.find((cell) => byDay.has(cell.key));
    const fallback = withEvents ?? inMonth[0];
    if (fallback) setSelectedDay(fallback.key);
  }, [cells, selectedDay, today, byDay]);

  const selectedEvent = useMemo(
    () =>
      selectedId
        ? events.find((event) => event.item.id === selectedId) ??
          byDay.get(localDayKey(today))?.find((event) => event.item.id === selectedId)
        : undefined,
    [events, selectedId, byDay, today],
  );

  const selectedStart = selectedEvent?.start.getTime();
  useEffect(() => {
    if (selectedStart === undefined) return;
    const start = new Date(selectedStart);
    setCursor(startOfMonth(start));
    setSelectedDay(localDayKey(start));
  }, [selectedStart]);

  useEffect(() => {
    if (initialised.current || !events.length) return;
    initialised.current = true;
    const todayKey = localDayKey(today);
    if (byDay.has(todayKey)) {
      setSelectedDay(todayKey);
      return;
    }
    const prefix = todayKey.slice(0, 7);
    const thisMonth = events
      .filter((event) => localDayKey(event.start).startsWith(prefix))
      .sort((left, right) => left.start.getTime() - right.start.getTime());
    if (thisMonth.length) {
      const upcoming = thisMonth.find((event) => event.start.getTime() >= today.getTime());
      const chosen = upcoming ?? thisMonth[thisMonth.length - 1];
      setSelectedDay(localDayKey(chosen.start));
      return;
    }
    const latest = events.reduce((best, event) => (event.start > best.start ? event : best));
    setCursor(startOfMonth(latest.start));
    setSelectedDay(localDayKey(latest.start));
  }, [events, byDay, today]);

  const monthCount = events.filter(
    (event) => event.start.getMonth() === cursor.getMonth() && event.start.getFullYear() === cursor.getFullYear(),
  ).length;
  const undated = appointments.filter((item) => !item.start_at && !item.sent_at).length;
  const dayEvents = byDay.get(selectedDay) ?? [];
  const todayKey = localDayKey(today);

  if (loading && !items.length) {
    return (
      <div className="list-skeletons">
        {Array.from({ length: 7 }).map((_, index) => (
          <div className="skeleton-row" key={index}>
            <div className="skeleton avatar" />
            <div className="skeleton-lines">
              <div className="skeleton line short" />
              <div className="skeleton line" />
            </div>
          </div>
        ))}
      </div>
    );
  }

  return (
    <div className="calendar">
      <div className="calendar-toolbar">
        <div className="calendar-heading">
          <h3>{monthLabel(cursor)}</h3>
          <span>
            {plural(monthCount, "event")}
            {undated ? ` · ${undated} undated` : ""}
          </span>
        </div>
        <div className="calendar-nav">
          <button
            type="button"
            className={`chip${showPast ? " active" : ""}`}
            aria-pressed={showPast}
            onClick={() => {
              pastTouched.current = true;
              setShowPast((value) => !value);
            }}
            title={
              showPast
                ? "Hide appointments that have already finished"
                : `Show ${plural(pastCount, "finished appointment")} in this month`
            }
          >
            Past
          </button>
          <button
            type="button"
            className="icon-button small"
            onClick={() => setCursor((value) => addMonths(value, -1))}
            aria-label="Previous month"
          >
            <ChevronLeftIcon size={16} />
          </button>
          <button
            type="button"
            className="chip"
            onClick={() => {
              setCursor(startOfMonth(today));
              setSelectedDay(todayKey);
            }}
          >
            Today
          </button>
          <button
            type="button"
            className="icon-button small"
            onClick={() => setCursor((value) => addMonths(value, 1))}
            aria-label="Next month"
          >
            <ChevronRightIcon size={16} />
          </button>
        </div>
      </div>

      <div className="calendar-weekdays" aria-hidden="true">
        {WEEKDAYS.map((day) => (
          <span key={day}>{day}</span>
        ))}
      </div>

      <div className="calendar-grid" role="group" aria-label={monthLabel(cursor)}>
        {cells.map((cell) => {
          const cellEvents = byDay.get(cell.key) ?? [];
          return (
            <div
              key={cell.key}
              role="group"
              // biome-ignore lint/a11y/noNoninteractiveTabindex: day cells are keyboard targets
              tabIndex={0}
              aria-current={cell.key === todayKey ? "date" : undefined}
              className={[
                "calendar-cell",
                cell.inMonth ? "" : "outside",
                cell.key === todayKey ? "today" : "",
                cell.key === selectedDay ? "selected" : "",
                cellEvents.length ? "has-events" : "",
              ]
                .filter(Boolean)
                .join(" ")}
              onClick={() => {
                setSelectedDay(cell.key);
                if (!cell.inMonth) setCursor(startOfMonth(cell.date));
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  setSelectedDay(cell.key);
                  if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                }
              }}
              aria-label={`${formatDay(cell.date.toISOString())}, ${plural(cellEvents.length, "event")}`}
            >
              <span className="calendar-daynum">{cell.date.getDate()}</span>
              <div className="calendar-cell-events">
                {cellEvents.slice(0, 2).map((calendarEvent) => (
                  <button
                    type="button"
                    key={calendarEvent.key}
                    className={`calendar-event-label ${
                      selectedId === calendarEvent.item.id ? "selected" : ""
                    }`}
                    title={calendarEvent.item.subject}
                    onClick={(event) => {
                      event.stopPropagation();
                      setSelectedDay(cell.key);
                      if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                      onSelect(calendarEvent.item);
                    }}
                  >
                    <span className="calendar-event-time">
                      {calendarEvent.item.is_all_day ? "All day" : formatTime(calendarEvent.start.toISOString())}
                    </span>
                    <span className="calendar-event-title">{calendarEvent.item.subject}</span>
                  </button>
                ))}
                {cellEvents.length > 2 ? (
                  <button
                    type="button"
                    className="calendar-more"
                    onClick={(event) => {
                      event.stopPropagation();
                      setSelectedDay(cell.key);
                      if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                    }}
                    title={`Show all ${plural(cellEvents.length, "event")} on ${formatDay(
                      cell.date.toISOString(),
                    )}`}
                  >
                    +{cellEvents.length - 2} more
                  </button>
                ) : null}
              </div>
            </div>
          );
        })}
      </div>

      <section className="calendar-day">
        <header className="calendar-day-head">
          <h3>{formatDay(`${selectedDay}T12:00:00`)}</h3>
          <span>{plural(dayEvents.length, "event")}</span>
        </header>
        {dayEvents.length ? (
          <div className="calendar-day-list">
            {dayEvents.map((calendarEvent) => (
              <button
                type="button"
                key={calendarEvent.key}
                className={`calendar-day-item ${
                  selectedId === calendarEvent.item.id ? "selected" : ""
                }`}
                onClick={() => onSelect(calendarEvent.item)}
              >
                <div className="calendar-day-time">
                  {calendarEvent.item.is_all_day ? (
                    <strong>All day</strong>
                  ) : (
                    <>
                      <strong>{formatTime(calendarEvent.start.toISOString())}</strong>
                      <span>{formatTime(calendarEvent.end?.toISOString())}</span>
                    </>
                  )}
                </div>
                <div className="calendar-day-main">
                  <div className="calendar-day-title">{calendarEvent.item.subject}</div>
                  <div className="calendar-day-meta">
                    {calendarEvent.item.location ? (
                      <span className="meta-chip">
                        <PinIcon size={12} />
                        {calendarEvent.item.location}
                      </span>
                    ) : null}
                    {calendarEvent.item.is_recurring ? (
                      <span className="meta-chip" title={calendarEvent.item.recurrence?.text ?? "Recurring"}>
                        Recurring
                      </span>
                    ) : null}
                    {calendarEvent.item.organizer ? (
                      <span className="meta-chip">
                        <ClockIcon size={12} />
                        {calendarEvent.item.organizer}
                      </span>
                    ) : null}
                  </div>
                </div>
              </button>
            ))}
          </div>
        ) : (
          <p className="calendar-empty">No events on this day.</p>
        )}
      </section>
    </div>
  );
}
