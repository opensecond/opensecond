import type { OpsReportReceiptBlock } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface OpsReportReceiptPillProps {
  receipt: OpsReportReceiptBlock;
  align?: "start" | "end";
}

/** Quiet receipt pill linking a reported message directly to its tracking card inside `#ops`. */
export function OpsReportReceiptPill({ receipt, align = "start" }: OpsReportReceiptPillProps) {
  const store = useWorkspaceStoreApi();
  const label =
    receipt.status === "resolved"
      ? `Resolved in #${receipt.targetRoomName}`
      : receipt.status === "investigating"
        ? `Investigating in #${receipt.targetRoomName}`
        : `Reported to #${receipt.targetRoomName}`;
  const dotClass =
    receipt.status === "resolved"
      ? "bg-[var(--eh-success)]"
      : receipt.status === "investigating"
        ? "bg-[var(--eh-accent)]"
        : "bg-[var(--eh-warn)]";
  const title = receipt.resolution ? `${label} · ${receipt.resolution}` : `${label} (#${receipt.reportId})`;

  return (
    <button
      type="button"
      data-testid={`ops-receipt-pill-${receipt.reportId}`}
      data-status={receipt.status}
      title={title}
      onClick={() => {
        store
          .getState()
          .jumpToMessage(receipt.targetRoomId, receipt.reportMessageId)
          .catch(() => undefined);
      }}
      className={cn(
        "mt-1 inline-flex h-[22px] max-w-full items-center gap-1.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-2 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
        align === "end" ? "self-end" : "self-start",
      )}
    >
      <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dotClass)} />
      <span className="truncate">{label}</span>
    </button>
  );
}
