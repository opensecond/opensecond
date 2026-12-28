import type { OpsClientTelemetry } from "@/api/types.ts";

export type DesktopOpsOutboxStatus = "pending" | "sending" | "review" | "failed";

export type DesktopOpsReviewReason =
  "message_changed" | "note_redacted" | "message_redacted" | "details_changed" | "version_mismatch" | "message_deleted";

export interface DesktopOpsReportPayload {
  roomId: number;
  messageId: number;
  targetRoomName?: string;
  note?: string;
  includeContext: boolean;
  digestVersion: number;
  previewDigest: string;
  excerptDigest?: string;
  clientReportId: string;
  clientReportedAt: string;
  previousReportId?: number;
  reporterName?: string;
  telemetry?: OpsClientTelemetry;
  reviewReason?: DesktopOpsReviewReason;
  reviewMessage?: string;
  reviewPayload?: unknown;
}

export interface DesktopOpsOutboxEntry {
  clientId: string;
  status: DesktopOpsOutboxStatus;
  lastError: string | null;
  payload: DesktopOpsReportPayload;
}

const STORAGE_PREFIX = "opensecond.opsOutbox.v1:";

function storageKey(serverUrl: string): string {
  return `${STORAGE_PREFIX}${serverUrl.trim().replace(/\/+$/, "")}`;
}

export function loadDesktopOpsOutbox(serverUrl: string | null | undefined): Record<number, DesktopOpsOutboxEntry> {
  if (!serverUrl || typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(storageKey(serverUrl));
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<number, DesktopOpsOutboxEntry> = {};
    for (const [k, v] of Object.entries(parsed)) {
      const msgId = Number(k);
      if (!Number.isFinite(msgId) || msgId <= 0 || !v || typeof v !== "object") continue;
      const entry = v as DesktopOpsOutboxEntry;
      if (!entry.clientId || !entry.payload || typeof entry.payload.messageId !== "number") continue;
      out[msgId] = {
        ...entry,
        status: entry.status === "sending" ? "pending" : entry.status,
        payload: {
          ...entry.payload,
          ...(entry.payload.reviewReason == null ? { reviewReason: undefined } : {}),
          ...(entry.payload.reviewMessage == null ? { reviewMessage: undefined } : {}),
        },
      };
    }
    return out;
  } catch {
    return {};
  }
}

export function saveDesktopOpsOutbox(serverUrl: string | null | undefined, entries: Record<number, DesktopOpsOutboxEntry>): void {
  if (!serverUrl || typeof localStorage === "undefined") return;
  try {
    const key = storageKey(serverUrl);
    if (Object.keys(entries).length === 0) {
      localStorage.removeItem(key);
    } else {
      localStorage.setItem(key, JSON.stringify(entries));
    }
  } catch {
    // Ignore storage quota or private-browsing failures.
  }
}

export function clearDesktopOpsOutbox(serverUrl: string | null | undefined): void {
  saveDesktopOpsOutbox(serverUrl, {});
}
