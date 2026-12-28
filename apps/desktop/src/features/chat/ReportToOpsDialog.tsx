import { useCallback, useMemo } from "react";
import {
  OPS_REPORT_DIGEST_VERSION,
  OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestAuthorKindFromSource,
  trimOpsWhitespace,
} from "@opensecond/connect/ops-digest";
import { ReportToOpsDialog as ExtReportToOpsDialog, type OpsConnectionMode } from "@opensecond/ext-ops/desktop";
import type { OpsDigestBridge, OpsOutboxPayload } from "@opensecond/ext-ops/model";
import type { ChatMsg, CreateOpsReportRequest, CreateOpsReportResponse } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";
import { setOpsReportHeld } from "./opsOutboxDrain.ts";
import { collectDesktopOpsTelemetry } from "./opsTelemetry.ts";

export interface ReportToOpsDialogProps {
  message: ChatMsg | null;
  roomId?: number;
  roomName?: string;
  spaceName?: string;
  localEntry?: DesktopOpsOutboxEntry | null;
  previousReportId?: number | null;
  onClose: () => void;
}

const OPS_DIGEST_BRIDGE: OpsDigestBridge = {
  digestVersion: OPS_REPORT_DIGEST_VERSION,
  noteMaxChars: OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  trimOpsWhitespace,
  opsDigestAuthorKindFromSource,
  computeOpsReportDigest,
  computeOpsExcerptDigest,
};

function toOpsConnectionMode(mode: string): OpsConnectionMode {
  if (mode === "no_internet" || mode === "offline" || mode === "preview") return mode;
  if (mode === "reconnecting") return "degraded";
  return "live";
}

/** Thin Desktop adapter delegating Report to Ops confirmation, offline outbox, and 409 review UX to `@opensecond/ext-ops/desktop`. */
export function ReportToOpsDialog({ message, roomId, roomName, spaceName, localEntry, previousReportId, onClose }: ReportToOpsDialogProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeRoomId = useWorkspace((s) => s.activeRoom);
  const ownerName = useWorkspace((s) => s.ownerName);
  const { pushToast } = useToast();

  const appVersion =
    typeof window !== "undefined"
      ? (window as { opensecond?: { platform?: { appVersion?: string } } }).opensecond?.platform?.appVersion
      : undefined;

  const ui = useMemo(
    () => ({
      notify: ({ title, body, tone, durationMs }: { title: string; body?: string; tone?: string; durationMs?: number }) => {
        pushToast({
          title,
          ...(body !== undefined ? { description: body } : {}),
          tone: tone === "success" ? "success" : tone === "warn" ? "warn" : tone === "danger" ? "danger" : "info",
          ...(durationMs !== undefined ? { durationMs } : {}),
        });
      },
    }),
    [pushToast],
  );

  const collectTelemetry = useCallback(
    (_mode: OpsConnectionMode, version?: string) => collectDesktopOpsTelemetry(store.getState().connectionMode, version),
    [store],
  );

  const previewReport = useCallback(
    async (messageId: number) => {
      const client = store.getState().getClient();
      if (!client) throw new Error("Not connected");
      return client.opsReportPreview(messageId);
    },
    [store],
  );

  const createReport = useCallback(
    async (request: CreateOpsReportRequest) => {
      const client = store.getState().getClient();
      if (!client) throw new Error("Not connected");
      return client.reportMessageToOps(request);
    },
    [store],
  );

  const handleReportSent = useCallback(
    (resolvedRoomId: number, messageId: number, res: CreateOpsReportResponse) => {
      store.setState((cur) => {
        const patchReceipt = (msgs: ChatMsg[]) =>
          msgs.map((m) => {
            if (m.id !== messageId) return m;
            const otherBlocks = (m.blocks ?? []).filter((b) => b.kind !== "ops_report_receipt");
            return { ...m, blocks: [...otherBlocks, { kind: "ops_report_receipt" as const, payload: res.receipt }] };
          });
        const roomMsgs = cur.roomMessages[resolvedRoomId];
        const nextState = cur.state && cur.state.room === resolvedRoomId ? { ...cur.state, chat: patchReceipt(cur.state.chat) } : cur.state;
        if (!roomMsgs) return { state: nextState };
        return {
          roomMessages: { ...cur.roomMessages, [resolvedRoomId]: patchReceipt(roomMsgs) },
          state: nextState,
        };
      });
    },
    [store],
  );

  const handleEnqueueOffline = useCallback(
    (payload: OpsOutboxPayload) => {
      store.getState().enqueueOpsReport(payload);
    },
    [store],
  );

  const handleUpdateAndResendOffline = useCallback(
    (messageId: number, payload: OpsOutboxPayload) => {
      store.getState().updateAndResendOpsReport(messageId, payload);
    },
    [store],
  );

  const handleDiscardOffline = useCallback(
    (messageId: number) => {
      store.getState().discardOpsReport(messageId);
    },
    [store],
  );

  const handleJumpToMessage = useCallback(
    (targetRoomId: number, reportMessageId: number) => store.getState().jumpToMessage(targetRoomId, reportMessageId),
    [store],
  );

  const handleDrainOutbox = useCallback(() => store.getState().drainOpsOutbox(), [store]);

  return (
    <ExtReportToOpsDialog
      message={message}
      roomId={roomId}
      roomName={roomName}
      spaceName={spaceName}
      localEntry={localEntry}
      previousReportId={previousReportId}
      connectionMode={toOpsConnectionMode(connectionMode)}
      activeRoomId={activeRoomId}
      ownerName={ownerName}
      ui={ui}
      digest={OPS_DIGEST_BRIDGE}
      appVersion={appVersion}
      collectTelemetry={collectTelemetry}
      previewReport={previewReport}
      createReport={createReport}
      onJumpToMessage={handleJumpToMessage}
      onReportSent={handleReportSent}
      onEnqueueOffline={handleEnqueueOffline}
      onUpdateAndResendOffline={handleUpdateAndResendOffline}
      onDiscardOffline={handleDiscardOffline}
      onHoldReport={setOpsReportHeld}
      onDrainOutbox={handleDrainOutbox}
      onClose={onClose}
    />
  );
}
