import { useEffect, useMemo, useRef, useState } from "react";
import { displayName, formatDay, formatTime, parseDate, plural } from "../lib/format";
import {
  type CalendarEvent,
  eventDays,
  expandEvents,
  isCalendarItem,
  isPastEvent,
} from "../lib/recurrence";
import type { MessageSummary } from "../types";
import { ChevronLeftIcon, ChevronRightIcon, ContactIcon, PinIcon } from "./Icons";

interface Props {
  items: MessageSummary[];
  total?: number;
  selectedId: string | null;
  loading: boolean;
  hasFilters?: boolean;
  onSelect: (item: MessageSummary) => void;
  onClearFilters?: () => void;
}

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];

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

function appointmentAnchors(items: MessageSummary[], today: Date): Date[] {
  const dates: Date[] = [];
  for (const item of items) {
    const start = parseDate(item.start_at ?? item.sent_at);
    if (!start) continue;
    dates.push(start);
    if (item.recurrence?.until) {
      const until = parseDate(`${item.recurrence.until}T12:00:00`);
      if (until) {
        const clamped = until.getTime() > today.getTime() ? today : until;
        if (item.recurrence.kind === "yearly" && item.recurrence.month) {
          let year = clamped.getFullYear();
          const candidate = new Date(year, item.recurrence.month - 1, item.recurrence.day ?? 1, 12);
          if (candidate.getTime() > until.getTime()) year -= 1;
          dates.push(new Date(year, item.recurrence.month - 1, item.recurrence.day ?? 1, 12));
        } else {
          dates.push(clamped);
        }
      }
    } else if (item.recurrence) {
      dates.push(today);
    }
  }
  return dates;
}

export function Calendar({
  items,
  total,
  selectedId,
  loading,
  hasFilters = false,
  onSelect,
  onClearFilters,
}: Props) {
  const today = useMemo(() => new Date(), []);
  const [cursor, setCursor] = useState(() => startOfMonth(today));
  const [selectedDay, setSelectedDay] = useState(() => localDayKey(today));
  const [showPast, setShowPast] = useState(false);
  const pastTouched = useRef(false);
  const initialised = useRef(false);
  const dayPanelRef = useRef<HTMLElement>(null);
  const cellRefs = useRef(new Map<string, HTMLButtonElement>());

  // Appointments live in the Calendar folder; meeting requests and responses are
  // messages about an event, so they would otherwise duplicate it in the grid.
  const appointments = useMemo(() => items.filter(isCalendarItem), [items]);

  const anchors = useMemo(() => appointmentAnchors(appointments, today), [appointments, today]);
  const latestAnchor = useMemo(() => {
    if (!anchors.length) return null;
    const latestMs = anchors.reduce((best, date) => Math.max(best, date.getTime()), -Infinity);
    return new Date(latestMs);
  }, [anchors]);

  const yearOptions = useMemo(() => {
    const years = new Set<number>([today.getFullYear(), cursor.getFullYear()]);
    for (const date of anchors) years.add(date.getFullYear());
    const minYear = Math.min(...years);
    const maxYear = Math.max(...years);
    const range: number[] = [];
    for (let y = minYear; y <= maxYear; y += 1) range.push(y);
    return range;
  }, [anchors, cursor, today]);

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

  // Jump past-only / recurring-past archives directly onto their active era
  // before filtering events, so historical PSTs do not open on an empty 2026 grid.
  useEffect(() => {
    if (initialised.current || !appointments.length || !latestAnchor) return;
    initialised.current = true;
    const currentStart = startOfMonth(today);
    const currentEnd = addMonths(currentStart, 1);
    const currentExpanded = expandEvents(
      appointments,
      currentStart,
      new Date(currentEnd.getFullYear(), currentEnd.getMonth(), 0),
    );
    const hasInCurrentMonth = currentExpanded.some(
      (event) =>
        event.start.getMonth() === today.getMonth() && event.start.getFullYear() === today.getFullYear(),
    );
    if (!hasInCurrentMonth) {
      setCursor(startOfMonth(latestAnchor));
      setSelectedDay(localDayKey(latestAnchor));
      if (latestAnchor.getTime() < today.getTime()) setShowPast(true);
    }
  }, [appointments, latestAnchor, today]);

  // Keep past events visible whenever the displayed month has nothing upcoming
  // until the user explicitly toggles the Past filter.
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

  // Changing month keeps the day agenda synced with the visible month.
  useEffect(() => {
    const inMonth = cells.filter((cell) => cell.inMonth);
    const inMonthKeys = new Set(inMonth.map((cell) => cell.key));
    if (inMonthKeys.has(selectedDay)) {
      if (!byDay.has(selectedDay)) {
        const withEvents = inMonth.find((cell) => byDay.has(cell.key));
        if (withEvents && selectedDay === localDayKey(today) && !byDay.has(localDayKey(today))) {
          setSelectedDay(withEvents.key);
        }
      }
      return;
    }
    const todayKey = localDayKey(today);
    if (inMonthKeys.has(todayKey) && byDay.has(todayKey)) {
      setSelectedDay(todayKey);
      return;
    }
    const withEvents = inMonth.find((cell) => byDay.has(cell.key));
    const fallback = withEvents ?? (inMonthKeys.has(todayKey) ? inMonth.find((c) => c.key === todayKey) : undefined) ?? inMonth[0];
    if (fallback) setSelectedDay(fallback.key);
  }, [cells, selectedDay, today, byDay]);

  const selectedEvent = useMemo(
    () =>
      selectedId
        ? events.find((event) => event.item.id === selectedId) ??
          appointments
            .filter((item) => item.id === selectedId)
            .map((item) => {
              const start = parseDate(item.start_at ?? item.sent_at);
              return start ? { item, key: item.id, start, end: parseDate(item.end_at) } : undefined;
            })[0]
        : undefined,
    [events, appointments, selectedId],
  );

  const selectedStart = selectedEvent?.start.getTime();
  useEffect(() => {
    if (selectedStart === undefined) return;
    const start = new Date(selectedStart);
    setCursor(startOfMonth(start));
    setSelectedDay(localDayKey(start));
  }, [selectedStart]);

  const monthCount = events.filter(
    (event) => event.start.getMonth() === cursor.getMonth() && event.start.getFullYear() === cursor.getFullYear(),
  ).length;
  const undated = appointments.filter((item) => !item.start_at && !item.sent_at).length;
  const dayEvents = byDay.get(selectedDay) ?? [];
  const todayKey = localDayKey(today);

  function moveCellSelection(baseDate: Date, deltaDays: number) {
    const target = new Date(baseDate.getFullYear(), baseDate.getMonth(), baseDate.getDate() + deltaDays);
    const key = localDayKey(target);
    setSelectedDay(key);
    if (target.getMonth() !== cursor.getMonth() || target.getFullYear() !== cursor.getFullYear()) {
      setCursor(startOfMonth(target));
    }
    window.requestAnimationFrame(() => cellRefs.current.get(key)?.focus());
  }

  if (loading && !items.length) {
    return (
      <div className="list-skeletons" aria-busy="true">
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

  if (!appointments.length) {
    return (
      <div className="list-empty">
        <p>{hasFilters ? "No matching events." : "No calendar events in this archive."}</p>
        <span>
          {hasFilters
            ? "No appointments match your current search or date filters."
            : "Appointments in this file will appear here once indexed."}
        </span>
        {hasFilters && onClearFilters ? (
          <button type="button" className="button compact" onClick={onClearFilters}>
            Clear filters
          </button>
        ) : null}
      </div>
    );
  }

  const weeks = Array.from({ length: 6 }, (_, index) => cells.slice(index * 7, index * 7 + 7));
  const latestDiffers =
    latestAnchor &&
    (latestAnchor.getFullYear() !== cursor.getFullYear() || latestAnchor.getMonth() !== cursor.getMonth());

  return (
    <div className="calendar">
      <div className="calendar-toolbar">
        <div className="calendar-heading">
          <div className="calendar-selects">
            <select
              aria-label="Month"
              value={cursor.getMonth()}
              onChange={(event) => setCursor(new Date(cursor.getFullYear(), Number(event.target.value), 1))}
            >
              {MONTHS.map((label, monthIndex) => (
                <option key={label} value={monthIndex}>
                  {label}
                </option>
              ))}
            </select>
            <select
              aria-label="Year"
              value={cursor.getFullYear()}
              onChange={(event) => setCursor(new Date(Number(event.target.value), cursor.getMonth(), 1))}
            >
              {yearOptions.map((year) => (
                <option key={year} value={year}>
                  {year}
                </option>
              ))}
            </select>
          </div>
          <span>
            {plural(monthCount, "occurrence")} this month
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
          {latestDiffers && latestAnchor ? (
            <button
              type="button"
              className="chip"
              onClick={() => {
                setCursor(startOfMonth(latestAnchor));
                setSelectedDay(localDayKey(latestAnchor));
              }}
              title={`Jump to latest event (${monthLabel(latestAnchor)})`}
            >
              Latest
            </button>
          ) : null}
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

      {total && total > items.length ? (
        <p className="calendar-truncation" role="note">
          Showing the first {items.length.toLocaleString()} of {total.toLocaleString()} calendar entries — narrow the date range to inspect earlier or later years.
        </p>
      ) : null}

      <table className="calendar-grid" aria-label={monthLabel(cursor)}>
        <thead>
          <tr className="calendar-row">
            {WEEKDAYS.map((day) => (
              <th className="calendar-weekday" scope="col" key={day}>
                {day}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {weeks.map((week, weekIndex) => (
            <tr className="calendar-row" key={weekIndex}>
              {week.map((cell) => {
                const cellEvents = byDay.get(cell.key) ?? [];
                const activeCell = cell.key === selectedDay;
                return (
                  <td
                    key={cell.key}
                    className={[
                      "calendar-cell",
                      cell.inMonth ? "" : "outside",
                      cell.key === todayKey ? "today" : "",
                      activeCell ? "selected" : "",
                      cellEvents.length ? "has-events" : "",
                    ]
                      .filter(Boolean)
                      .join(" ")}
                  >
                    <button
                      type="button"
                      ref={(element) => {
                        if (element) cellRefs.current.set(cell.key, element);
                        else cellRefs.current.delete(cell.key);
                      }}
                      className="calendar-cell-btn"
                      tabIndex={activeCell ? 0 : -1}
                      aria-pressed={activeCell}
                      aria-current={cell.key === todayKey ? "date" : undefined}
                      aria-label={`${formatDay(cell.date.toISOString())}, ${plural(cellEvents.length, "event")}`}
                      onClick={() => {
                        setSelectedDay(cell.key);
                        if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                      }}
                      onKeyDown={(event) => {
                        if (event.key === "ArrowRight") {
                          event.preventDefault();
                          event.stopPropagation();
                          moveCellSelection(cell.date, 1);
                        } else if (event.key === "ArrowLeft") {
                          event.preventDefault();
                          event.stopPropagation();
                          moveCellSelection(cell.date, -1);
                        } else if (event.key === "ArrowDown") {
                          event.preventDefault();
                          event.stopPropagation();
                          moveCellSelection(cell.date, 7);
                        } else if (event.key === "ArrowUp") {
                          event.preventDefault();
                          event.stopPropagation();
                          moveCellSelection(cell.date, -7);
                        } else if (event.key === "Enter" || event.key === " ") {
                          event.preventDefault();
                          event.stopPropagation();
                          setSelectedDay(cell.key);
                          if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                          dayPanelRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
                        }
                      }}
                    >
                      <span className="calendar-daynum">{cell.date.getDate()}</span>
                      {cellEvents.length ? (
                        <span className="calendar-dots" aria-hidden="true">
                          {cellEvents.slice(0, 3).map((ev) => (
                            <span className="calendar-dot" key={ev.key} />
                          ))}
                        </span>
                      ) : null}
                    </button>
                    <div className="calendar-cell-events">
                      {cellEvents.slice(0, 2).map((calendarEvent) => (
                        <button
                          type="button"
                          tabIndex={-1}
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
                          tabIndex={-1}
                          className="calendar-more"
                          onClick={(event) => {
                            event.stopPropagation();
                            setSelectedDay(cell.key);
                            if (!cell.inMonth) setCursor(startOfMonth(cell.date));
                            dayPanelRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
                          }}
                          title={`Show all ${plural(cellEvents.length, "event")} on ${formatDay(
                            cell.date.toISOString(),
                          )}`}
                        >
                          +{cellEvents.length - 2} more
                        </button>
                      ) : null}
                    </div>
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>

      <section className="calendar-day" ref={dayPanelRef}>
        <header className="calendar-day-head">
          <h2>{formatDay(`${selectedDay}T12:00:00`)}</h2>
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
                        <ContactIcon size={12} />
                        {displayName(calendarEvent.item.organizer)}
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
