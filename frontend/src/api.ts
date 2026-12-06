import { createContext, useContext } from "react";
import type {
  ArchiveSnapshot, Folder, MessageDetail, MessageSummary, Overview, Page, Status, ThreadSummary,
} from "./types";

export class ApiError extends Error {
  constructor(message: string, public code?: string) { super(message); }
}

async function responseError(response: Response): Promise<ApiError> {
  try {
    const body = await response.json();
    if (typeof body.detail === "string") return new ApiError(body.detail);
    if (body.detail?.message) return new ApiError(body.detail.message, body.detail.code);
    if (Array.isArray(body.detail)) return new ApiError("Check the file path and request values.");
  } catch { /* use HTTP status */ }
  return new ApiError(`Request failed (${response.status} ${response.statusText})`);
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, init);
  if (!response.ok) throw await responseError(response);
  if (response.status === 204) return undefined as T;
  return (await response.json()) as T;
}

export async function downloadFile(url: string): Promise<void> {
  const response = await fetch(url);
  if (!response.ok) throw await responseError(response);
  const blob = await response.blob();
  const disposition = response.headers.get("Content-Disposition") ?? "";
  const encoded = disposition.match(/filename\*=UTF-8''([^;]+)/i)?.[1];
  const ordinary = disposition.match(/filename="([^"]+)"/i)?.[1];
  const format = new URLSearchParams(url.split("?")[1] ?? "").get("format");
  const fallbackExt = format === "eml-zip" ? "zip" : format || "pdf";
  let filename = ordinary ?? `export.${fallbackExt}`;
  if (encoded) { try { filename = decodeURIComponent(encoded); } catch { /* use fallback */ } }
  const href = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = href;
  link.download = filename;
  document.body.append(link);
  link.click();
  link.remove();
  // The WebKit save panel can stay open far longer than a browser download.
  // Revoking immediately would invalidate the blob before the user picks a path.
  window.setTimeout(() => URL.revokeObjectURL(href), 10 * 60 * 1000);
}

type QueryValue = string | number | boolean | undefined;

export function createApi(archiveId?: string) {
  const url = (path: string) => archiveId
    ? `${path}${path.includes("?") ? "&" : "?"}archive_id=${encodeURIComponent(archiveId)}` : path;
  const scoped = <T,>(path: string) => request<T>(url(path));
  let openController: AbortController | null = null;
  return {
    overview: () => scoped<Overview>("/api/overview"),
    status: () => scoped<Status>("/api/status"),
    folders: () => scoped<Folder[]>("/api/folders"),
    archives: () => request<ArchiveSnapshot>("/api/archives"),
    activate: (id: string) => request<Status>(`/api/archives/${encodeURIComponent(id)}/activate`, {method:"POST"}),
    close: (id: string) => request<void>(`/api/archives/${encodeURIComponent(id)}`, {method:"DELETE"}),
    open: (path: string) => {
      openController?.abort();
      const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
      openController = controller;
      return request<Status>("/api/open", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ path }),
        signal: controller?.signal,
      }).finally(() => {
        if (openController === controller) openController = null;
      });
    },
    cancelOpen: () => {
      openController?.abort();
      openController = null;
    },
    pick: () => request<{ path: string }>("/api/pick", { method: "POST" }),
    threads: (params: Record<string, QueryValue>) => scoped<Page<ThreadSummary>>(`/api/threads?${toQuery(params)}`),
    thread: (key: string) => scoped<{key:string; subject:string; messages:MessageDetail[]}>(`/api/threads/${encodeURIComponent(key)}`),
    messages: (params: Record<string, QueryValue>) => scoped<Page<MessageSummary>>(`/api/messages?${toQuery(params)}`),
    message: (id: string) => scoped<MessageDetail>(`/api/messages/${encodeURIComponent(id)}`),
    attachmentUrl: (messageId: string, attachmentId: string, download = false) => url(
      `/api/messages/${encodeURIComponent(messageId)}/attachments/${encodeURIComponent(attachmentId)}/${download ? "raw" : "content"}`),
    attachmentPreview: (messageId:string, attachmentId:string) => scoped<{name:string; text:string; truncated:boolean}>(
      `/api/messages/${encodeURIComponent(messageId)}/attachments/${encodeURIComponent(attachmentId)}/preview`),
    attachmentsZipUrl: (messageId: string) => url(`/api/messages/${encodeURIComponent(messageId)}/attachments.zip`),
    emlUrl: (messageId: string) => url(`/api/messages/${encodeURIComponent(messageId)}/eml`),
    messagePdfUrl: (messageId: string) => url(`/api/messages/${encodeURIComponent(messageId)}/pdf`),
    threadPdfUrl: (key: string) => url(`/api/threads/${encodeURIComponent(key)}/pdf`),
    exportUrl: (params: Record<string, QueryValue>, format: string) => url(`/api/export?${toQuery({...params,format})}`),
  };
}

export const api = createApi();
export const ArchiveApiContext = createContext(api);
export const useArchiveApi = () => useContext(ArchiveApiContext);

function toQuery(params: Record<string, QueryValue>): string {
  const search = new URLSearchParams();
  for (const [key,value] of Object.entries(params)) {
    if (value === undefined || value === "") continue;
    search.set(key,String(value));
  }
  return search.toString();
}
