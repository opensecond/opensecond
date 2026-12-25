import type {
  IncidentLinkedWork,
  IncidentReportBlock,
  IncidentRuntimeMeta,
  IncidentSourceMeta,
  MessageBlock,
  OpsClientTelemetry,
  OpsReportReceiptBlock,
  OpsReportStatus,
} from "@/api";
import type { LocalOpsReportEntry, OpsReviewReason } from "@/sync/outbox";

export interface OpsDetailRow {
  label: string;
  value: string;
}

export interface OpsDetailChip {
  id: "room" | "task" | "model" | "run" | "app" | "network";
  label: string;
  rows: OpsDetailRow[];
}

export interface OpsMenuDescriptor {
  kind: "new" | "open" | "investigating" | "report_again" | "sending" | "pending" | "failed" | "review";
  label: string;
  subtitle: string;
  icon: "bug";
  disabled?: boolean;
}

/** Returns the first `incident_report` block attached to a message, if present. */
export function getIncidentReportBlock(blocks?: readonly MessageBlock[] | null): IncidentReportBlock | null {
  const hit = blocks?.find((b) => b.kind === "incident_report");
  return hit ? (hit.payload as IncidentReportBlock) : null;
}

/** Returns the first `ops_report_receipt` block attached to a message, if present. */
export function getOpsReportReceiptBlock(blocks?: readonly MessageBlock[] | null): OpsReportReceiptBlock | null {
  const hit = blocks?.find((b) => b.kind === "ops_report_receipt");
  return hit ? (hit.payload as OpsReportReceiptBlock) : null;
}

/** True when a message carries an `incident_report` card (standalone and non-reportable). */
export function hasIncidentReportBlock(blocks?: readonly MessageBlock[] | null): boolean {
  return getIncidentReportBlock(blocks) !== null;
}

/** Generates a client idempotency key for safe offline retries. */
export function createClientReportId(): string {
  if (typeof globalThis.crypto?.randomUUID === "function") {
    return globalThis.crypto.randomUUID();
  }
  return `ops-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

export function opsStatusLabel(status: OpsReportStatus): string {
  if (status === "investigating") return "Investigating";
  if (status === "resolved") return "Resolved";
  return "Open";
}

/** Formats an ISO timestamp using the device locale and clock style. */
export function formatOpsTime(iso?: string | null): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  return new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export function formatOpsNetworkState(state?: string | null): string {
  if (state === "no_internet") return "Offline";
  if (state === "offline") return "Server unreachable";
  if (state === "degraded") return "Reconnecting";
  if (state === "online") return "Online";
  return state ? state : "";
}

export function formatOpsTransport(transport?: string | null): string {
  if (transport === "direct") return "Direct";
  if (transport === "fallback") return "Fallback";
  if (transport === "preview") return "Preview";
  return transport ? transport : "";
}

export function formatOpsPlatform(platform?: string | null): string {
  if (platform === "ios") return "iOS";
  if (platform === "android") return "Android";
  if (platform === "darwin") return "macOS";
  if (platform === "win32") return "Windows";
  if (platform === "linux") return "Linux";
  return platform ? platform : "";
}

export function formatOpsAppLabel(appVersion?: string | null, platform?: string | null): string {
  const version = appVersion?.trim() ?? "";
  const platformLabel = formatOpsPlatform(platform);
  if (version && platformLabel) return `${version} on ${platformLabel}`;
  return version || platformLabel;
}

export function opsMismatchParts(reason: OpsReviewReason): { title: string; body: string } {
  switch (reason) {
    case "message_changed":
      return { title: "The message changed.", body: "Not sent yet. Check it, then send." };
    case "note_redacted":
      return { title: "A key was hidden in your note.", body: "Not sent yet. Check the note, then send." };
    case "message_redacted":
      return { title: "A key was hidden in the message.", body: "Not sent yet. Check it, then send." };
    case "message_deleted":
      return { title: "The message was deleted.", body: "" };
    case "details_changed":
    case "version_mismatch":
    default:
      return { title: "The details changed.", body: "Not sent yet. Check them, then send." };
  }
}

export function opsMismatchBanner(reason: OpsReviewReason): string {
  const parts = opsMismatchParts(reason);
  return parts.body ? `${parts.title} ${parts.body}` : parts.title;
}

export function buildOpsDetailChips(input: {
  source?: Partial<IncidentSourceMeta> | null;
  roomName?: string | null;
  spaceName?: string | null;
  messageId?: number | null;
  messageAt?: string | null;
  runtime?: IncidentRuntimeMeta | null;
  linked?: IncidentLinkedWork | null;
  telemetry?: OpsClientTelemetry | null;
}): OpsDetailChip[] {
  const chips: OpsDetailChip[] = [];

  const srcRoom = input.source?.roomName ?? input.roomName ?? "";
  const srcSpace = input.source?.spaceName ?? input.spaceName ?? "";
  const srcMsgId = input.source?.messageId ?? input.messageId ?? null;
  const srcMsgAt = input.source?.messageAt ?? input.messageAt ?? null;
  const roomKind = input.source?.roomKind;
  const roomLabel = srcRoom ? (roomKind === "direct" ? srcRoom : `#${srcRoom}`) : roomKind === "bounded" ? "Thread" : "Chat";
  const roomRows: OpsDetailRow[] = [];
  if (srcSpace) roomRows.push({ label: "Space", value: srcSpace });
  if (srcRoom) roomRows.push({ label: roomKind === "bounded" ? "Thread" : "Room", value: roomKind === "direct" ? srcRoom : `#${srcRoom}` });
  if (srcMsgId != null) roomRows.push({ label: "Message", value: `#${srcMsgId}` });
  const msgTime = formatOpsTime(srcMsgAt);
  if (msgTime) roomRows.push({ label: "Time", value: msgTime });
  chips.push({ id: "room", label: roomLabel, rows: roomRows.length > 0 ? roomRows : [{ label: "Room", value: roomLabel }] });

  if (input.linked && (input.linked.taskKey || input.linked.taskTitle || input.linked.parentRoomName)) {
    const taskLabel = input.linked.taskKey || input.linked.taskTitle || "Task";
    const taskRows: OpsDetailRow[] = [];
    if (input.linked.taskKey || input.linked.taskTitle) {
      taskRows.push({
        label: "Task",
        value: [input.linked.taskKey, input.linked.taskTitle].filter(Boolean).join(" · "),
      });
    }
    if (input.linked.taskStatus) taskRows.push({ label: "Status", value: input.linked.taskStatus });
    if (input.linked.parentRoomName) taskRows.push({ label: "Parent room", value: `#${input.linked.parentRoomName}` });
    chips.push({ id: "task", label: taskLabel, rows: taskRows });
  }

  if (input.runtime) {
    const modelRows: OpsDetailRow[] = [];
    if (input.runtime.model) modelRows.push({ label: "Model", value: input.runtime.model });
    if (input.runtime.driver) modelRows.push({ label: "Runs on", value: input.runtime.driver });
    if (modelRows.length > 0) {
      chips.push({
        id: "model",
        label: input.runtime.model ?? input.runtime.driver ?? "Model",
        rows: modelRows,
      });
    }

    const runRows: OpsDetailRow[] = [];
    if (input.runtime.runId != null) runRows.push({ label: "Run", value: String(input.runtime.runId) });
    if (input.runtime.sessionId) runRows.push({ label: "Session", value: input.runtime.sessionId });
    if (input.runtime.machine) runRows.push({ label: "Computer", value: input.runtime.machine });
    if (input.runtime.traceSteps != null) runRows.push({ label: "Steps", value: `${input.runtime.traceSteps} (only the number)` });
    if (runRows.length > 0) {
      chips.push({
        id: "run",
        label: input.runtime.runId != null ? `Run ${input.runtime.runId}` : (input.runtime.machine ?? "Run"),
        rows: runRows,
      });
    }
  }

  if (input.telemetry) {
    const platform = formatOpsPlatform(input.telemetry.platform);
    const version = input.telemetry.appVersion ?? "";
    const appRows: OpsDetailRow[] = [];
    if (version) appRows.push({ label: "Version", value: version });
    if (platform) appRows.push({ label: "System", value: platform });
    if (appRows.length > 0) {
      chips.push({
        id: "app",
        label: formatOpsAppLabel(version, input.telemetry.platform) || "App",
        rows: appRows,
      });
    }

    const net = formatOpsNetworkState(input.telemetry.networkState);
    const conn = formatOpsTransport(input.telemetry.transport);
    const netRows: OpsDetailRow[] = [];
    if (net) netRows.push({ label: "Network", value: net });
    if (conn) netRows.push({ label: "Connection", value: conn });
    if (netRows.length > 0) {
      chips.push({
        id: "network",
        label: net || conn || "Network",
        rows: netRows,
      });
    }
  }

  return chips;
}

export function buildOpsMenuDescriptor(receipt?: OpsReportReceiptBlock | null, localEntry?: LocalOpsReportEntry | null): OpsMenuDescriptor {
  if (localEntry) {
    if (localEntry.status === "sending") {
      return { kind: "sending", label: "Report to Ops", subtitle: "Sending now", icon: "bug", disabled: true };
    }
    if (localEntry.status === "pending") {
      return { kind: "pending", label: "Report to Ops", subtitle: "Waiting to send. Open or discard", icon: "bug" };
    }
    if (localEntry.status === "failed") {
      return { kind: "failed", label: "Report to Ops", subtitle: "Didn't send. Your note is kept", icon: "bug" };
    }
    return {
      kind: "review",
      label: "Review before sending",
      subtitle: localEntry.payload.reviewMessage ?? "Check before sending",
      icon: "bug",
    };
  }
  if (receipt) {
    if (receipt.status === "resolved") {
      const time = formatOpsTime(receipt.resolvedAt ?? receipt.reportedAt);
      return {
        kind: "report_again",
        label: "Report again",
        subtitle: time ? `Resolved ${time}` : "Resolved",
        icon: "bug",
      };
    }
    const time = formatOpsTime(receipt.reportedAt);
    if (receipt.status === "investigating") {
      return {
        kind: "investigating",
        label: "Open the report",
        subtitle: time ? `Investigating · Reported ${time}` : "Investigating",
        icon: "bug",
      };
    }
    return {
      kind: "open",
      label: "Open the report",
      subtitle: time ? `Reported ${time}` : "Reported",
      icon: "bug",
    };
  }
  return {
    kind: "new",
    label: "Report to Ops",
    subtitle: "Something in OpenSecond broke",
    icon: "bug",
  };
}
