import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MessageDetail, MessageSummary, Overview } from "../types";
import { Calendar } from "./Calendar";
import { ExportDialog } from "./ExportDialog";
import { ContactDetails } from "./ItemDetails";
import { ItemList } from "./ItemList";
import { MessageBody } from "./MessageBody";
import { Reader } from "./Reader";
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
  it("toggles transport headers from the header bar and shows oversized-body notice", () => {
    render(
      <MessageBody
        message={message({ headers: "Subject: Quarterly report\nFrom: alice@example.com", body_oversized: true })}
      />,
    );
    const toggle = screen.getByRole("button", { name: "Headers" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/Subject: Quarterly report/)).not.toBeInTheDocument();
    expect(screen.getByText(/showing its plain-text body/)).toBeInTheDocument();

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Message headers")).toBeInTheDocument();
    expect(screen.getByText(/Subject: Quarterly report/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Hide message headers" }));
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/Subject: Quarterly report/)).not.toBeInTheDocument();
  });

  it("hides the headers toggle and panel when showHeader is false", () => {
    render(
      <MessageBody
        showHeader={false}
        message={message({ headers: "Subject: Quarterly report\nFrom: alice@example.com" })}
      />,
    );
    expect(screen.queryByRole("button", { name: "Headers" })).not.toBeInTheDocument();
    expect(screen.queryByText("Message headers")).not.toBeInTheDocument();
    expect(screen.queryByText(/Subject: Quarterly report/)).not.toBeInTheDocument();
  });

  it("reveals and hides remote images found inside quoted HTML", () => {
    const { container } = render(
      <MessageBody
        message={message({
          body_kind: "html",
          body_html: "<p>Top reply</p>",
          quoted_html: '<img data-remote-src="https://example.test/pixel.png" alt="Logo" />',
        })}
      />,
    );
    const toggle = screen.getByRole("button", { name: "Show images" });
    fireEvent.click(toggle);
    expect(screen.getByRole("button", { name: "Hide images" })).toBeInTheDocument();
    const img = container.querySelector("img");
    expect(img).toHaveAttribute("src", "https://example.test/pixel.png");
    fireEvent.click(screen.getByRole("button", { name: "Hide images" }));
    expect(screen.getByRole("button", { name: "Show images" })).toBeInTheDocument();
  });

  it("suppresses empty body copy when the message is marked unavailable", () => {
    render(<MessageBody message={message({ body_kind: "empty", body_text: "", unavailable: true })} />);
    expect(screen.getByRole("alert")).toHaveTextContent(/could not be read/i);
    expect(screen.queryByText(/no readable body/i)).not.toBeInTheDocument();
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

  it("warns on >500 items and surfaces non-PDF download errors without closing", async () => {
    const fetcher = vi.fn().mockResolvedValue(new Response(JSON.stringify({ detail: "Too large" }), { status: 413 }));
    vi.stubGlobal("fetch", fetcher);
    const onClose = vi.fn();
    render(
      <ExportDialog
        summary="750 conversations"
        totalCount={750}
        params={{}}
        formats={["pdf", "csv"]}
        onClose={onClose}
      />,
    );
    expect(screen.getByRole("note")).toHaveTextContent(/over 500 items/i);
    fireEvent.click(screen.getByRole("button", { name: /CSV index/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Too large");
    expect(onClose).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });
});

describe("Calendar and ItemDetails regression guards", () => {
  it("jumps a historical recurring-only archive onto its historical month", async () => {
    const recurring: MessageSummary = {
      ...message({
        kind: "appointment",
        subject: "2020 Weekly Sync",
        start_at: "2020-01-06T10:00:00+00:00",
        end_at: "2020-01-06T11:00:00+00:00",
        is_recurring: true,
        recurrence: {
          kind: "weekly",
          interval: 1,
          weekdays: [1],
          month: null,
          day: null,
          effective: "2020-01-06",
          until: "2020-03-30",
          text: "Every Monday",
        },
      }),
    };
    render(<Calendar items={[recurring]} selectedId={null} loading={false} onSelect={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByLabelText("Year")).toHaveValue("2020");
      expect(screen.getByLabelText("Month")).toHaveValue("2");
    });
    expect(screen.getAllByText("2020 Weekly Sync").length).toBeGreaterThan(0);
  });

  it("renders filtered empty state with Clear filters in ItemList", () => {
    const clear = vi.fn();
    render(
      <ItemList
        items={[]}
        kind="contact"
        selectedId={null}
        loading={false}
        hasFilters
        onSelect={vi.fn()}
        onClearFilters={clear}
      />,
    );
    expect(screen.getByText("No matching items.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(clear).toHaveBeenCalled();
  });

  it("does not turn Exchange DN contact addresses into mailto links", () => {
    render(<ContactDetails message={message({ kind: "contact", contact_name: "Bob", contact_email: "/O=CORP/OU=EXCHANGE/CN=BOB" })} />);
    expect(screen.getByText("/O=CORP/OU=EXCHANGE/CN=BOB").closest("a")).toBeNull();
  });

  it("wraps child folders in role=group and uses roving tabIndex in Sidebar", () => {
    const data = overview();
    data.folders = [
      {
        id: "root",
        name: "Root",
        path: "Root",
        parent_id: null,
        message_count: 1,
        unread_count: 0,
        kind_counts: { mail: 1 },
        children: [
          {
            id: "child",
            name: "Inbox",
            path: "Root/Inbox",
            parent_id: "root",
            message_count: 2,
            unread_count: 0,
            kind_counts: { mail: 2 },
            children: [],
          },
        ],
      },
    ];
    const { container } = render(
      <Sidebar
        overview={data}
        view={{ kind: "all" }}
        hideEmpty
        theme="light"
        onView={vi.fn()}
        onToggleEmpty={vi.fn()}
        onToggleTheme={vi.fn()}
        onOpenFile={vi.fn()}
      />,
    );
    expect(container.querySelector('[role="group"]')).toBeInTheDocument();
    const treeItems = container.querySelectorAll('[role="treeitem"]');
    expect(treeItems[0]).toHaveAttribute("tabindex", "0");
    expect(treeItems[1]).toHaveAttribute("tabindex", "-1");
  });

  it("shows aggregated subtree counts and archive provenance metadata in Sidebar", () => {
    const data = overview();
    data.status.total = 42;
    data.status.cached = true;
    data.status.encryption = "compressible";
    data.folders = [
      {
        id: "parent",
        name: "Projects",
        path: "Projects",
        parent_id: null,
        message_count: 0,
        unread_count: 0,
        kind_counts: {},
        children: [
          {
            id: "sub",
            name: "Q4",
            path: "Projects/Q4",
            parent_id: "parent",
            message_count: 5,
            unread_count: 0,
            kind_counts: { mail: 5 },
            children: [],
          },
        ],
      },
    ];
    const { container } = render(
      <Sidebar
        overview={data}
        view={{ kind: "all" }}
        hideEmpty
        theme="light"
        onView={vi.fn()}
        onToggleEmpty={vi.fn()}
        onToggleTheme={vi.fn()}
        onOpenFile={vi.fn()}
      />,
    );
    expect(screen.getByText("42 items")).toBeInTheDocument();
    expect(screen.getByText("Cached")).toBeInTheDocument();
    expect(screen.getByText("Compressible")).toBeInTheDocument();
    expect(container.querySelector(".folder-count.subtree")).toHaveTextContent("5");
  });

  it("toggles dark-paper HTML styling in Reader when dark theme is active", () => {
    localStorage.removeItem("pst-email-paper");
    const htmlMsg = message({ body_kind: "html", body_html: "<p>Styled</p>" });
    const { container } = render(
      <Reader
        title="Quarterly report"
        messages={[htmlMsg]}
        loading={false}
        error={null}
        theme="dark"
        onClose={vi.fn()}
      />,
    );
    const toggle = screen.getByRole("button", { name: "Original colors" });
    expect(container.querySelector(".email-body.dark-paper")).toBeInTheDocument();
    fireEvent.click(toggle);
    expect(screen.getByRole("button", { name: "Dark paper" })).toBeInTheDocument();
    expect(container.querySelector(".email-body.dark-paper")).toBeNull();
    localStorage.removeItem("pst-email-paper");
  });

  it("uses level-2 headings in Calendar and ItemList and h1 when Reader is primaryHeading", () => {
    const appt: MessageSummary = {
      id: "cal-1",
      folder_id: "cal",
      folder_path: "Calendar",
      subject: "Planning Sync",
      sender_name: "Alice",
      sender_email: "alice@example.com",
      sent_at: "2026-12-07T10:00:00+00:00",
      received_at: null,
      is_read: true,
      importance: "normal",
      kind: "appointment",
      message_class: "IPM.Appointment",
      size: 100,
      has_attachments: false,
      attachment_count: 0,
      attachment_names: [],
      snippet: "",
      to: [],
      cc: [],
      start_at: "2026-12-07T10:00:00+00:00",
      end_at: "2026-12-07T11:00:00+00:00",
      location: "Room 1",
      organizer: "Alice",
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
    };

    const { unmount } = render(
      <Calendar items={[appt]} selectedId={null} loading={false} onSelect={vi.fn()} />,
    );
    expect(screen.getAllByRole("heading", { level: 2 }).length).toBeGreaterThanOrEqual(1);
    expect(screen.queryAllByRole("heading", { level: 3 })).toHaveLength(0);
    unmount();

    const { unmount: unmountList } = render(
      <ItemList
        items={[appt]}
        kind="appointment"
        selectedId={null}
        loading={false}
        total={1}
        onSelect={vi.fn()}
        onLoadMore={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("heading", { level: 2 }).length).toBeGreaterThanOrEqual(1);
    expect(screen.queryAllByRole("heading", { level: 3 })).toHaveLength(0);
    unmountList();

    render(
      <Reader
        title="Mobile Headline"
        messages={[message()]}
        loading={false}
        error={null}
        primaryHeading
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByRole("heading", { level: 1, name: "Mobile Headline" })).toBeInTheDocument();
  });
});
