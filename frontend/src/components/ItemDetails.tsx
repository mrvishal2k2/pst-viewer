import type { ReactNode } from "react";
import type { MessageDetail } from "../types";
import { displayName, formatDay, formatFullDate, formatTime, parseDate, plural } from "../lib/format";
import { AddressList } from "./Address";
import { Avatar } from "./Avatar";
import {
  ClockIcon,
  MailIcon,
  PinIcon,
  ReplyIcon,
  TaskIcon,
} from "./Icons";

function Field({
  label,
  children,
  wide = false,
}: {
  label: string;
  children: ReactNode;
  wide?: boolean;
}) {
  if (!children) return null;
  return (
    <div className={`detail-field ${wide ? "wide" : ""}`}>
      <span className="detail-label">{label}</span>
      <div className="detail-value">{children}</div>
    </div>
  );
}

function phoneHref(value: string): string {
  return `tel:${value.replace(/[^+\d]/g, "")}`;
}

export function ContactDetails({ message }: { message: MessageDetail }) {
  const name = message.contact_name || message.subject;
  const role = [message.contact_title, message.contact_company].filter(Boolean).join(" · ");
  const hasDetails = [
    message.contact_email,
    message.contact_phone,
    message.contact_mobile,
    message.contact_company,
    message.contact_title,
    message.contact_department,
    message.contact_office,
    message.contact_manager,
  ].some(Boolean);

  return (
    <div className="detail-card contact-card">
      <div className="contact-identity">
        <Avatar name={name} size={52} />
        <div>
          <h2>{name}</h2>
          {role ? <p>{role}</p> : null}
        </div>
      </div>

      {hasDetails ? (
        <div className="detail-grid">
          <Field label="Email">
            {message.contact_email ? (
              <a href={`mailto:${message.contact_email}`}>{message.contact_email}</a>
            ) : null}
          </Field>
          <Field label="Business phone">
            {message.contact_phone ? (
              <a href={phoneHref(message.contact_phone)}>{message.contact_phone}</a>
            ) : null}
          </Field>
          <Field label="Mobile">
            {message.contact_mobile ? (
              <a href={phoneHref(message.contact_mobile)}>{message.contact_mobile}</a>
            ) : null}
          </Field>
          <Field label="Company">{message.contact_company || null}</Field>
          <Field label="Job title">{message.contact_title || null}</Field>
          <Field label="Department">{message.contact_department || null}</Field>
          <Field label="Office">{message.contact_office || null}</Field>
          <Field label="Manager">{message.contact_manager || null}</Field>
        </div>
      ) : (
        <p className="detail-empty">No contact details were stored with this entry.</p>
      )}
    </div>
  );
}

export function TaskDetails({ message }: { message: MessageDetail }) {
  const status = message.task_status || (message.is_complete ? "Complete" : "Open");
  const statusClass = status.toLowerCase().replace(/[^a-z]+/g, "-");
  const percent =
    message.task_percent === null
      ? message.is_complete
        ? 100
        : null
      : Math.max(0, Math.min(100, Math.round(message.task_percent)));
  const due = parseDate(message.end_at);
  const overdue = Boolean(due && !message.is_complete && due.getTime() < Date.now());

  return (
    <div className="detail-card task-card">
      <div className="task-headline">
        <span className={`status-pill ${statusClass} ${message.is_complete ? "complete" : "open"}`}>
          <TaskIcon size={13} />
          {status}
        </span>
        {percent !== null ? <strong className="task-percent">{percent}%</strong> : null}
      </div>

      {percent !== null ? (
        <div className={`task-progress ${message.is_complete ? "complete" : ""}`}>
          <div style={{ width: `${percent}%` }} />
        </div>
      ) : null}

      <div className="detail-grid">
        <Field label="Due" wide>
          {message.end_at ? (
            <span className={overdue ? "overdue" : ""}>
              {formatFullDate(message.end_at)}
              {overdue ? " · overdue" : ""}
            </span>
          ) : (
            <span className="detail-muted">No due date</span>
          )}
        </Field>
        <Field label="Started">{message.start_at ? formatFullDate(message.start_at) : null}</Field>
        <Field label="Completed">
          {message.completed_at ? formatFullDate(message.completed_at) : null}
        </Field>
        <Field label="Owner">{message.task_owner || message.organizer || null}</Field>
        {message.is_recurring ? <Field label="Repeats">Recurring task</Field> : null}
      </div>
    </div>
  );
}

export function EventDetails({ message }: { message: MessageDetail }) {
  if (message.kind !== "appointment" && message.kind !== "meeting") {
    return null;
  }
  return (
    <div className="detail-card event-card">
      <div className="event-row">
        <ClockIcon size={16} />
        <div>
          <strong>
            {message.start_at
              ? message.is_all_day
                ? `${formatDay(message.start_at)} · All day`
                : `${formatFullDate(message.start_at)}${
                    message.end_at ? ` – ${formatTime(message.end_at)}` : ""
                  }`
              : "No time set"}
          </strong>
          {message.is_recurring ? <span className="event-tag">Recurring</span> : null}
        </div>
      </div>
      {message.recurrence?.text ? (
        <div className="event-row event-recurrence">
          <ClockIcon size={16} />
          <span>{message.recurrence.text}</span>
        </div>
      ) : null}
      {message.location ? (
        <div className="event-row">
          <PinIcon size={16} />
          <strong>{message.location}</strong>
        </div>
      ) : null}
      {message.organizer ? (
        <div className="event-row">
          <MailIcon size={16} />
          <span>
            Organizer <strong>{displayName(message.organizer)}</strong>
          </span>
        </div>
      ) : null}
      {message.to.length ? (
        <div className="event-row">
          <ReplyIcon size={16} />
          <span className="event-attendees">
            {plural(message.to.length, "attendee")} ·{" "}
            <AddressList values={message.to} limit={6} />
            {message.to.length > 6 ? ` +${message.to.length - 6}` : ""}
          </span>
        </div>
      ) : null}
    </div>
  );
}
