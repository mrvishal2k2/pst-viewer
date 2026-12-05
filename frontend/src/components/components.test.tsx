import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MessageDetail, Overview } from "../types";
import { ExportDialog } from "./ExportDialog";
import { MessageBody } from "./MessageBody";
import { Sidebar } from "./Sidebar";

afterEach(cleanup);

function message(overrides: Partial<MessageDetail> = {}): MessageDetail {
  return {
    id: "m1",
    folder_id: "f1",
    folder_path: "Inbox",
    subject: "Quarterly report",
    sender_name: "Alice",
    sender_email: "alice@example.com",
    sent_at: "2026-05-05T10:00:00+00:00",
    received_at: null,
    is_read: true,
    importance: "normal",
    kind: "mail",
    message_class: "IPM.Note",
    size: 10,
    has_attachments: false,
    attachment_count: 0,
    attachment_names: [],
    snippet: "Hello",
    to: ["Bob <bob@example.com>"],
    cc: [],
    start_at: null,
    end_at: null,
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
    body_kind: "text",
    body_html: "",
    quoted_html: "",
    body_text: "Hello",
    quoted_text: "",
    headers: "Subject: Quarterly report\nFrom: alice@example.com",
    attachments: [],
    ...overrides,
  };
}

function overview(): Overview {
  return {
    status: {
      open: true,
      path: "/tmp/archive.pst",
      name: "archive.pst",
      indexing: false,
      indexed: 10,
      total: 10,
      progress: 1,
      warnings: 0,
      error: null,
      counts: {
        mail: 5,
        meeting: 135,
        appointment: 346,
        contact: 10,
        task: 6,
        note: 4,
        unread: 0,
        threads: 5,
      },
    },
    folders: [],
  };
}

describe("MessageBody", () => {
  it("renders the transport headers and an oversized-body notice", () => {
    render(
      <MessageBody
        message={message({ headers: "Subject: Quarterly report\nFrom: alice@example.com", body_oversized: true })}
      />,
    );
    expect(screen.getByText("Message headers")).toBeInTheDocument();
    expect(screen.getByText(/Subject: Quarterly report/)).toBeInTheDocument();
    expect(screen.getByText(/showing its plain-text body/)).toBeInTheDocument();
  });
});

describe("ExportDialog", () => {
  it("offers only the formats relevant to the current view", () => {
    render(
      <ExportDialog
        summary="481 items"
        params={{ kind: "appointment,meeting" }}
        formats={["ics", "csv"]}
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByText("Calendar (.ics)")).toBeInTheDocument();
    expect(screen.getByText("CSV index")).toBeInTheDocument();
    expect(screen.queryByText("MBOX")).not.toBeInTheDocument();
  });
});

describe("Sidebar", () => {
  it("counts only appointments in the Calendar total", () => {
    render(
      <Sidebar
        overview={overview()}
        view={{ kind: "calendar" }}
        hideEmpty
        theme="light"
        onView={vi.fn()}
        onToggleEmpty={vi.fn()}
        onToggleTheme={vi.fn()}
        onOpenFile={vi.fn()}
      />,
    );
    // Meeting requests are mail, so they must not inflate the calendar count.
    expect(screen.getByText("Calendar").closest("button")).toHaveTextContent("346");
  });
});

describe("PDF downloads", () => {
  it("offers a PDF reading copy for filtered views", () => {
    render(<ExportDialog summary="2 messages" params={{query:"outlook"}} formats={["pdf"]} onClose={vi.fn()} />);
    expect(screen.getByRole("button", {name:/PDF reading copy/})).toBeInTheDocument();
  });
});
