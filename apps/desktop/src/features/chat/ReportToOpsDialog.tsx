import { useCallback, useEffect, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { ChatMsg, OpsClientTelemetry, OpsReportPreviewResponse } from "@/api/types.ts";
import { Badge, Button, Checkbox, Dialog, Icon, Input, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { opsStatusLabel } from "./opsBlocks.ts";
import { collectDesktopOpsTelemetry, createClientReportId } from "./opsTelemetry.ts";

export interface ReportToOpsDialogProps {
  message: ChatMsg | null;
  onClose: () => void;
}

/** Lazy-loaded confirmation sheet displaying the exact redacted payload and opt-in nearby context before reporting to `#ops`. */
export function ReportToOpsDialog({ message, onClose }: ReportToOpsDialogProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [preview, setPreview] = useState<OpsReportPreviewResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [note, setNote] = useState("");
  const [includeContext, setIncludeContext] = useState(false);
  const [contextExpanded, setContextExpanded] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [clientReportId, setClientReportId] = useState("");
  const [clientReportedAt, setClientReportedAt] = useState("");
  const [telemetry, setTelemetry] = useState<OpsClientTelemetry | null>(null);

  const loadPreview = useCallback(
    async (msgId: number) => {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setPreview(null);
        setLoading(false);
        return;
      }
      setLoading(true);
      try {
        const next = await client.opsReportPreview(msgId);
        setPreview(next);
      } catch (err) {
        setPreview(null);
        setError(err instanceof Error ? err.message : "Could not load redacted preview; you can still retry.");
      } finally {
        setLoading(false);
      }
    },
    [connectionMode, store],
  );

  useEffect(() => {
    if (!message) return;
    setPreview(null);
    setNote("");
    setIncludeContext(false);
    setContextExpanded(false);
    setSubmitting(false);
    setError(null);
    setClientReportId(createClientReportId());
    setClientReportedAt(new Date().toISOString());
    const version =
      typeof window !== "undefined"
        ? (window as { opensecond?: { platform?: { appVersion?: string } } }).opensecond?.platform?.appVersion
        : undefined;
    setTelemetry(collectDesktopOpsTelemetry(store.getState().connectionMode, version));
    loadPreview(message.id).catch(() => undefined);
  }, [loadPreview, message, store]);

  const existing = preview?.existingReport ?? null;
  const isActiveExisting = existing !== null && existing.status !== "resolved";
  const isResolvedExisting = existing !== null && existing.status === "resolved";

  const openExisting = () => {
    if (!existing) return;
    onClose();
    store
      .getState()
      .jumpToMessage(existing.targetRoomId, existing.reportMessageId)
      .catch(() => undefined);
  };

  const handleSubmit = async (previousReportId?: number) => {
    if (!message || submitting) return;
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setError("Connect to a server to send incident reports.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const cleanNote = note.trim();
      const res = await client.reportMessageToOps({
        messageId: message.id,
        ...(cleanNote ? { note: cleanNote } : {}),
        includeContext,
        ...(preview?.previewDigest ? { previewDigest: preview.previewDigest } : {}),
        clientReportId,
        clientReportedAt,
        ...(previousReportId != null ? { previousReportId } : {}),
        ...(telemetry ? { telemetry } : {}),
      });
      pushToast({
        title: res.alreadyReported ? `Already reported to #${res.targetRoomName}` : `Reported to #${res.targetRoomName}`,
        description: `Incident #${res.reportId}`,
        tone: "success",
      });
      onClose();
    } catch (err) {
      if (apiErrorCode(err) === "preview_mismatch") {
        setError("This message or its nearby context changed since preview. Review the refreshed preview before sending.");
        await loadPreview(message.id);
      } else {
        setError(err instanceof Error ? err.message : "Could not send report to Ops.");
      }
    } finally {
      setSubmitting(false);
    }
  };

  const targetLabel = preview ? `#${preview.targetRoomName}` : "#ops";
  const excerpt = preview?.source.excerpt ?? message?.text ?? "";
  const contextItems = preview?.context ?? [];

  return (
    <Dialog
      open={Boolean(message)}
      onOpenChange={(open) => {
        if (!open && !submitting) onClose();
      }}
      title={
        <span className="inline-flex items-center gap-2">
          <Icon name="alert-circle" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
          <span>Report to {targetLabel}</span>
        </span>
      }
      description="Sends the redacted preview below with turn forensics so Ops can diagnose without screenshots."
      footer={
        <>
          <Button variant="ghost" disabled={submitting} onClick={onClose}>
            Cancel
          </Button>
          {existing && (
            <Button variant="secondary" disabled={submitting} data-testid="ops-open-existing" onClick={openExisting}>
              Open in {targetLabel}
            </Button>
          )}
          {isResolvedExisting ? (
            <Button
              variant="primary"
              loading={submitting}
              data-testid="ops-report-again"
              onClick={() => {
                handleSubmit(existing.reportId).catch(() => undefined);
              }}
            >
              Report again
            </Button>
          ) : !isActiveExisting ? (
            <Button
              variant="primary"
              loading={submitting}
              disabled={loading}
              data-testid="ops-report-submit"
              onClick={() => {
                handleSubmit().catch(() => undefined);
              }}
            >
              Send report
            </Button>
          ) : null}
        </>
      }
    >
      <div className="flex flex-col gap-3" data-testid="report-to-ops-dialog">
        {existing && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3 py-2 text-caption">
            <Badge
              tone={existing.status === "resolved" ? "success" : existing.status === "investigating" ? "accent" : "warn"}
              variant="soft"
            >
              {opsStatusLabel(existing.status)}
            </Badge>
            <span className="text-[var(--eh-text-muted)]">
              Incident #{existing.reportId} already tracks this message
              {existing.resolution ? ` — ${existing.resolution}` : ""}.
            </span>
          </div>
        )}

        <div className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/50 px-3 py-2">
          <div className="text-micro font-medium text-[var(--eh-text-faint)]">
            {loading
              ? "Loading redacted preview…"
              : preview
                ? `${preview.source.spaceName} / #${preview.source.roomName} · ${preview.source.authorLabel}`
                : "Offline preview (server redacts on send)"}
          </div>
          <div
            data-testid="ops-preview-excerpt"
            className="max-h-36 overflow-y-auto whitespace-pre-wrap text-caption text-[var(--eh-text)]"
          >
            {excerpt}
          </div>
        </div>

        {!isActiveExisting && (
          <>
            <Input
              label="What went wrong? (optional)"
              maxLength={1000}
              value={note}
              onChange={(e) => setNote(e.target.value)}
              placeholder="One-line note for Ops"
            />

            {contextItems.length > 0 && (
              <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <Checkbox
                    data-testid="ops-include-context"
                    checked={includeContext}
                    onCheckedChange={setIncludeContext}
                    label={`Include nearby messages (${contextItems.length})`}
                  />
                  <button
                    type="button"
                    data-testid="ops-context-preview-toggle"
                    onClick={() => setContextExpanded((v) => !v)}
                    className="text-micro font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                  >
                    {contextExpanded ? "Hide" : "View"}
                  </button>
                </div>
                {contextExpanded && (
                  <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-1.5 text-micro text-[var(--eh-text-muted)]">
                    {contextItems.map((c) => (
                      <div key={c.messageId}>
                        <span className="font-semibold text-[var(--eh-text)]">{c.authorLabel}:</span> {c.excerpt}
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            {preview && (
              <div className="text-micro text-[var(--eh-text-faint)]">
                Attaches:{" "}
                {[
                  preview.runtime.model && `model ${preview.runtime.model}`,
                  preview.runtime.driver && `driver ${preview.runtime.driver}`,
                  preview.runtime.runId != null && `run ${preview.runtime.runId}`,
                  telemetry?.networkState && `network ${telemetry.networkState}`,
                ]
                  .filter(Boolean)
                  .join(" · ") || "message link and client telemetry"}
              </div>
            )}
          </>
        )}

        {error && (
          <div
            data-testid="ops-report-error"
            className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {error}
          </div>
        )}
      </div>
    </Dialog>
  );
}
