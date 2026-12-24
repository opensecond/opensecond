import { useCallback, useEffect, useState } from "react";
import { Pressable, StyleSheet, Switch, TextInput, View } from "react-native";
import { errorCodeOf, type ChatMsg, type OpsClientTelemetry, type OpsReportPreviewResponse } from "@/api";
import { api } from "@/services";
import { useTheme } from "@/theme";
import { Button, Sheet, Text } from "@/ui";
import { collectMobileOpsTelemetry, createClientReportId, opsStatusLabel } from "./opsTelemetry";

export interface ReportToOpsSheetProps {
  message: ChatMsg | null;
  noInternet: boolean;
  serverUnreachable: boolean;
  onFallback: boolean;
  onClose: () => void;
  onJumpToRoomMessage: (roomId: number, messageId: number) => void;
}

/** Confirmation sheet showing the exact server-redacted excerpt and opt-in nearby context before sending to `#ops`. */
export function ReportToOpsSheet({
  message,
  noInternet,
  serverUnreachable,
  onFallback,
  onClose,
  onJumpToRoomMessage,
}: ReportToOpsSheetProps) {
  if (message === null) return null;
  return (
    <ReportToOpsSheetBody
      key={message.id}
      message={message}
      noInternet={noInternet}
      serverUnreachable={serverUnreachable}
      onFallback={onFallback}
      onClose={onClose}
      onJumpToRoomMessage={onJumpToRoomMessage}
    />
  );
}

function ReportToOpsSheetBody({
  message,
  noInternet,
  serverUnreachable,
  onFallback,
  onClose,
  onJumpToRoomMessage,
}: {
  message: ChatMsg;
  noInternet: boolean;
  serverUnreachable: boolean;
  onFallback: boolean;
  onClose: () => void;
  onJumpToRoomMessage: (roomId: number, messageId: number) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const [preview, setPreview] = useState<OpsReportPreviewResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [note, setNote] = useState("");
  const [includeContext, setIncludeContext] = useState(false);
  const [contextExpanded, setContextExpanded] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [clientReportId] = useState(() => createClientReportId());
  const [clientReportedAt] = useState(() => new Date().toISOString());
  const [telemetry] = useState<OpsClientTelemetry>(() => collectMobileOpsTelemetry({ noInternet, serverUnreachable, onFallback }));

  const loadPreview = useCallback(async () => {
    try {
      const next = await api.ops.preview(message.id);
      setPreview(next);
    } catch (err) {
      setPreview(null);
      setError(err instanceof Error ? err.message : "Offline preview unavailable; you can still retry.");
    } finally {
      setLoading(false);
    }
  }, [message.id]);

  useEffect(() => {
    let active = true;
    api.ops
      .preview(message.id)
      .then((next) => {
        if (active) setPreview(next);
      })
      .catch((err: unknown) => {
        if (active) {
          setPreview(null);
          setError(err instanceof Error ? err.message : "Offline preview unavailable; you can still retry.");
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [message.id]);

  const existing = preview?.existingReport ?? null;
  const isActiveExisting = existing !== null && existing.status !== "resolved";
  const isResolvedExisting = existing !== null && existing.status === "resolved";
  const targetLabel = preview ? `#${preview.targetRoomName}` : "#ops";
  const contextItems = preview?.context ?? [];

  const handleSubmit = async (previousReportId?: number) => {
    if (submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      const cleanNote = note.trim();
      await api.ops.createReport({
        messageId: message.id,
        ...(cleanNote ? { note: cleanNote } : {}),
        includeContext,
        ...(preview?.previewDigest ? { previewDigest: preview.previewDigest } : {}),
        clientReportId,
        clientReportedAt,
        ...(previousReportId != null ? { previousReportId } : {}),
        telemetry,
      });
      onClose();
    } catch (err) {
      if (errorCodeOf(err) === "preview_mismatch") {
        setError("Message or nearby context changed since preview. Review the refreshed preview and send again.");
        await loadPreview();
      } else {
        setError(err instanceof Error ? err.message : "Could not send report to Ops.");
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Sheet
      visible
      title={`Report to ${targetLabel}`}
      onClose={submitting ? () => undefined : onClose}
      footer={
        <View style={[styles.footer, { gap: spacing.sm }]}>
          <Button label="Cancel" variant="plain" disabled={submitting} onPress={onClose} />
          {existing ? (
            <Button
              label={`Open in ${targetLabel}`}
              variant="secondary"
              disabled={submitting}
              onPress={() => {
                onClose();
                onJumpToRoomMessage(existing.targetRoomId, existing.reportMessageId);
              }}
            />
          ) : null}
          {isResolvedExisting ? (
            <Button
              label="Report again"
              loading={submitting}
              onPress={() => {
                handleSubmit(existing.reportId).catch(() => undefined);
              }}
            />
          ) : !isActiveExisting ? (
            <Button
              label="Send report"
              loading={submitting}
              disabled={loading}
              onPress={() => {
                handleSubmit().catch(() => undefined);
              }}
            />
          ) : null}
        </View>
      }
    >
      <View style={{ gap: spacing.md }}>
        {existing ? (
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
              {`Incident #${existing.reportId} already tracks this message${existing.resolution ? ` — ${existing.resolution}` : ""}.`}
            </Text>
          </View>
        ) : null}

        <View
          style={[
            styles.box,
            { borderColor: colors.border, backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm },
          ]}
        >
          <Text variant="caption" tone="tertiary">
            {loading
              ? "Loading redacted preview…"
              : preview
                ? `${preview.source.spaceName} / #${preview.source.roomName} · ${preview.source.authorLabel}`
                : "Offline preview (server redacts on send)"}
          </Text>
          <Text testID="ops-preview-excerpt" variant="footnote">
            {preview?.source.excerpt ?? message.text}
          </Text>
        </View>

        {!isActiveExisting ? (
          <>
            <View style={{ gap: spacing.xs }}>
              <Text variant="caption" tone="secondary">
                What went wrong? (optional)
              </Text>
              <TextInput
                value={note}
                maxLength={1000}
                onChangeText={setNote}
                placeholder="One-line note for Ops"
                placeholderTextColor={colors.textTertiary}
                style={[
                  styles.input,
                  { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
                ]}
              />
            </View>

            {contextItems.length > 0 ? (
              <View style={[styles.box, { borderColor: colors.border, borderRadius: radius.md, padding: spacing.sm }]}>
                <View style={styles.switchRow}>
                  <Text variant="footnote" style={styles.flex}>
                    {`Include nearby messages (${contextItems.length})`}
                  </Text>
                  <Pressable testID="ops-context-preview-toggle" accessibilityRole="button" onPress={() => setContextExpanded((v) => !v)}>
                    <Text variant="caption" weight="600" style={{ color: colors.accent }}>
                      {contextExpanded ? "Hide" : "View"}
                    </Text>
                  </Pressable>
                  <Switch testID="ops-include-context" value={includeContext} onValueChange={setIncludeContext} />
                </View>
                {contextExpanded ? (
                  <View style={{ gap: 4, paddingTop: 4 }}>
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
              </View>
            ) : null}

            {preview ? (
              <Text variant="caption" tone="tertiary">
                {`Attaches: ${
                  [
                    preview.runtime.model && `model ${preview.runtime.model}`,
                    preview.runtime.driver && `driver ${preview.runtime.driver}`,
                    preview.runtime.runId != null && `run ${preview.runtime.runId}`,
                    telemetry.networkState && `network ${telemetry.networkState}`,
                  ]
                    .filter(Boolean)
                    .join(" · ") || "message link and client telemetry"
                }`}
              </Text>
            ) : null}
          </>
        ) : null}

        {error ? (
          <Text testID="ops-report-error" variant="footnote" tone="danger">
            {error}
          </Text>
        ) : null}
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  box: { borderWidth: StyleSheet.hairlineWidth, gap: 6 },
  flex: { flex: 1 },
  switchRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  input: { borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 12, paddingVertical: 8, fontSize: 15 },
  footer: { flexDirection: "row", justifyContent: "flex-end", alignItems: "center", flexWrap: "wrap" },
});
