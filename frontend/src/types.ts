export type ItemKind = "mail" | "meeting" | "appointment" | "contact" | "task" | "note" | "other";

export interface Status {
  archive_id?: string | null;
  password_protected?: boolean | null;
  encryption?: string;
  open: boolean;
  path: string | null;
  name: string | null;
  indexing: boolean;
  indexed: number;
  total: number;
  progress: number;
  warnings: number;
  warning_samples?: string[];
  error: string | null;
  cached?: boolean;
  counts: Record<string, number>;
}

export interface Folder {
  id: string;
  name: string;
  path: string;
  parent_id: string | null;
  message_count: number;
  unread_count: number;
  kind_counts: Record<string, number>;
  children: Folder[];
}

export interface Overview {
  status: Status;
  folders: Folder[];
}

export interface Attachment {
  id: string;
  name: string;
  size: number;
  mime_type: string;
  inline: boolean;
}

export interface ThreadSummary {
  key: string;
  subject: string;
  message_count: number;
  unread_count: number;
  participants: string[];
  snippet: string;
  latest_at: string | null;
  has_attachments: boolean;
  attachment_names: string[];
  message_ids: string[];
  folder_path: string;
  is_read: boolean;
  important: boolean;
}

export interface RecurrenceRule {
  kind: "daily" | "weekdays" | "weekly" | "yearly";
  interval?: number;
  weekdays: number[];
  month: number | null;
  day: number | null;
  effective: string | null;
  until: string | null;
  text: string;
}

export interface MessageSummary {
  id: string;
  folder_id: string;
  folder_path: string;
  subject: string;
  sender_name: string;
  sender_email: string;
  sent_at: string | null;
  received_at: string | null;
  is_read: boolean;
  importance: "low" | "normal" | "high";
  kind: ItemKind;
  message_class: string;
  size: number;
  has_attachments: boolean;
  attachment_count: number;
  inline_attachment_count?: number;
  attachment_names: string[];
  snippet: string;
  to: string[];
  cc: string[];
  start_at: string | null;
  end_at: string | null;
  location: string;
  organizer: string;
  is_recurring: boolean;
  is_all_day: boolean;
  flag_status: string;
  contact_name: string;
  contact_email: string;
  contact_phone: string;
  contact_mobile: string;
  contact_company: string;
  contact_title: string;
  contact_department: string;
  contact_office: string;
  contact_manager: string;
  task_status: string;
  task_percent: number | null;
  task_owner: string;
  is_complete: boolean;
  completed_at: string | null;
  recurrence?: RecurrenceRule | null;
}

export interface MessageDetail extends MessageSummary {
  body_kind: "html" | "text" | "rtf" | "empty";
  body_html: string;
  quoted_html: string;
  body_text: string;
  quoted_text: string;
  headers: string;
  attachments: Attachment[];
  previewable?: string[];
  unavailable?: boolean;
  body_oversized?: boolean;
}

export interface Page<T> {
  items: T[];
  total: number;
  offset: number;
  limit: number;
  message_total?: number;
}

export interface ArchiveSnapshot {
  active_id: string | null;
  archives: Status[];
  recent: {path: string; name: string}[];
  startup_error: {code: string; message: string} | null;
  max_open: number;
}
