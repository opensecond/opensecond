import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AccessibilityInfo, Pressable, ScrollView, StyleSheet, Switch, TextInput, View } from "react-native";
import {
  OPS_REPORT_DIGEST_VERSION,
  OPS_REPORT_NOTE_MAX_CHARS,
  clipUnicodeChars,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestAuthorKindFromSource,
} from "@opensecond/connect/ops-digest";
import {
  ApiError,
  errorCodeOf,
  type ChatMsg,
  type OpsClientTelemetry,
  type OpsPreviewMismatchPayload,
  type OpsReportPreviewResponse,
} from "@/api";
import { api, syncEngine } from "@/services";
import type { LocalOpsReportEntry, OpsReportOutboxPayload, OpsReviewReason } from "@/sync/outbox";
import { useTheme } from "@/theme";
import { Button, Sheet, Text } from "@/ui";
import { buildOpsDetailChips, collectMobileOpsTelemetry, createClientReportId, opsMismatchBanner, opsStatusLabel } from "./opsTelemetry";

export interface ReportToOpsSheetProps {
  message: ChatMsg | null;
  roomId: number;
  roomName?: string;
  spaceName?: string;
  localEntry?: LocalOpsReportEntry | null;
  previousReportId?: number | null;
  noInternet: boolean;
  serverUnreachable: boolean;
  onFallback: boolean;
  onClose: () => void;
  onJumpToRoomMessage: (roomId: number, messageId: number) => void;
  onAlreadyReported?: (targetRoomId: number, reportMessageId: number) => void;
}

function truncateTarget(name: string, max = 22): string {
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

/** Confirmation sheet showing the exact content sent to `#ops`, expandable detail chips, offline queue, and 409 review UX. */
export function ReportToOpsSheet(props: ReportToOpsSheetProps) {
  if (props.message === null) return null;
  const key = `${props.message.id}:${props.localEntry?.clientId ?? "new"}:${props.previousReportId ?? 0}`;
  return <ReportToOpsSheetBody key={key} {...props} message={props.message} />;
}

function ReportToOpsSheetBody({
  message,
  roomId,
  roomName,
  spaceName,
  localEntry,
  previousReportId,
  noInternet,
  serverUnreachable,
  onFallback,
  onClose,
  onJumpToRoomMessage,
  onAlreadyReported,
}: Omit<ReportToOpsSheetProps, "message"> & { message: ChatMsg }) {
  const { colors, radius, spacing } = useTheme();
  const isOffline = noInternet || serverUnreachable;
  const initialReviewPreview =
    localEntry?.payload.reviewPayload && typeof localEntry.payload.reviewPayload === "object"
      ? ((localEntry.payload.reviewPayload as { preview?: OpsReportPreviewResponse }).preview ?? null)
      : null;

  const [preview, setPreview] = useState<OpsReportPreviewResponse | null>(initialReviewPreview);
  const [loading, setLoading] = useState(!isOffline && !initialReviewPreview && localEntry?.payload.reviewReason !== "message_deleted");
  const [note, setNote] = useState(() => clipUnicodeChars(localEntry?.payload.note ?? "", OPS_REPORT_NOTE_MAX_CHARS));
  const [includeContext, setIncludeContext] = useState(() => (!isOffline ? Boolean(localEntry?.payload.includeContext) : false));
  const [expandedChipId, setExpandedChipId] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [mismatchReason, setMismatchReason] = useState<OpsReviewReason | null>(localEntry?.payload.reviewReason ?? null);
  const [isDeleted, setIsDeleted] = useState(localEntry?.payload.reviewReason === "message_deleted");
  const [error, setError] = useState<string | null>(null);
  const [clientReportId] = useState(() => localEntry?.payload.clientReportId ?? createClientReportId());
  const [clientReportedAt] = useState(() => localEntry?.payload.clientReportedAt ?? new Date().toISOString());
  const telemetry = useMemo<OpsClientTelemetry>(
    () => localEntry?.payload.telemetry ?? collectMobileOpsTelemetry({ noInternet, serverUnreachable, onFallback }),
    [localEntry?.payload.telemetry, noInternet, serverUnreachable, onFallback],
  );
  const prevOfflineRef = useRef(isOffline);

  const announce = useCallback((text: string) => {
    try {
      AccessibilityInfo?.announceForAccessibility?.(text);
    } catch {
      // Ignore outside native runtime.
    }
  }, []);

  const loadPreview = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const next = await api.ops.preview(message.id);
      setPreview(next);
      setIsDeleted(false);
    } catch (err) {
      setPreview(null);
      if (err instanceof ApiError && err.status === 404) {
        setIsDeleted(true);
        setMismatchReason("message_deleted");
        announce(opsMismatchBanner("message_deleted"));
      } else {
        const msg = err instanceof Error ? err.message : "Could not load report details. Try again.";
        setError(msg);
        announce(msg);
      }
    } finally {
      setLoading(false);
    }
  }, [announce, message.id]);

  // Initial load when online and no review preview was already supplied.
  useEffect(() => {
    if (isOffline || isDeleted || initialReviewPreview) return;
    let active = true;
    api.ops
      .preview(message.id)
      .then((next) => {
        if (active) {
          setPreview(next);
          setIsDeleted(false);
        }
      })
      .catch((err: unknown) => {
        if (!active) return;
        setPreview(null);
        if (err instanceof ApiError && err.status === 404) {
          setIsDeleted(true);
          setMismatchReason("message_deleted");
          announce(opsMismatchBanner("message_deleted"));
        } else {
          const msg = err instanceof Error ? err.message : "Could not load report details. Try again.";
          setError(msg);
          announce(msg);
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [announce, initialReviewPreview, isDeleted, isOffline, message.id]);

  // Refresh preview when coming back online while the sheet is open (preserving the typed note).
  useEffect(() => {
    const wasOffline = prevOfflineRef.current;
    prevOfflineRef.current = isOffline;
    if (!wasOffline || isOffline || isDeleted) return;
    let active = true;
    api.ops
      .preview(message.id)
      .then((next) => {
        if (active) {
          setPreview(next);
          setError(null);
          setIsDeleted(false);
        }
      })
      .catch((err: unknown) => {
        if (!active) return;
        setPreview(null);
        if (err instanceof ApiError && err.status === 404) {
          setIsDeleted(true);
          setMismatchReason("message_deleted");
          announce(opsMismatchBanner("message_deleted"));
        } else {
          const msg = err instanceof Error ? err.message : "Could not load report details. Try again.";
          setError(msg);
          announce(msg);
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [announce, isDeleted, isOffline, message.id]);

  const existing = preview?.existingReport ?? null;
  const resolvedPreviousId =
    previousReportId ?? localEntry?.payload.previousReportId ?? (existing?.status === "resolved" ? existing.reportId : undefined);
  const isActiveExisting = existing !== null && existing.status !== "resolved" && !localEntry;
  const targetRoomName = preview?.targetRoomName ?? localEntry?.payload.targetRoomName ?? "ops";
  const targetLabel = `#${targetRoomName}`;
  const sendCtaLabel = `Send to #${truncateTarget(targetRoomName)}`;
  const contextItems = !isOffline ? (preview?.context ?? []) : [];
  const authorKind = preview ? opsDigestAuthorKindFromSource(preview.source.authorKind) : message.mine ? "human" : "agent";
  const excerptText = preview?.source.excerpt ?? message.text;
  const messageChanged = mismatchReason === "message_changed" || mismatchReason === "message_redacted";
  const detailsChanged = mismatchReason === "details_changed" || mismatchReason === "version_mismatch";
  const noteChars = Array.from(note).length;

  const chips = useMemo(
    () =>
      buildOpsDetailChips({
        source: preview?.source ?? null,
        roomName,
        spaceName,
        messageId: message.id,
        messageAt: message.at,
        runtime: isOffline ? null : (preview?.runtime ?? null),
        linked: isOffline ? null : (preview?.linked ?? null),
        telemetry,
      }),
    [isOffline, message.at, message.id, preview, roomName, spaceName, telemetry],
  );
  const expandedChip = chips.find((c) => c.id === expandedChipId) ?? null;

  const handleDiscard = () => {
    if (localEntry) {
      syncEngine?.discardOpsReport?.(localEntry.clientId);
    }
    onClose();
  };

  const handleSubmit = async (overridePrevId?: number) => {
    if (submitting || isDeleted) return;
    const cleanNote = clipUnicodeChars(note.trim(), OPS_REPORT_NOTE_MAX_CHARS);
    const effectiveIncludeContext = !isOffline && includeContext && contextItems.length > 0;
    const digestCtx = effectiveIncludeContext ? contextItems.map((c) => ({ id: c.messageId, text: c.excerpt })) : [];
    const previewDigest = computeOpsReportDigest({
      listVersion: preview?.digestVersion ?? OPS_REPORT_DIGEST_VERSION,
      authorKind,
      messageId: message.id,
      messageExcerpt: excerptText,
      note: cleanNote || null,
      includeContext: effectiveIncludeContext,
      context: digestCtx,
    });
    const excerptDigest = computeOpsExcerptDigest(excerptText);
    const effectivePrevId = overridePrevId ?? resolvedPreviousId;

    if (isOffline) {
      const payload: OpsReportOutboxPayload = {
        roomId,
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
        telemetry,
      };
      if (localEntry) syncEngine?.updateAndResendOpsReport?.(localEntry.clientId, payload);
      else syncEngine?.enqueueOpsReport?.(payload);
      onClose();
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
      const res = await api.ops.createReport({
        messageId: message.id,
        ...(cleanNote ? { note: cleanNote } : {}),
        includeContext: effectiveIncludeContext,
        digestVersion: preview.digestVersion ?? OPS_REPORT_DIGEST_VERSION,
        previewDigest,
        excerptDigest,
        clientReportId,
        clientReportedAt,
        ...(effectivePrevId != null ? { previousReportId: effectivePrevId } : {}),
        telemetry,
      });
      if (localEntry) {
        syncEngine?.discardOpsReport?.(localEntry.clientId);
      }
      onClose();
      if (res.alreadyReported) {
        if (onAlreadyReported) onAlreadyReported(res.targetRoomId, res.reportMessageId);
        else onJumpToRoomMessage(res.targetRoomId, res.reportMessageId);
      }
    } catch (err) {
      const code = errorCodeOf(err);
      if (err instanceof ApiError && err.status === 409 && (code === "preview_mismatch" || code === "version_mismatch")) {
        const mismatch = extractMismatch(err);
        const reason: OpsReviewReason = mismatch?.reason ?? (code === "version_mismatch" ? "version_mismatch" : "message_changed");
        if (mismatch?.preview) setPreview(mismatch.preview);
        else await loadPreview();
        if (reason === "note_redacted" && mismatch && "note" in mismatch) {
          setNote(clipUnicodeChars(mismatch.note ?? "", OPS_REPORT_NOTE_MAX_CHARS));
        }
        setMismatchReason(reason);
        announce(opsMismatchBanner(reason));
      } else if (err instanceof ApiError && err.status === 404) {
        setIsDeleted(true);
        setMismatchReason("message_deleted");
        announce(opsMismatchBanner("message_deleted"));
      } else {
        const msg = err instanceof Error ? err.message : "Could not send report to Ops.";
        setError(msg);
        announce(msg);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const addedWhenSendsCopy =
    authorKind === "agent"
      ? "Added when it sends: model, what it runs on, run, session, computer, number of steps and linked task. Keys and passwords are hidden."
      : "Added when it sends: message details, app and network. Keys and passwords are hidden.";

  const offlineHintCopy = serverUnreachable
    ? "Can't reach your server. It sends when it's back."
    : "You're offline. It sends when you're back.";

  const sendDisabled = loading || (!isOffline && !preview);

  return (
    <Sheet
      visible
      title={`Report to ${targetLabel}`}
      onClose={submitting ? () => undefined : onClose}
      left={{ label: "Cancel", onPress: onClose, disabled: submitting }}
      footer={
        <View style={{ gap: spacing.xs }}>
          {isDeleted ? (
            <Button label="Discard report" variant="destructive" block onPress={handleDiscard} />
          ) : isActiveExisting ? (
            <Button
              label={`Open in ${targetLabel}`}
              variant="secondary"
              block
              disabled={submitting}
              onPress={() => {
                onClose();
                onJumpToRoomMessage(existing.targetRoomId, existing.reportMessageId);
              }}
            />
          ) : (
            <>
              {!isOffline && !loading && !preview ? (
                <Button
                  label="Try again"
                  variant="secondary"
                  block
                  onPress={() => {
                    loadPreview().catch(() => undefined);
                  }}
                />
              ) : null}
              <Button
                label={submitting ? "Sending…" : sendCtaLabel}
                block
                loading={submitting}
                disabled={sendDisabled}
                onPress={() => {
                  handleSubmit().catch(() => undefined);
                }}
              />
              {localEntry ? <Button label="Discard report" variant="plain" block disabled={submitting} onPress={handleDiscard} /> : null}
            </>
          )}
        </View>
      }
    >
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingHorizontal: 16, paddingBottom: 12, gap: spacing.md }}>
        <Text variant="caption" tone="secondary">
          {`${targetLabel} gets your name and only this`}
        </Text>

        {mismatchReason ? (
          <View
            testID="ops-mismatch-banner"
            accessibilityLiveRegion="polite"
            style={[
              styles.box,
              {
                borderColor: isDeleted ? colors.danger : colors.needsYou,
                backgroundColor: colors.surfaceRaised,
                borderRadius: radius.md,
                padding: spacing.sm,
              },
            ]}
          >
            <Text variant="footnote" weight="600" tone={isDeleted ? "danger" : "primary"}>
              {opsMismatchBanner(mismatchReason)}
            </Text>
          </View>
        ) : null}

        {isOffline && !isDeleted ? (
          <Text testID="ops-offline-hint" variant="caption" tone="secondary">
            {offlineHintCopy}
          </Text>
        ) : null}

        {existing && !isDeleted ? (
          <View
            style={[
              styles.box,
              { borderColor: colors.border, backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm },
            ]}
          >
            <Text variant="footnote">
              <Text variant="footnote" weight="600">
                {`${opsStatusLabel(existing.status)} · `}
              </Text>
              {existing.status === "resolved"
                ? `Previous report resolved${existing.resolution ? ` — ${existing.resolution}` : ""}.`
                : `Already reported in ${targetLabel}${existing.resolution ? ` — ${existing.resolution}` : ""}.`}
            </Text>
          </View>
        ) : null}

        {!isDeleted ? (
          <>
            {!isOffline && includeContext && contextItems.length > 0 ? (
              <View
                testID="ops-inline-context"
                style={[
                  styles.box,
                  { borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md, padding: spacing.sm },
                ]}
              >
                <Text variant="caption" weight="600" tone="tertiary">
                  {`Nearby messages (${contextItems.length})`}
                </Text>
                {contextItems.map((c) => (
                  <Text key={c.messageId} variant="caption" tone="secondary">
                    <Text variant="caption" weight="600">
                      {`${c.authorLabel}: `}
                    </Text>
                    {c.excerpt}
                  </Text>
                ))}
              </View>
            ) : null}

            <View
              style={[
                styles.box,
                {
                  borderColor: messageChanged ? colors.needsYou : colors.border,
                  backgroundColor: colors.surfaceRaised,
                  borderRadius: radius.md,
                  padding: spacing.sm,
                },
              ]}
            >
              <View style={styles.metaRow}>
                <Text variant="caption" tone="tertiary" style={styles.flex} numberOfLines={1}>
                  {loading
                    ? "Loading message…"
                    : preview
                      ? `${preview.source.spaceName} / #${preview.source.roomName} · ${preview.source.authorLabel}`
                      : roomName
                        ? `#${roomName}`
                        : "Message"}
                </Text>
                {messageChanged ? (
                  <View
                    testID="ops-message-changed-badge"
                    style={[styles.changedBadge, { borderColor: colors.needsYou, backgroundColor: colors.background }]}
                  >
                    <Text variant="caption" weight="600" style={{ color: colors.needsYou }}>
                      Changed
                    </Text>
                  </View>
                ) : null}
              </View>
              <Text testID="ops-preview-excerpt" variant="footnote" numberOfLines={3}>
                {excerptText}
              </Text>
            </View>

            {!isActiveExisting ? (
              <>
                <View style={{ gap: spacing.xs }}>
                  <View style={styles.metaRow}>
                    <Text variant="caption" tone="secondary" style={styles.flex}>
                      Add a note (optional)
                    </Text>
                    <Text variant="caption" tone="tertiary">
                      {`${noteChars}/${OPS_REPORT_NOTE_MAX_CHARS}`}
                    </Text>
                  </View>
                  <TextInput
                    testID="ops-note-input"
                    accessibilityLabel="Add a note (optional)"
                    value={note}
                    multiline
                    onChangeText={(next) => setNote(clipUnicodeChars(next, OPS_REPORT_NOTE_MAX_CHARS))}
                    placeholder="What went wrong?"
                    placeholderTextColor={colors.textTertiary}
                    style={[
                      styles.input,
                      { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
                    ]}
                  />
                </View>

                {!isOffline && contextItems.length > 0 ? (
                  <View style={[styles.box, { borderColor: colors.border, borderRadius: radius.md, paddingHorizontal: spacing.sm }]}>
                    <View style={styles.switchRow}>
                      <Text variant="footnote" style={styles.flex}>
                        {`Include nearby messages (${contextItems.length})`}
                      </Text>
                      <Switch
                        testID="ops-include-context"
                        accessibilityLabel="Include nearby messages"
                        accessibilityState={{ checked: !isOffline && includeContext }}
                        value={!isOffline && includeContext}
                        onValueChange={setIncludeContext}
                      />
                    </View>
                  </View>
                ) : null}

                <View style={{ gap: spacing.xs }}>
                  <View style={styles.chipsWrap}>
                    {chips.map((chip) => {
                      const expanded = expandedChipId === chip.id;
                      const showDot = detailsChanged && (chip.id === "model" || chip.id === "run" || chip.id === "task");
                      return (
                        <Pressable
                          key={chip.id}
                          testID={`ops-detail-chip-${chip.id}`}
                          accessibilityRole="button"
                          accessibilityState={{ expanded }}
                          accessibilityLabel={`${chip.label}${showDot ? ", changed" : ""}`}
                          onPress={() => setExpandedChipId((cur) => (cur === chip.id ? null : chip.id))}
                          style={[
                            styles.chip,
                            {
                              borderColor: expanded ? colors.accent : colors.border,
                              backgroundColor: colors.surfaceRaised,
                              borderRadius: radius.pill ?? 999,
                            },
                          ]}
                        >
                          {showDot ? <View style={[styles.dot, { backgroundColor: colors.needsYou }]} /> : null}
                          <Text variant="caption" weight={expanded ? "600" : "400"} numberOfLines={1}>
                            {chip.label}
                          </Text>
                        </Pressable>
                      );
                    })}
                  </View>
                  {expandedChip ? (
                    <View
                      testID={`ops-detail-panel-${expandedChip.id}`}
                      style={[
                        styles.box,
                        { borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md, padding: spacing.sm },
                      ]}
                    >
                      {expandedChip.rows.map((row) => (
                        <View key={row.label} style={styles.detailRow}>
                          <Text variant="caption" tone="tertiary" style={styles.detailLabel}>
                            {row.label}
                          </Text>
                          <Text variant="caption" tone="secondary" style={styles.flex}>
                            {row.value}
                          </Text>
                        </View>
                      ))}
                    </View>
                  ) : null}
                  {isOffline ? (
                    <Text variant="caption" tone="tertiary">
                      {addedWhenSendsCopy}
                    </Text>
                  ) : null}
                </View>
              </>
            ) : null}
          </>
        ) : null}

        {error ? (
          <Text testID="ops-report-error" accessibilityLiveRegion="assertive" variant="footnote" tone="danger">
            {error}
          </Text>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  box: { borderWidth: StyleSheet.hairlineWidth, gap: 6 },
  flex: { flex: 1 },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  switchRow: { flexDirection: "row", alignItems: "center", gap: 8, minHeight: 44 },
  input: {
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    paddingVertical: 10,
    fontSize: 15,
    minHeight: 72,
    textAlignVertical: "top",
  },
  changedBadge: { borderRadius: 999, borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 8, paddingVertical: 1 },
  chipsWrap: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    minHeight: 44,
    maxWidth: "100%",
  },
  dot: { width: 6, height: 6, borderRadius: 3 },
  detailRow: { flexDirection: "row", alignItems: "flex-start", gap: 8 },
  detailLabel: { width: 88 },
});
