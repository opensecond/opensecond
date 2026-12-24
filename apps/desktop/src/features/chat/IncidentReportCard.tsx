import { useState } from "react";
import type { IncidentReportBlock, OpsReportStatus } from "@/api/types.ts";
import { Badge, Button, Icon, Input, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { formatOpsTime, opsStatusLabel } from "./opsBlocks.ts";

export interface IncidentReportCardProps {
  block: IncidentReportBlock;
}

/** Structured incident card rendered inside `#ops`, with forward-only status actions and source jump. */
export function IncidentReportCard({ block }: IncidentReportCardProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [detailsOpen, setDetailsOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolutionText, setResolutionText] = useState("");
  const [busy, setBusy] = useState<OpsReportStatus | null>(null);

  const tone = block.status === "resolved" ? "success" : block.status === "investigating" ? "accent" : "warn";
  const serverTime = formatOpsTime(block.reportedAt);
  const clientTime = block.clientReportedAt && block.clientReportedAt !== block.reportedAt ? formatOpsTime(block.clientReportedAt) : "";
  const hasForensics = Boolean(
    block.runtime.runId != null ||
    block.runtime.sessionId ||
    block.runtime.model ||
    block.runtime.driver ||
    block.runtime.machine ||
    block.runtime.traceSteps != null ||
    block.linked ||
    block.telemetry ||
    (block.context && block.context.length > 0),
  );

  const transition = async (status: "investigating" | "resolved") => {
    if (!client || connectionMode === "preview" || busy) return;
    setBusy(status);
    try {
      const clean = resolutionText.trim();
      await client.updateOpsReportStatus(block.reportId, {
        status,
        ...(status === "resolved" && clean ? { resolution: clean.slice(0, 280) } : {}),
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

  return (
    <div
      data-testid={`incident-report-card-${block.reportId}`}
      data-status={block.status}
      className="flex flex-col gap-2.5 overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-3.5 text-[var(--eh-text)]"
    >
      <div className="flex flex-wrap items-center gap-2">
        <Badge tone={tone} variant="soft" data-testid={`incident-status-badge-${block.reportId}`}>
          {opsStatusLabel(block.status)}
        </Badge>
        <span className="text-list font-semibold">Incident #{block.reportId}</span>
        {block.previousReportId != null && (
          <span className="text-micro text-[var(--eh-text-faint)]">Follow-up to #{block.previousReportId}</span>
        )}
        <span className="ml-auto text-micro tabular-nums text-[var(--eh-text-faint)]">
          {serverTime}
          {clientTime && clientTime !== serverTime ? ` · Captured ${clientTime}` : ""}
        </span>
      </div>

      {block.note && <div className="text-body leading-snug">{block.note}</div>}

      <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 px-3 py-2">
        <div className="flex flex-wrap items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
          <span className="font-medium text-[var(--eh-text-muted)]">
            {block.source.spaceName} / #{block.source.roomName}
          </span>
          <span>·</span>
          <span>{block.source.authorLabel}</span>
          {block.source.authorIsGuest && <span>(guest)</span>}
          <button
            type="button"
            data-testid={`incident-jump-source-${block.reportId}`}
            onClick={() => {
              store
                .getState()
                .jumpToMessage(block.source.roomId, block.source.messageId)
                .catch(() => undefined);
            }}
            className="ml-auto inline-flex items-center gap-1 font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
          >
            <span>Jump</span>
            <Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />
          </button>
        </div>
        <div className="whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text)]">{block.source.excerpt}</div>
      </div>

      {block.resolution && (
        <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-success-soft)] px-3 py-1.5 text-caption text-[var(--eh-text)]">
          <span className="font-semibold">Resolution:</span> {block.resolution}
        </div>
      )}

      {hasForensics && (
        <div>
          <button
            type="button"
            data-testid={`incident-forensics-toggle-${block.reportId}`}
            aria-expanded={detailsOpen}
            onClick={() => setDetailsOpen((v) => !v)}
            className="inline-flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
          >
            <Icon name={detailsOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" aria-hidden="true" />
            <span>
              Forensics
              {block.context?.length ? ` · ${block.context.length} nearby` : ""}
            </span>
          </button>
          {detailsOpen && (
            <div className="mt-2 flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
              <div className="flex flex-wrap gap-x-3 gap-y-1 font-mono text-micro">
                {block.runtime.runId != null && <span>run:{block.runtime.runId}</span>}
                {block.runtime.sessionId && <span>session:{block.runtime.sessionId}</span>}
                {block.runtime.model && <span>model:{block.runtime.model}</span>}
                {block.runtime.driver && <span>driver:{block.runtime.driver}</span>}
                {block.runtime.machine && <span>machine:{block.runtime.machine}</span>}
                {block.runtime.traceSteps != null && <span>steps:{block.runtime.traceSteps}</span>}
              </div>
              {block.linked && (
                <div>
                  Linked: {block.linked.taskKey ?? ""} {block.linked.taskTitle ?? ""}
                  {block.linked.parentRoomName ? ` (#${block.linked.parentRoomName})` : ""}
                </div>
              )}
              {block.telemetry && (
                <div className="text-micro text-[var(--eh-text-faint)]">
                  Client:{" "}
                  {[block.telemetry.platform, block.telemetry.appVersion, block.telemetry.networkState, block.telemetry.transport]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
              )}
              {block.context && block.context.length > 0 && (
                <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-1.5">
                  <span className="text-micro font-medium text-[var(--eh-text-faint)]">Nearby messages</span>
                  {block.context.map((c) => (
                    <div key={c.messageId} className="text-micro">
                      <span className="font-semibold text-[var(--eh-text)]">{c.authorLabel}:</span> {c.excerpt}
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {block.status !== "resolved" && client && connectionMode !== "preview" && (
        <div className={cn("flex flex-wrap items-center gap-2 border-t border-[var(--eh-border-subtle)] pt-2")}>
          {block.pickedUpBy && <span className="text-micro text-[var(--eh-text-faint)]">Picked up by {block.pickedUpBy}</span>}
          {!resolving ? (
            <div className="ml-auto flex items-center gap-1.5">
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
                  Investigating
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
            </div>
          ) : (
            <div className="flex w-full items-center gap-1.5">
              <Input
                value={resolutionText}
                maxLength={280}
                placeholder="One-line resolution (optional)"
                onChange={(e) => setResolutionText(e.target.value)}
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
                Confirm
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
