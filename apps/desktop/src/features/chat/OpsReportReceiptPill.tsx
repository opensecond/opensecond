import type { OpsReportReceiptBlock } from "@/api/types.ts";
import { Icon, cn, useToast } from "@/design-system/index.ts";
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

/** Quiet receipt pill linking a reported message to its tracking card inside `#ops`, or showing local outbox state. */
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

  if (localEntry) {
    const targetName = localEntry.payload.targetRoomName || "ops";
    let label: string;
    let testId = `ops-local-pill-${localEntry.payload.messageId}`;
    let handleClick: (() => void) | undefined;
    let borderClass = "border-[var(--eh-border-subtle)]";
    let textClass = "text-[var(--eh-text-muted)]";
    let ariaLabel: string | undefined;
    let showChevron = false;
    let leadingIcon;

    if (localEntry.status === "sending") {
      label = `Sending to #${targetName}`;
      leadingIcon = <Icon name="loader" className="h-3 w-3 shrink-0 animate-spin text-[var(--eh-text-muted)]" aria-hidden="true" />;
    } else if (localEntry.status === "pending") {
      label = serverUnreachable ? "Can't reach your server. It sends when it's back." : "Will send when you're back online";
      leadingIcon = <Icon name="clock" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
    } else if (localEntry.status === "review") {
      label = "Review before sending";
      ariaLabel = localEntry.payload.reviewMessage ? `${label}. ${localEntry.payload.reviewMessage}` : label;
      borderClass = "border-[var(--eh-warn)]/60";
      textClass = "text-[var(--eh-text)]";
      testId = `ops-review-pill-${localEntry.payload.messageId}`;
      showChevron = true;
      handleClick = onOpenReview;
      leadingIcon = <Icon name="eye" className="h-3 w-3 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />;
    } else {
      label = "Didn't send. Try again";
      borderClass = "border-[var(--eh-danger)]/60";
      textClass = "text-[var(--eh-danger-text)]";
      testId = `ops-failed-pill-${localEntry.payload.messageId}`;
      handleClick = onRetryLocal;
      leadingIcon = <Icon name="rotate-ccw" className="h-3 w-3 shrink-0 text-[var(--eh-danger-text)]" aria-hidden="true" />;
    }

    const content = (
      <>
        {leadingIcon}
        {localEntry.status === "failed" ? (
          <span className="truncate">
            {"Didn't send. "}
            <span className="font-semibold underline underline-offset-2">Try again</span>
          </span>
        ) : (
          <span className={cn("truncate", localEntry.status === "review" && "font-semibold")}>{label}</span>
        )}
        {showChevron && <Icon name="chevron-right" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />}
      </>
    );

    if (handleClick) {
      return (
        <button
          type="button"
          data-testid={testId}
          data-status={localEntry.status}
          aria-label={ariaLabel}
          title={localEntry.payload.reviewMessage ?? localEntry.lastError ?? label}
          onClick={handleClick}
          className={cn(
            "mt-1 inline-flex h-[22px] max-w-full items-center gap-1.5 rounded-full border bg-[var(--eh-surface-raised)]/65 px-2 text-micro font-medium transition-colors hover:border-[var(--eh-border)]",
            borderClass,
            textClass,
            align === "end" ? "self-end" : "self-start",
          )}
        >
          {content}
        </button>
      );
    }

    return (
      <span
        data-testid={testId}
        data-status={localEntry.status}
        title={label}
        className={cn(
          "mt-1 inline-flex h-[22px] max-w-full items-center gap-1.5 rounded-full border bg-[var(--eh-surface-raised)]/65 px-2 text-micro font-medium",
          borderClass,
          textClass,
          align === "end" ? "self-end" : "self-start",
        )}
      >
        {content}
      </span>
    );
  }

  if (!receipt) return null;

  const label =
    receipt.status === "resolved"
      ? `Resolved in #${receipt.targetRoomName}`
      : receipt.status === "investigating"
        ? `Investigating in #${receipt.targetRoomName}`
        : `Reported to #${receipt.targetRoomName}`;
  const leadingIcon =
    receipt.status === "resolved" ? (
      <Icon name="check" className="h-3 w-3 shrink-0 text-[var(--eh-success)]" aria-hidden="true" />
    ) : receipt.status === "investigating" ? (
      <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-accent)]" />
    ) : (
      <Icon name="bug" className="h-3 w-3 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
    );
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
          .then((found) => {
            if (!found) pushToast({ title: "The message was deleted", tone: "info" });
          })
          .catch(() => undefined);
      }}
      className={cn(
        "mt-1 inline-flex h-[22px] max-w-full items-center gap-1.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-2 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
        align === "end" ? "self-end" : "self-start",
      )}
    >
      {leadingIcon}
      <span className="truncate">{label}</span>
      <Icon name="chevron-right" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
    </button>
  );
}
