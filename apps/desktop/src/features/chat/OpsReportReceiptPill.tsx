import { useMemo } from "react";
import { OpsReportReceiptPill as ExtOpsReportReceiptPill } from "@opensecond/ext-ops/desktop";
import type { OpsReportReceiptBlock } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";

export interface OpsReportReceiptPillProps {
  receipt?: OpsReportReceiptBlock | null;
  localEntry?: DesktopOpsOutboxEntry | null;
  serverUnreachable?: boolean;
  align?: "start" | "end";
  onOpenReview?: () => void;
  onRetryLocal?: () => void;
}

/** Quiet receipt pill delegating to `@opensecond/ext-ops/desktop` with Desktop toast and jump handlers. */
export function OpsReportReceiptPill({
  receipt,
  localEntry,
  serverUnreachable = false,
  align = "start",
  onOpenReview,
  onRetryLocal,
}: OpsReportReceiptPillProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();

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

  return (
    <ExtOpsReportReceiptPill
      receipt={receipt}
      localEntry={localEntry}
      serverUnreachable={serverUnreachable}
      align={align}
      ui={ui}
      onJumpToMessage={(targetRoomId, reportMessageId) => store.getState().jumpToMessage(targetRoomId, reportMessageId)}
      onOpenReview={onOpenReview}
      onRetryLocal={onRetryLocal}
    />
  );
}
