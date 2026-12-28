import type { MirrorOutboxRecord } from "@opensecond/client-sync/mappers";
import type { OpsClientTelemetry } from "@/api/types.ts";
import { getDesktopBridge, isElectronMirrorBridge } from "@/platform/bridge.ts";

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
export const OPS_REPORT_OUTBOX_KIND = "ops_report";

export function opsReportOutboxClientId(messageId: number): string {
  return `ops-report:${messageId}`;
}

function normServerUrl(serverUrl: string): string {
  return serverUrl.trim().replace(/\/+$/, "");
}

function storageKey(serverUrl: string): string {
  return `${STORAGE_PREFIX}${normServerUrl(serverUrl)}`;
}

function normalizeEntry(entry: DesktopOpsOutboxEntry): DesktopOpsOutboxEntry {
  return {
    ...entry,
    status: entry.status === "sending" ? "pending" : entry.status,
    payload: {
      ...entry.payload,
      ...(entry.payload.reviewReason == null ? { reviewReason: undefined } : {}),
      ...(entry.payload.reviewMessage == null ? { reviewMessage: undefined } : {}),
    },
  };
}

/** Decodes `kind === "ops_report"` SQLite outbox rows, restoring `"review"` status from `payload.reviewReason`. */
export function decodeOpsOutboxRecords(rows: readonly MirrorOutboxRecord[]): Record<number, DesktopOpsOutboxEntry> {
  const out: Record<number, DesktopOpsOutboxEntry> = {};
  for (const row of rows) {
    if (row.kind !== OPS_REPORT_OUTBOX_KIND) continue;
    let parsed: unknown;
    try {
      parsed = JSON.parse(row.payloadJson) as unknown;
    } catch {
      continue;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) continue;
    const payload = parsed as Partial<DesktopOpsReportPayload>;
    if (typeof payload.messageId !== "number" || !Number.isFinite(payload.messageId) || payload.messageId <= 0) continue;
    const clientId = typeof payload.clientReportId === "string" && payload.clientReportId.trim() ? payload.clientReportId : row.clientId;
    const status: DesktopOpsOutboxStatus = payload.reviewReason != null ? "review" : row.status === "failed" ? "failed" : "pending";
    const lastError =
      typeof row.lastError === "string" && row.lastError.trim()
        ? row.lastError
        : typeof payload.reviewMessage === "string" && payload.reviewMessage.trim()
          ? payload.reviewMessage
          : null;
    out[payload.messageId] = normalizeEntry({
      clientId,
      status,
      lastError,
      payload: payload as DesktopOpsReportPayload,
    });
  }
  return out;
}

/** Persists one `ops_report` entry in SQLite mirror (encoding `"review"` as SQLite `"failed"` with `payload.reviewReason`). */
export function persistOpsOutboxEntry(serverUrl: string | null | undefined, entry: DesktopOpsOutboxEntry): void {
  if (!serverUrl) return;
  const bridge = getDesktopBridge();
  if (!isElectronMirrorBridge(bridge) || !bridge.mirror.enqueueOutbox) return;
  const norm = normServerUrl(serverUrl);
  if (!norm) return;
  const sqliteStatus: "pending" | "failed" = entry.status === "failed" || entry.status === "review" ? "failed" : "pending";
  bridge.mirror
    .enqueueOutbox({
      serverUrl: norm,
      clientId: opsReportOutboxClientId(entry.payload.messageId),
      kind: OPS_REPORT_OUTBOX_KIND,
      roomId: entry.payload.roomId > 0 ? entry.payload.roomId : null,
      payload: entry.payload,
      status: sqliteStatus,
      lastError: entry.lastError,
    })
    .catch(() => undefined);
}

/** Updates retry status/error for an `ops_report` row without rewriting payload when not transitioning out of review. */
export function markOpsOutboxEntryRetry(serverUrl: string | null | undefined, entry: DesktopOpsOutboxEntry): void {
  if (!serverUrl) return;
  const bridge = getDesktopBridge();
  if (!isElectronMirrorBridge(bridge)) return;
  const norm = normServerUrl(serverUrl);
  if (!norm) return;
  if (entry.payload.reviewReason == null && bridge.mirror.markOutboxRetry) {
    bridge.mirror
      .markOutboxRetry({
        serverUrl: norm,
        clientId: opsReportOutboxClientId(entry.payload.messageId),
        status: entry.status === "failed" ? "failed" : "pending",
        lastError: entry.lastError ?? "",
      })
      .catch(() => undefined);
    return;
  }
  persistOpsOutboxEntry(norm, entry);
}

/** Removes one `ops_report` row from SQLite mirror. */
export function removeOpsOutboxEntry(serverUrl: string | null | undefined, messageId: number): void {
  if (!serverUrl) return;
  const bridge = getDesktopBridge();
  if (!isElectronMirrorBridge(bridge) || !bridge.mirror.removeOutbox) return;
  const norm = normServerUrl(serverUrl);
  if (!norm) return;
  bridge.mirror.removeOutbox(norm, opsReportOutboxClientId(messageId)).catch(() => undefined);
}

/** Saves an ops_report map update to SQLite mirror (Electron) or localStorage (browser fallback). */
export function writeOpsOutboxChange(
  serverUrl: string | null | undefined,
  nextMap: Record<number, DesktopOpsOutboxEntry>,
  change: { kind: "put" | "retry"; entry: DesktopOpsOutboxEntry } | { kind: "remove"; messageId: number },
): void {
  if (!isElectronMirrorBridge()) {
    saveDesktopOpsOutbox(serverUrl, nextMap);
    return;
  }
  if (change.kind === "remove") removeOpsOutboxEntry(serverUrl, change.messageId);
  else if (change.kind === "put") persistOpsOutboxEntry(serverUrl, change.entry);
  else markOpsOutboxEntryRetry(serverUrl, change.entry);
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
      out[msgId] = normalizeEntry(entry);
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
