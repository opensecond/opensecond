import type { IncidentLinkedWork, IncidentRuntimeMeta, IncidentSourceMeta, OpsClientTelemetry, OpsReportStatus } from "@/api/types.ts";
import { formatOpsTime } from "./opsBlocks.ts";
import type { DesktopOpsReviewReason } from "./opsOutbox.ts";

export function opsStatusLabel(status: OpsReportStatus): string {
  if (status === "investigating") return "Investigating";
  if (status === "resolved") return "Resolved";
  return "Open";
}

export interface OpsDetailRow {
  label: string;
  value: string;
}

export interface OpsDetailChip {
  id: "room" | "task" | "model" | "run" | "app" | "network";
  label: string;
  rows: OpsDetailRow[];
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

export function opsMismatchParts(reason: DesktopOpsReviewReason): { title: string; body: string } {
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

export function opsMismatchBanner(reason: DesktopOpsReviewReason): string {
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
