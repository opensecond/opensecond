import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  OPS_REPORT_DIGEST_VERSION,
  OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestAuthorKindFromSource,
} from "@opensecond/connect/ops-digest";
import { ApiError, apiErrorCode } from "@/api/client.ts";
import type { ChatMsg, OpsClientTelemetry, OpsPreviewMismatchPayload, OpsReportPreviewResponse } from "@/api/types.ts";
import { Badge, Button, Checkbox, Dialog, Icon, Textarea, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { buildOpsDetailChips, opsMismatchBanner, opsStatusLabel } from "./opsFormatting.ts";
import type { DesktopOpsOutboxEntry, DesktopOpsReportPayload, DesktopOpsReviewReason } from "./opsOutbox.ts";
import { collectDesktopOpsTelemetry, createClientReportId } from "./opsTelemetry.ts";

export interface ReportToOpsDialogProps {
  message: ChatMsg | null;
  roomId?: number;
  roomName?: string;
  spaceName?: string;
  localEntry?: DesktopOpsOutboxEntry | null;
  previousReportId?: number | null;
  onClose: () => void;
}

function truncateTarget(name: string, max = 26): string {
  const scalars = Array.from(name);
  if (scalars.length <= max) return name;
  return `${scalars
    .slice(0, max - 1)
    .join("")
    .trimEnd()}…`;
}

function extractMismatch(err: unknown): OpsPreviewMismatchPayload | null {
  if (!(err instanceof ApiError) || !err.body || typeof err.body !== "object") return null;
  const mismatch = (err.body as { mismatch?: unknown }).mismatch;
  if (!mismatch || typeof mismatch !== "object") return null;
  return mismatch as OpsPreviewMismatchPayload;
}

/** Lazy-loaded confirmation dialog showing the exact content sent to `#ops`, expandable detail chips, offline queue, and 409 review UX. */
export function ReportToOpsDialog({ message, roomId, roomName, spaceName, localEntry, previousReportId, onClose }: ReportToOpsDialogProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const isOffline = connectionMode === "no_internet" || connectionMode === "offline";
  const serverUnreachable = connectionMode === "offline";

  const [preview, setPreview] = useState<OpsReportPreviewResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [note, setNote] = useState("");
  const [includeContext, setIncludeContext] = useState(false);
  const [expandedChipId, setExpandedChipId] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [mismatchReason, setMismatchReason] = useState<DesktopOpsReviewReason | null>(null);
  const [isDeleted, setIsDeleted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [clientReportId, setClientReportId] = useState("");
  const [clientReportedAt, setClientReportedAt] = useState("");
  const [telemetry, setTelemetry] = useState<OpsClientTelemetry | null>(null);
  const sendBtnRef = useRef<HTMLButtonElement | null>(null);
  const prevOfflineRef = useRef(isOffline);

  const loadPreview = useCallback(
    async (msgId: number) => {
      const client = store.getState().getClient();
      const mode = store.getState().connectionMode;
      if (!client || mode === "preview" || mode === "no_internet" || mode === "offline") {
        setPreview(null);
        setLoading(false);
        return;
      }
      setLoading(true);
      setError(null);
      try {
        const next = await client.opsReportPreview(msgId);
        setPreview(next);
        setIsDeleted(false);
      } catch (err) {
        setPreview(null);
        if (err instanceof ApiError && err.status === 404) {
          setIsDeleted(true);
          setMismatchReason("message_deleted");
        } else {
          setError(err instanceof Error ? err.message : "Could not load report details. Try again.");
        }
      } finally {
        setLoading(false);
      }
    },
    [store],
  );

  useEffect(() => {
    if (!message) return;
    const reviewPreview =
      localEntry?.payload.reviewPayload && typeof localEntry.payload.reviewPayload === "object"
        ? ((localEntry.payload.reviewPayload as { preview?: OpsReportPreviewResponse }).preview ?? null)
        : null;
    setPreview(reviewPreview);
    setNote(clipUnicodeChars(localEntry?.payload.note ?? "", OPS_REPORT_NOTE_MAX_CHARS));
    const offlineNow = store.getState().connectionMode === "no_internet" || store.getState().connectionMode === "offline";
    setIncludeContext(!offlineNow ? Boolean(localEntry?.payload.includeContext) : false);
    setExpandedChipId(null);
    setSubmitting(false);
    setMismatchReason(localEntry?.payload.reviewReason ?? null);
    setIsDeleted(localEntry?.payload.reviewReason === "message_deleted");
    setError(null);
    setClientReportId(localEntry?.payload.clientReportId ?? createClientReportId());
    setClientReportedAt(localEntry?.payload.clientReportedAt ?? new Date().toISOString());
    const version =
      typeof window !== "undefined"
        ? (window as { opensecond?: { platform?: { appVersion?: string } } }).opensecond?.platform?.appVersion
        : undefined;
    setTelemetry(localEntry?.payload.telemetry ?? collectDesktopOpsTelemetry(store.getState().connectionMode, version));
    prevOfflineRef.current = offlineNow;
    if (!offlineNow && localEntry?.payload.reviewReason !== "message_deleted" && !reviewPreview) {
      loadPreview(message.id).catch(() => undefined);
    } else {
      setLoading(false);
    }
  }, [loadPreview, localEntry, message, store]);

  useEffect(() => {
    if (!message) return;
    const wasOffline = prevOfflineRef.current;
    prevOfflineRef.current = isOffline;
    const version =
      typeof window !== "undefined"
        ? (window as { opensecond?: { platform?: { appVersion?: string } } }).opensecond?.platform?.appVersion
        : undefined;
    setTelemetry(collectDesktopOpsTelemetry(connectionMode, version));
    if (isOffline) {
      setIncludeContext(false);
    } else if (wasOffline && !isDeleted) {
      loadPreview(message.id).catch(() => undefined);
    }
  }, [connectionMode, isDeleted, isOffline, loadPreview, message]);

  const existing = preview?.existingReport ?? null;
  const resolvedPreviousId =
    previousReportId ?? localEntry?.payload.previousReportId ?? (existing?.status === "resolved" ? existing.reportId : undefined);
  const isActiveExisting = existing !== null && existing.status !== "resolved" && !localEntry;
  const targetRoomName = preview?.targetRoomName ?? localEntry?.payload.targetRoomName ?? "ops";
  const targetLabel = `#${targetRoomName}`;
  const sendCtaLabel = `Send to #${truncateTarget(targetRoomName)}`;
  const contextItems = !isOffline ? (preview?.context ?? []) : [];
  const authorKind = preview ? opsDigestAuthorKindFromSource(preview.source.authorKind) : message?.mine ? "human" : "agent";
  const excerpt = preview?.source.excerpt ?? message?.text ?? "";
  const messageChanged = mismatchReason === "message_changed" || mismatchReason === "message_redacted";
  const detailsChanged = mismatchReason === "details_changed" || mismatchReason === "version_mismatch";
  const noteChars = Array.from(note).length;

  const chips = useMemo(
    () =>
      buildOpsDetailChips({
        source: preview?.source ?? null,
        roomName,
        spaceName,
        messageId: message?.id ?? null,
        messageAt: message?.at ?? null,
        runtime: isOffline ? null : (preview?.runtime ?? null),
        linked: isOffline ? null : (preview?.linked ?? null),
        telemetry,
      }),
    [isOffline, message?.at, message?.id, preview, roomName, spaceName, telemetry],
  );
  const expandedChip = chips.find((c) => c.id === expandedChipId) ?? null;

  const openExisting = () => {
    if (!existing) return;
    onClose();
    store
      .getState()
      .jumpToMessage(existing.targetRoomId, existing.reportMessageId)
      .then((found) => {
        if (!found) pushToast({ title: "The message was deleted", tone: "info" });
      })
      .catch(() => undefined);
  };

  const handleDiscard = () => {
    if (message && localEntry) {
      store.getState().discardOpsReport(message.id);
    }
    onClose();
  };

  const handleSubmit = async (overridePrevId?: number) => {
    if (!message || submitting || isDeleted) return;
    const client = store.getState().getClient();
    const cleanNote = clipUnicodeChars(note.trim(), OPS_REPORT_NOTE_MAX_CHARS);
    const effectiveIncludeContext = !isOffline && includeContext && contextItems.length > 0;
    const digestCtx = effectiveIncludeContext ? contextItems.map((c) => ({ id: c.messageId, text: c.excerpt })) : [];
    const previewDigest = computeOpsReportDigest({
      listVersion: preview?.digestVersion ?? OPS_REPORT_DIGEST_VERSION,
      authorKind,
      messageId: message.id,
      messageExcerpt: excerpt,
      note: cleanNote || null,
      includeContext: effectiveIncludeContext,
      context: digestCtx,
    });
    const excerptDigest = computeOpsExcerptDigest(excerpt);
    const effectivePrevId = overridePrevId ?? resolvedPreviousId;
    const resolvedRoomId = roomId ?? localEntry?.payload.roomId ?? store.getState().activeRoom ?? 1;
    const reporterName = store.getState().ownerName ?? undefined;

    if (isOffline) {
      const payload: DesktopOpsReportPayload = {
        roomId: resolvedRoomId,
        messageId: message.id,
        targetRoomName,
        ...(cleanNote ? { note: cleanNote } : {}),
        includeContext: false,
        digestVersion: OPS_REPORT_DIGEST_VERSION,
        previewDigest,
        excerptDigest,
        clientReportId,
        clientReportedAt,
        ...(effectivePrevId != null ? { previousReportId: effectivePrevId } : {}),
        ...(reporterName ? { reporterName } : {}),
        ...(telemetry ? { telemetry } : {}),
      };
      if (localEntry) store.getState().updateAndResendOpsReport(message.id, payload);
      else store.getState().enqueueOpsReport(payload);
      onClose();
      return;
    }

    if (!client || connectionMode === "preview") {
      setError("Connect to a server to send incident reports.");
      return;
    }
    if (!preview) {
      setError("Load the report details first, then try again.");
      return;
    }

    setSubmitting(true);
    setError(null);
    setMismatchReason(null);
    try {
      const res = await client.reportMessageToOps({
        messageId: message.id,
        ...(cleanNote ? { note: cleanNote } : {}),
        includeContext: effectiveIncludeContext,
        digestVersion: preview.digestVersion ?? OPS_REPORT_DIGEST_VERSION,
        previewDigest,
        excerptDigest,
        clientReportId,
        clientReportedAt,
        ...(effectivePrevId != null ? { previousReportId: effectivePrevId } : {}),
        ...(reporterName ? { reporterName } : {}),
        ...(telemetry ? { telemetry } : {}),
      });
      if (localEntry) {
        store.getState().discardOpsReport(message.id);
      }
      if (res.alreadyReported) {
        pushToast({
          title: "Already reported",
          description: `Opened in #${res.targetRoomName}`,
          tone: "info",
        });
        onClose();
        store
          .getState()
          .jumpToMessage(res.targetRoomId, res.reportMessageId)
          .catch(() => undefined);
        return;
      }
      pushToast({
        title: `Reported to #${res.targetRoomName}`,
        tone: "success",
      });
      onClose();
    } catch (err) {
      const code = apiErrorCode(err);
      if (err instanceof ApiError && err.status === 409 && (code === "preview_mismatch" || code === "version_mismatch")) {
        const mismatch = extractMismatch(err);
        const reason: DesktopOpsReviewReason = mismatch?.reason ?? (code === "version_mismatch" ? "version_mismatch" : "message_changed");
        if (mismatch?.preview) setPreview(mismatch.preview);
        else await loadPreview(message.id);
        if (reason === "note_redacted" && mismatch && "note" in mismatch) {
          setNote(clipUnicodeChars(mismatch.note ?? "", OPS_REPORT_NOTE_MAX_CHARS));
        }
        setMismatchReason(reason);
      } else if (err instanceof ApiError && err.status === 404) {
        setIsDeleted(true);
        setMismatchReason("message_deleted");
      } else {
        setError(err instanceof Error ? err.message : "Could not send report to Ops.");
      }
    } finally {
      setSubmitting(false);
    }
  };

  useEffect(() => {
    if (!message || !mismatchReason || submitting || loading || isDeleted) return;
    const btn = sendBtnRef.current;
    if (btn && !btn.disabled) btn.focus();
  }, [isDeleted, loading, message, mismatchReason, submitting]);

  const addedWhenSendsCopy =
    authorKind === "agent"
      ? "Added when it sends: model, what it runs on, run, session, computer, number of steps and linked task. Keys and passwords are hidden."
      : "Added when it sends: message details, app and network. Keys and passwords are hidden.";

  const offlineHintCopy = serverUnreachable
    ? "Can't reach your server. It sends when it's back."
    : "You're offline. It sends when you're back.";

  const sendDisabled = loading || (!isOffline && (!preview || connectionMode === "preview"));

  return (
    <Dialog
      open={Boolean(message)}
      onOpenChange={(open) => {
        if (!open && !submitting) onClose();
      }}
      title={
        <span className="inline-flex items-center gap-2">
          <Icon name="bug" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
          <span className="truncate">Report to {targetLabel}</span>
        </span>
      }
      description={`${targetLabel} gets your name and only this`}
      footer={
        <>
          {isDeleted ? (
            <Button variant="danger" data-testid="ops-discard-report" onClick={handleDiscard}>
              Discard report
            </Button>
          ) : (
            <>
              <Button variant="ghost" disabled={submitting} onClick={onClose}>
                Cancel
              </Button>
              {localEntry && (
                <Button variant="ghost" disabled={submitting} data-testid="ops-discard-report" onClick={handleDiscard}>
                  Discard report
                </Button>
              )}
              {isActiveExisting ? (
                <Button variant="secondary" disabled={submitting} data-testid="ops-open-existing" onClick={openExisting}>
                  Open in {targetLabel}
                </Button>
              ) : (
                <>
                  {!isOffline && !loading && !preview && connectionMode !== "preview" && message && (
                    <Button
                      variant="secondary"
                      data-testid="ops-retry-preview"
                      onClick={() => {
                        loadPreview(message.id).catch(() => undefined);
                      }}
                    >
                      Try again
                    </Button>
                  )}
                  <Button
                    ref={sendBtnRef}
                    variant="primary"
                    loading={submitting}
                    disabled={sendDisabled}
                    data-testid="ops-report-submit"
                    onClick={() => {
                      handleSubmit().catch(() => undefined);
                    }}
                  >
                    <span className="truncate">{submitting ? "Sending…" : sendCtaLabel}</span>
                  </Button>
                </>
              )}
            </>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-3" data-testid="report-to-ops-dialog">
        {mismatchReason && (
          <div
            role="alert"
            data-testid="ops-mismatch-banner"
            className={cn(
              "rounded-[var(--eh-radius-md)] border px-3 py-2 text-caption font-medium",
              isDeleted
                ? "border-[var(--eh-danger)]/50 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]"
                : "border-[var(--eh-warn)]/50 bg-[var(--eh-warn-soft,var(--eh-surface-raised))] text-[var(--eh-text)]",
            )}
          >
            {opsMismatchBanner(mismatchReason)}
          </div>
        )}

        {isOffline && !isDeleted && (
          <div data-testid="ops-offline-hint" className="text-caption text-[var(--eh-text-muted)]">
            {offlineHintCopy}
          </div>
        )}

        {existing && !isDeleted && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3 py-2 text-caption">
            <Badge
              tone={existing.status === "resolved" ? "success" : existing.status === "investigating" ? "accent" : "warn"}
              variant="soft"
            >
              {opsStatusLabel(existing.status)}
            </Badge>
            <span className="text-[var(--eh-text-muted)]">
              {existing.status === "resolved"
                ? `Previous report resolved${existing.resolution ? ` — ${existing.resolution}` : ""}.`
                : `Already reported in ${targetLabel}${existing.resolution ? ` — ${existing.resolution}` : ""}.`}
            </span>
          </div>
        )}

        {!isDeleted && (
          <>
            {!isOffline && includeContext && contextItems.length > 0 && (
              <div
                data-testid="ops-inline-context"
                className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-micro text-[var(--eh-text-muted)]"
              >
                <span className="font-semibold text-[var(--eh-text-faint)]">Nearby messages ({contextItems.length})</span>
                {contextItems.map((c) => (
                  <div key={c.messageId}>
                    <span className="font-semibold text-[var(--eh-text)]">{c.authorLabel}:</span> {c.excerpt}
                  </div>
                ))}
              </div>
            )}

            <div
              className={cn(
                "flex flex-col gap-1 rounded-[var(--eh-radius-md)] border bg-[var(--eh-surface-raised)]/50 px-3 py-2",
                messageChanged ? "border-[var(--eh-warn)]/60" : "border-[var(--eh-border-subtle)]",
              )}
            >
              <div className="flex items-center gap-2 text-micro font-medium text-[var(--eh-text-faint)]">
                <span className="min-w-0 flex-1 truncate">
                  {loading
                    ? "Loading message…"
                    : preview
                      ? `${preview.source.spaceName} / #${preview.source.roomName} · ${preview.source.authorLabel}`
                      : roomName
                        ? `#${roomName}`
                        : "Message"}
                </span>
                {messageChanged && (
                  <Badge tone="warn" variant="soft" data-testid="ops-message-changed-badge">
                    Changed
                  </Badge>
                )}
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
                <div className="flex flex-col gap-1">
                  <div className="flex items-center justify-between text-micro text-[var(--eh-text-muted)]">
                    <label htmlFor="ops-note-input">Add a note (optional)</label>
                    <span className="tabular-nums text-[var(--eh-text-faint)]">
                      {noteChars}/{OPS_REPORT_NOTE_MAX_CHARS}
                    </span>
                  </div>
                  <Textarea
                    id="ops-note-input"
                    data-testid="ops-note-input"
                    rows={2}
                    value={note}
                    placeholder="What went wrong?"
                    onChange={(e) => setNote(clipUnicodeChars(e.target.value, OPS_REPORT_NOTE_MAX_CHARS))}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !e.shiftKey) {
                        e.preventDefault();
                        if (!sendDisabled && !submitting) {
                          handleSubmit().catch(() => undefined);
                        }
                      }
                    }}
                  />
                </div>

                {!isOffline && contextItems.length > 0 && (
                  <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2">
                    <Checkbox
                      data-testid="ops-include-context"
                      checked={includeContext}
                      onCheckedChange={setIncludeContext}
                      label={`Include nearby messages (${contextItems.length})`}
                    />
                  </div>
                )}

                <div className="flex flex-col gap-2">
                  <div className="flex flex-wrap gap-1.5">
                    {chips.map((chip) => {
                      const expanded = expandedChipId === chip.id;
                      const showDot = detailsChanged && (chip.id === "model" || chip.id === "run" || chip.id === "task");
                      return (
                        <button
                          key={chip.id}
                          type="button"
                          data-testid={`ops-detail-chip-${chip.id}`}
                          aria-expanded={expanded}
                          onClick={() => setExpandedChipId((cur) => (cur === chip.id ? null : chip.id))}
                          className={cn(
                            "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-micro font-medium transition-colors",
                            expanded
                              ? "border-[var(--eh-accent)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
                              : "border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 text-[var(--eh-text-muted)] hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
                          )}
                        >
                          {showDot && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />}
                          <span>{chip.label}</span>
                        </button>
                      );
                    })}
                  </div>
                  {expandedChip && (
                    <dl
                      data-testid={`ops-detail-panel-${expandedChip.id}`}
                      className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]"
                    >
                      {expandedChip.rows.map((row) => (
                        <div key={row.label} className="flex items-baseline gap-2">
                          <dt className="w-24 shrink-0 text-[var(--eh-text-faint)]">{row.label}</dt>
                          <dd className="min-w-0 break-all text-[var(--eh-text)]">{row.value}</dd>
                        </div>
                      ))}
                    </dl>
                  )}
                  {isOffline && <div className="text-micro text-[var(--eh-text-faint)]">{addedWhenSendsCopy}</div>}
                </div>
              </>
            )}
          </>
        )}

        {error && (
          <div
            role="alert"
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
