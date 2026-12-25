import { useState } from "react";
import type { IncidentReportBlock, OpsReportStatus } from "@/api/types.ts";
import { Badge, Button, Icon, Input, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { formatOpsTime } from "./opsBlocks.ts";
import { formatOpsAppLabel, formatOpsNetworkState, formatOpsPlatform, formatOpsTransport, opsStatusLabel } from "./opsFormatting.ts";

export interface IncidentReportCardProps {
  block: IncidentReportBlock;
  onReportAgain?: (block: IncidentReportBlock) => void;
}

/** Structured incident card rendered inside `#ops`, with plain-language details and forward-only status actions. */
export function IncidentReportCard({ block, onReportAgain }: IncidentReportCardProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [detailsOpen, setDetailsOpen] = useState(false);
  const [nearbyOpen, setNearbyOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolutionText, setResolutionText] = useState("");
  const [busy, setBusy] = useState<OpsReportStatus | null>(null);

  const tone = block.status === "resolved" ? "success" : block.status === "investigating" ? "accent" : "warn";
  const reportedTime = formatOpsTime(block.clientReportedAt ?? block.reportedAt);
  const resolvedTime = formatOpsTime(block.resolvedAt);
  const reporterLabel = block.reportedBy?.trim() || "You";
  const statusText =
    block.status === "investigating" && block.pickedUpBy
      ? `${opsStatusLabel(block.status)} · ${block.pickedUpBy}`
      : block.status === "resolved" && resolvedTime
        ? `${opsStatusLabel(block.status)} · ${resolvedTime}`
        : opsStatusLabel(block.status);
  const headline = block.note?.trim() || `Problem with ${block.source.authorLabel}'s message`;
  const roomDisplay = block.source.roomKind === "direct" ? block.source.roomName : `#${block.source.roomName}`;
  const appDisplay = formatOpsAppLabel(block.telemetry?.appVersion, block.telemetry?.platform);
  const networkDisplay = formatOpsNetworkState(block.telemetry?.networkState);
  const transportDisplay = formatOpsTransport(block.telemetry?.transport);
  const contextCount = block.context?.length ?? 0;

  const summaryItems: Array<{ label: string; value: string }> = [{ label: "Room", value: roomDisplay }];
  if (block.runtime?.model) summaryItems.push({ label: "Model", value: block.runtime.model });
  if (block.runtime?.runId != null) summaryItems.push({ label: "Run", value: String(block.runtime.runId) });
  if (appDisplay) summaryItems.push({ label: "App", value: appDisplay });
  if (networkDisplay) summaryItems.push({ label: "Network", value: networkDisplay });

  const detailRows: Array<{ label: string; value: string }> = [
    { label: "Space", value: block.source.spaceName },
    { label: block.source.roomKind === "bounded" ? "Thread" : "Room", value: roomDisplay },
    { label: "Message", value: `#${block.source.messageId}` },
  ];
  const msgTime = formatOpsTime(block.source.messageAt);
  if (msgTime) detailRows.push({ label: "Sent", value: msgTime });
  if (block.runtime?.driver) detailRows.push({ label: "Runs on", value: block.runtime.driver });
  if (block.runtime?.sessionId) detailRows.push({ label: "Session", value: block.runtime.sessionId });
  if (block.runtime?.machine) detailRows.push({ label: "Computer", value: block.runtime.machine });
  if (block.runtime?.traceSteps != null) detailRows.push({ label: "Steps", value: `${block.runtime.traceSteps} (only the number)` });
  if (block.linked?.taskKey || block.linked?.taskTitle) {
    detailRows.push({
      label: "Task",
      value: [block.linked.taskKey, block.linked.taskTitle].filter(Boolean).join(" · "),
    });
  }
  if (block.linked?.parentRoomName) detailRows.push({ label: "Parent room", value: `#${block.linked.parentRoomName}` });
  if (block.telemetry?.appVersion) detailRows.push({ label: "Version", value: block.telemetry.appVersion });
  if (block.telemetry?.platform) detailRows.push({ label: "System", value: formatOpsPlatform(block.telemetry.platform) });
  if (networkDisplay) detailRows.push({ label: "Network", value: networkDisplay });
  if (transportDisplay) detailRows.push({ label: "Connection", value: transportDisplay });

  const transition = async (status: "investigating" | "resolved") => {
    if (!client || connectionMode === "preview" || busy) return;
    setBusy(status);
    try {
      const clean = resolutionText.trim();
      await client.updateOpsReportStatus(block.reportId, {
        status,
        ...(status === "resolved" && clean ? { resolution: Array.from(clean).slice(0, 280).join("") } : {}),
      });
      setResolving(false);
      setResolutionText("");
    } catch (err) {
      pushToast({
        title: "Could not update incident",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setBusy(null);
    }
  };

  const handleGoToMessage = async () => {
    const found = await store
      .getState()
      .jumpToMessage(block.source.roomId, block.source.messageId)
      .catch(() => false);
    if (!found) {
      pushToast({ title: "The message was deleted", tone: "info" });
    }
  };

  return (
    <div
      data-testid={`incident-report-card-${block.reportId}`}
      data-status={block.status}
      className="flex flex-col gap-2.5 overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-3.5 text-[var(--eh-text)]"
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-caption tabular-nums text-[var(--eh-text-muted)]">{`${reporterLabel} reported ${reportedTime}`.trim()}</span>
        <Badge
          tone={tone}
          variant="soft"
          dot={false}
          className="ml-auto inline-flex items-center gap-1.5"
          data-testid={`incident-status-badge-${block.reportId}`}
        >
          {block.status === "resolved" ? (
            <Icon name="check" className="h-3 w-3 shrink-0" aria-hidden="true" />
          ) : block.status === "investigating" ? (
            <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-current" />
          ) : (
            <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full border border-current" />
          )}
          <span>{statusText}</span>
        </Badge>
      </div>

      <div className="text-body font-semibold leading-snug">{headline}</div>

      {block.previousReportId != null && (
        <span className="text-micro text-[var(--eh-text-faint)]">Follow-up to #{block.previousReportId}</span>
      )}

      {block.resolution && (
        <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-success-soft)] px-3 py-1.5 text-caption text-[var(--eh-text)]">
          {block.resolution}
        </div>
      )}

      <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 px-3 py-2">
        {nearbyOpen && contextCount > 0 && (
          <div
            data-testid={`incident-nearby-list-${block.reportId}`}
            className="mb-1 flex flex-col gap-1 text-micro text-[var(--eh-text-muted)]"
          >
            {block.context!.map((c) => (
              <div key={c.messageId}>
                <span className="font-semibold text-[var(--eh-text)]">{c.authorLabel}</span> {c.excerpt}
              </div>
            ))}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
          <span className="font-semibold">{block.source.authorLabel}</span>
          {msgTime && <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{msgTime}</span>}
          {block.source.authorIsGuest && (
            <Badge tone="neutral" variant="soft">
              Guest
            </Badge>
          )}
        </div>
        <div className="whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text)]">{block.source.excerpt}</div>
      </div>

      {!detailsOpen ? (
        <dl className="grid grid-cols-2 gap-1.5 sm:grid-cols-3">
          {summaryItems.map((item) => (
            <div key={item.label} className="rounded-[var(--eh-radius-sm)] bg-[var(--eh-surface-raised)]/70 px-2.5 py-1.5">
              <dt className="text-micro text-[var(--eh-text-faint)]">{item.label}</dt>
              <dd className="truncate text-caption font-medium text-[var(--eh-text)]">{item.value}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <dl className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
          {detailRows.map((row) => (
            <div key={row.label} className="flex items-baseline gap-2">
              <dt className="w-24 shrink-0 text-[var(--eh-text-faint)]">{row.label}</dt>
              <dd className="min-w-0 break-all text-[var(--eh-text)]">{row.value}</dd>
            </div>
          ))}
        </dl>
      )}

      <div className="flex flex-wrap items-center gap-4">
        <button
          type="button"
          data-testid={`incident-details-toggle-${block.reportId}`}
          aria-expanded={detailsOpen}
          onClick={() => setDetailsOpen((v) => !v)}
          className="inline-flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
        >
          <Icon name={detailsOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" aria-hidden="true" />
          <span>All details</span>
        </button>
        {contextCount > 0 && (
          <button
            type="button"
            data-testid={`incident-nearby-toggle-${block.reportId}`}
            aria-expanded={nearbyOpen}
            onClick={() => setNearbyOpen((v) => !v)}
            className="inline-flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
          >
            <Icon name={nearbyOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{`${contextCount} nearby ${contextCount === 1 ? "message" : "messages"}`}</span>
          </button>
        )}
      </div>

      <div className={cn("flex flex-wrap items-center gap-2 border-t border-[var(--eh-border-subtle)] pt-2")}>
        {!resolving ? (
          <>
            <button
              type="button"
              data-testid={`incident-jump-source-${block.reportId}`}
              onClick={() => {
                handleGoToMessage().catch(() => undefined);
              }}
              className="inline-flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            >
              <span>Go to message</span>
              <Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />
            </button>
            <div className="ml-auto flex items-center gap-1.5">
              {block.status !== "resolved" && client && connectionMode !== "preview" && (
                <>
                  {block.status === "open" && (
                    <Button
                      size="sm"
                      variant="secondary"
                      loading={busy === "investigating"}
                      disabled={busy !== null}
                      data-testid={`incident-investigate-${block.reportId}`}
                      onClick={() => {
                        transition("investigating").catch(() => undefined);
                      }}
                    >
                      Pick up
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={busy !== null}
                    data-testid={`incident-resolve-open-${block.reportId}`}
                    onClick={() => setResolving(true)}
                  >
                    Resolve
                  </Button>
                </>
              )}
              {block.status === "resolved" && onReportAgain && (
                <Button
                  size="sm"
                  variant="secondary"
                  data-testid={`incident-report-again-${block.reportId}`}
                  onClick={() => onReportAgain(block)}
                >
                  Report again
                </Button>
              )}
            </div>
          </>
        ) : (
          <div className="flex w-full flex-col gap-1.5">
            <span className="text-micro text-[var(--eh-text-faint)]">This line shows on the card</span>
            <div className="flex w-full items-center gap-1.5">
              <Input
                value={resolutionText}
                maxLength={280}
                aria-label="What changed? (optional)"
                placeholder="What changed? (optional)"
                onChange={(e) => setResolutionText(Array.from(e.target.value).slice(0, 280).join(""))}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    transition("resolved").catch(() => undefined);
                  }
                }}
              />
              <Button size="sm" variant="ghost" disabled={busy !== null} onClick={() => setResolving(false)}>
                Cancel
              </Button>
              <Button
                size="sm"
                variant="primary"
                loading={busy === "resolved"}
                disabled={busy !== null}
                data-testid={`incident-resolve-confirm-${block.reportId}`}
                onClick={() => {
                  transition("resolved").catch(() => undefined);
                }}
              >
                Mark as resolved
              </Button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
