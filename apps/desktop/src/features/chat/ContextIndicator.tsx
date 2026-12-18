import { useState } from "react";
import { Badge, Button, Popover, ProgressBar, Tooltip, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import {
  clampContextPercent,
  contextSeverity,
  formatCompactedLabel,
  formatTokenCount,
  hasDisplayableContext,
  type ContextSeverity,
} from "./contextFormat.ts";

const RING_RADIUS = 6.5;
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

const STROKE_CLASSES: Record<ContextSeverity, string> = {
  normal: "stroke-[var(--eh-text)]",
  warning: "stroke-[var(--eh-warn)]",
  danger: "stroke-[var(--eh-danger)]",
};

const TEXT_CLASSES: Record<ContextSeverity, string> = {
  normal: "text-[var(--eh-text-muted)]",
  warning: "text-[var(--eh-warn-text)]",
  danger: "text-[var(--eh-danger-text)]",
};

const BG_TINT_CLASSES: Record<ContextSeverity, string> = {
  normal: "hover:bg-[var(--eh-hover)]",
  warning: "bg-[var(--eh-warn-soft)]/60 hover:bg-[var(--eh-warn-soft)]",
  danger: "bg-[var(--eh-danger-soft)]/70 hover:bg-[var(--eh-danger-soft)]",
};

function progressToneOf(severity: ContextSeverity): "accent" | "warn" | "danger" {
  if (severity === "danger") return "danger";
  if (severity === "warning") return "warn";
  return "accent";
}

export interface ContextIndicatorProps {
  roomId: number;
}

/** Optional compact circular progress ring & detail popover showing per-room context window occupancy. */
export function ContextIndicator({ roomId }: ContextIndicatorProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [open, setOpen] = useState(false);
  const [hiding, setHiding] = useState(false);

  const showContextIndicator = useWorkspace((s) => s.showContextIndicator);
  const roomContextMap = useWorkspace((s) => s.roomContextByRoom);
  const state = useWorkspace((s) => s.state);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const liveTurn = useWorkspace((s) => s.liveTurn);

  const usage =
    roomContextMap[roomId] !== undefined
      ? roomContextMap[roomId]
      : state?.room === roomId
        ? (state.roomContext ?? null)
        : activeRoom === roomId
          ? (liveTurn?.context ?? null)
          : null;

  if (!showContextIndicator || !hasDisplayableContext(usage)) {
    return null;
  }

  const pct = clampContextPercent(usage.percent);
  const severity = contextSeverity(pct);
  const dashOffset = RING_CIRCUMFERENCE * (1 - pct / 100);
  const usedLabel = formatTokenCount(usage.usedTokens);
  const maxLabel = formatTokenCount(usage.maxTokens);
  const compactedLabel = formatCompactedLabel(usage.compactedAt);
  const hasBreakdown = usage.inputTokens != null || usage.cacheReadTokens != null || usage.cacheWriteTokens != null;
  const triggerAriaLabel = `Context window ${pct}% used, ${usedLabel} of ${maxLabel} tokens`;

  const handleHideIndicator = async (close: () => void) => {
    setHiding(true);
    try {
      await store.getState().setShowContextIndicator(false);
      close();
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Failed to update preference", tone: "danger" });
    } finally {
      setHiding(false);
    }
  };

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      side="top"
      align="end"
      className="w-[260px] p-3"
      trigger={({ toggle, ...aria }) => (
        <Tooltip content={`${usedLabel} / ${maxLabel} tokens (${pct}%)`}>
          <button
            type="button"
            data-testid="context-indicator-trigger"
            aria-label={triggerAriaLabel}
            onClick={toggle}
            {...aria}
            className={cn(
              "inline-flex h-7 items-center gap-1.5 rounded-[var(--eh-radius-sm)] px-2 transition-colors duration-150",
              "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-text)]",
              BG_TINT_CLASSES[severity],
            )}
          >
            <svg viewBox="0 0 18 18" className="h-3.5 w-3.5 shrink-0 -rotate-90" aria-hidden="true">
              <circle cx="9" cy="9" r={RING_RADIUS} fill="none" strokeWidth="2.2" className="stroke-[var(--eh-control-fill)]" />
              <circle
                cx="9"
                cy="9"
                r={RING_RADIUS}
                fill="none"
                strokeWidth="2.2"
                strokeLinecap="round"
                strokeDasharray={RING_CIRCUMFERENCE}
                strokeDashoffset={dashOffset}
                className={cn("transition-[stroke-dashoffset] duration-200 ease-out", STROKE_CLASSES[severity])}
              />
            </svg>
            <span className={cn("text-caption font-medium tabular-nums", TEXT_CLASSES[severity])}>{pct}%</span>
          </button>
        </Tooltip>
      )}
    >
      {(close) => (
        <div data-testid="context-indicator-popover" className="flex flex-col gap-2.5 text-caption">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold text-[var(--eh-text)]">Context window</span>
            <div className="flex items-center gap-1.5">
              {usage.estimated && (
                <Badge tone="neutral" variant="soft" className="px-1.5 py-0 text-micro">
                  Estimated
                </Badge>
              )}
              <Badge
                tone={severity === "danger" ? "danger" : severity === "warning" ? "warn" : "accent"}
                variant="soft"
                className="px-1.5 py-0 text-micro"
              >
                {pct}%
              </Badge>
            </div>
          </div>

          <div className="flex flex-col gap-1.5">
            <ProgressBar value={pct} tone={progressToneOf(severity)} size="sm" label={`${usedLabel} / ${maxLabel} tokens`} />
          </div>

          {hasBreakdown && (
            <div className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/60 px-2.5 py-2 text-caption">
              {usage.inputTokens != null && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[var(--eh-text-muted)]">Input</span>
                  <span className="font-medium tabular-nums text-[var(--eh-text)]">{formatTokenCount(usage.inputTokens)}</span>
                </div>
              )}
              {usage.cacheReadTokens != null && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[var(--eh-text-muted)]">Cache read</span>
                  <span className="font-medium tabular-nums text-[var(--eh-text)]">{formatTokenCount(usage.cacheReadTokens)}</span>
                </div>
              )}
              {usage.cacheWriteTokens != null && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[var(--eh-text-muted)]">Cache write</span>
                  <span className="font-medium tabular-nums text-[var(--eh-text)]">{formatTokenCount(usage.cacheWriteTokens)}</span>
                </div>
              )}
            </div>
          )}

          {(usage.model || compactedLabel) && (
            <div className="flex flex-col gap-1 text-caption text-[var(--eh-text-muted)]">
              {usage.model && (
                <div className="flex items-center justify-between gap-2">
                  <span>Model</span>
                  <span className="max-w-[165px] truncate font-medium text-[var(--eh-text)]">{usage.model}</span>
                </div>
              )}
              {compactedLabel && (
                <div className="flex items-center justify-between gap-2">
                  <span>Compacted</span>
                  <span className="font-medium tabular-nums text-[var(--eh-text)]">{compactedLabel}</span>
                </div>
              )}
            </div>
          )}

          {pct >= 80 && (
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-warn)]/30 bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption leading-snug text-[var(--eh-warn-text)]">
              Approaching context limit — earlier messages will compact automatically.
            </div>
          )}

          <div className="flex items-center justify-end border-t border-[var(--eh-border-subtle)] pt-2">
            <Button
              size="sm"
              variant="ghost"
              data-testid="context-indicator-hide"
              disabled={hiding}
              onClick={() => {
                handleHideIndicator(close).catch(() => undefined);
              }}
              className="h-7 px-2 text-caption text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            >
              Hide indicator
            </Button>
          </div>
        </div>
      )}
    </Popover>
  );
}
