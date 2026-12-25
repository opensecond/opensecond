import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  OPS_REPORT_DIGEST_VERSION,
  OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestAuthorKindFromSource,
  trimOpsWhitespace,
} from "@opensecond/connect/ops-digest";
import { ApiError, apiErrorCode } from "@/api/client.ts";
import type { ChatMsg, OpsClientTelemetry, OpsPreviewMismatchPayload, OpsReportPreviewResponse } from "@/api/types.ts";
import { Badge, Button, Checkbox, Dialog, Icon, Textarea, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { formatOpsTime } from "./opsBlocks.ts";
import { buildOpsDetailChips, opsMismatchParts, opsStatusLabel } from "./opsFormatting.ts";
import { setOpsReportHeld } from "./opsOutboxDrain.ts";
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
  const [sendFailed, setSendFailed] = useState(false);
  const [mismatchReason, setMismatchReason] = useState<DesktopOpsReviewReason | null>(null);
  const [isDeleted, setIsDeleted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [clientReportId, setClientReportId] = useState("");
  const [clientReportedAt, setClientReportedAt] = useState("");
  const [telemetry, setTelemetry] = useState<OpsClientTelemetry | null>(null);
  const sendBtnRef = useRef<HTMLButtonElement | null>(null);
  const prevOfflineRef = useRef(isOffline);
  const attemptedSendRef = useRef(false);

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
    setSendFailed(false);
    attemptedSendRef.current = localEntry?.status === "failed";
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

  const heldMessageId = localEntry ? (message?.id ?? null) : null;
  useEffect(() => {
    if (heldMessageId == null) return;
    setOpsReportHeld(heldMessageId, true);
    return () => {
      setOpsReportHeld(heldMessageId, false);
      store
        .getState()
        .drainOpsOutbox()
        .catch(() => undefined);
    };
  }, [heldMessageId, store]);

  useEffect(() => {
    if (!message) return;
    const wasOffline = prevOfflineRef.current;
    prevOfflineRef.current = isOffline;
    if (!localEntry?.payload.telemetry) {
      const version =
        typeof window !== "undefined"
          ? (window as { opensecond?: { platform?: { appVersion?: string } } }).opensecond?.platform?.appVersion
          : undefined;
      setTelemetry(collectDesktopOpsTelemetry(connectionMode, version));
    }
    if (isOffline) {
      setIncludeContext(false);
    } else if (wasOffline && !isDeleted) {
      loadPreview(message.id).catch(() => undefined);
    }
  }, [connectionMode, isDeleted, isOffline, loadPreview, localEntry?.payload.telemetry, message]);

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
    pushToast({ title: "Report discarded", tone: "info" });
    onClose();
  };

  const handleSubmit = async (overridePrevId?: number) => {
    if (!message || submitting || isDeleted) return;
    const client = store.getState().getClient();
    const cleanNote = clipUnicodeChars(trimOpsWhitespace(note), OPS_REPORT_NOTE_MAX_CHARS);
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
    setSendFailed(false);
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
      store.setState((cur) => {
        const patchReceipt = (msgs: ChatMsg[]) =>
          msgs.map((m) => {
            if (m.id !== message.id) return m;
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
      if (localEntry) {
        store.getState().discardOpsReport(message.id);
      }
      if (res.alreadyReported && !attemptedSendRef.current) {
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
        if (
          mismatch &&
          "note" in mismatch &&
          (reason === "note_redacted" || (typeof mismatch.note === "string" && mismatch.note !== cleanNote))
        ) {
          setNote(clipUnicodeChars(mismatch.note ?? "", OPS_REPORT_NOTE_MAX_CHARS));
        }
        setSendFailed(false);
        setMismatchReason(reason);
      } else if (err instanceof ApiError && err.status === 404) {
        setIsDeleted(true);
        setSendFailed(false);
        setMismatchReason("message_deleted");
      } else {
        attemptedSendRef.current = true;
        setSendFailed(true);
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
      : "Added when it sends: linked task. Keys and passwords are hidden.";

  const offlineHintCopy = serverUnreachable
    ? "Can't reach your server. It sends when it's back."
    : "You're offline. It sends when you're back.";

  const isSavedOrFailed = Boolean(localEntry) || sendFailed;
  const mismatchParts = mismatchReason ? opsMismatchParts(mismatchReason) : null;
  const messageTime = formatOpsTime(preview?.source.messageAt ?? message?.at);
  const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent || "");
  const sendShortcutLabel = isMac ? "⌘↵" : "Ctrl↵";
  const sendDisabled = loading || (!isOffline && (!preview || connectionMode === "preview"));
  const primaryLabel = submitting ? "Sending…" : sendFailed ? "Try again" : sendCtaLabel;

  return (
    <Dialog
      open={Boolean(message)}
      onOpenChange={(open) => {
        if (!open && !submitting) onClose();
      }}
      title={
        <span className="inline-flex items-center gap-2">
          <Icon name="bug" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
          <span className="truncate">Report to Ops</span>
        </span>
      }
      description={isOffline ? `${targetLabel} gets your name and this` : `${targetLabel} gets your name and only this`}
      footer={
        <>
          {isDeleted ? (
            <Button variant="danger" data-testid="ops-discard-report" onClick={handleDiscard}>
              Discard report
            </Button>
          ) : (
            <>
              {isSavedOrFailed && !isActiveExisting && (
                <Button variant="ghost" className="mr-auto" disabled={submitting} data-testid="ops-discard-report" onClick={handleDiscard}>
                  Discard report
                </Button>
              )}
              <Button variant="ghost" disabled={submitting} onClick={onClose}>
                {isSavedOrFailed ? "Close" : "Cancel"}
              </Button>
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
                    <span className="truncate">{primaryLabel}</span>
                    {!submitting && !sendFailed && <kbd className="ml-1.5 text-micro font-medium opacity-70">{sendShortcutLabel}</kbd>}
                  </Button>
                </>
              )}
            </>
          )}
        </>
      }
    >
      <div
        className="flex flex-col gap-3"
        data-testid="report-to-ops-dialog"
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !sendDisabled && !submitting && !isDeleted && !isActiveExisting) {
            e.preventDefault();
            handleSubmit().catch(() => undefined);
          }
        }}
      >
        {mismatchParts && (
          <div
            role="alert"
            data-testid="ops-mismatch-banner"
            className={cn(
              "flex items-start gap-2 rounded-[var(--eh-radius-md)] border px-3 py-2 text-caption",
              isDeleted
                ? "border-[var(--eh-danger)]/50 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]"
                : "border-[var(--eh-warn)]/50 bg-[var(--eh-warn-soft,var(--eh-surface-raised))] text-[var(--eh-text-muted)]",
            )}
          >
            <Icon
              name="eye"
              className={cn("mt-0.5 h-4 w-4 shrink-0", isDeleted ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text)]")}
              aria-hidden="true"
            />
            <span className="min-w-0">
              <strong className={cn("font-semibold", !isDeleted && "text-[var(--eh-text)]")}>{mismatchParts.title}</strong>
              {mismatchParts.body ? ` ${mismatchParts.body}` : ""}
            </span>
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
            <div
              className={cn(
                "overflow-hidden rounded-[var(--eh-radius-md)] border bg-[var(--eh-card-bg)]",
                messageChanged ? "border-[var(--eh-warn)]/60" : "border-[var(--eh-border-subtle)]",
              )}
            >
              <div className="flex flex-col gap-1.5 bg-[var(--eh-surface-raised)]/55 px-3 py-2.5">
                {!isOffline && includeContext && contextItems.length > 0 && (
                  <div data-testid="ops-inline-context" className="mb-1 flex flex-col gap-1 text-micro text-[var(--eh-text-muted)]">
                    {contextItems.map((c) => (
                      <div key={c.messageId} className="line-clamp-2">
                        <span className="font-semibold text-[var(--eh-text)]">{c.authorLabel}</span> {c.excerpt}
                      </div>
                    ))}
                  </div>
                )}
                <div className="flex items-center gap-2 text-micro font-medium text-[var(--eh-text-faint)]">
                  <span className="min-w-0 flex-1 truncate">
                    {loading
                      ? "Loading message…"
                      : preview
                        ? `${preview.source.authorLabel}${messageTime ? ` · ${messageTime}` : ""}`
                        : roomName
                          ? `#${roomName}${messageTime ? ` · ${messageTime}` : ""}`
                          : messageTime || "Message"}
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
                  <div className="flex flex-col gap-2 px-3 py-2.5">
                    <div className="flex flex-wrap gap-1.5">
                      {chips.map((chip) => {
                        const expanded = expandedChipId === chip.id;
                        const showDot = detailsChanged && (chip.id === "model" || chip.id === "run" || chip.id === "task");
                        const isNetwork = chip.id === "network";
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
                                : showDot
                                  ? "border-[var(--eh-warn)]/60 bg-[var(--eh-surface-raised)]/55 text-[var(--eh-text)]"
                                  : "border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 text-[var(--eh-text-muted)] hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
                            )}
                          >
                            {showDot ? (
                              <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />
                            ) : isNetwork ? (
                              <span
                                aria-hidden="true"
                                className={cn(
                                  "h-1.5 w-1.5 rounded-full",
                                  isOffline || chip.label === "Offline" ? "bg-[var(--eh-text-faint)]" : "bg-[var(--eh-success)]",
                                )}
                              />
                            ) : null}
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

                  {!isOffline && contextItems.length > 0 && (
                    <div className="border-t border-[var(--eh-border-subtle)] px-3 py-2">
                      <Checkbox
                        data-testid="ops-include-context"
                        checked={includeContext}
                        onCheckedChange={setIncludeContext}
                        label={`Include nearby messages (${contextItems.length})`}
                      />
                    </div>
                  )}
                </>
              )}
            </div>

            {!isActiveExisting && (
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
            )}

            {isOffline && (
              <div
                data-testid="ops-offline-hint"
                className="flex items-center justify-center gap-1.5 text-caption text-[var(--eh-text-muted)]"
              >
                <Icon name="cloud-off" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span>{offlineHintCopy}</span>
              </div>
            )}
          </>
        )}

        {error && (
          <div
            role="alert"
            data-testid="ops-report-error"
            className="flex items-center gap-1.5 rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {sendFailed && <Icon name="rotate-ccw" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />}
            <span>{sendFailed ? "Didn't send. Your note is kept." : error}</span>
          </div>
        )}
      </div>
    </Dialog>
  );
}
