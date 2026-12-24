import { useState } from "react";
import { Pressable, StyleSheet, TextInput, View } from "react-native";
import type { IncidentReportBlock, OpsReportStatus } from "@/api";
import { useTheme } from "@/theme";
import { Button, Icon, Text } from "@/ui";
import { formatOpsTime, opsStatusLabel } from "./opsBlocks";

export interface IncidentReportCardProps {
  block: IncidentReportBlock;
  onJumpToMessage?: (roomId: number, messageId: number) => void;
}

/** Structured incident card inside `#ops` with expandable forensics and forward-only status controls. */
export function IncidentReportCard({ block, onJumpToMessage }: IncidentReportCardProps) {
  const { colors, radius, spacing } = useTheme();
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolutionText, setResolutionText] = useState("");
  const [busy, setBusy] = useState<OpsReportStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  const badgeColor = block.status === "resolved" ? colors.done : block.status === "investigating" ? colors.accent : colors.needsYou;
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
    if (busy) return;
    setBusy(status);
    setError(null);
    try {
      const clean = resolutionText.trim();
      const { api } = await import("@/services");
      await api.ops.updateStatus(block.reportId, {
        status,
        ...(status === "resolved" && clean ? { resolution: clean.slice(0, 280) } : {}),
      });
      setResolving(false);
      setResolutionText("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not update incident.");
    } finally {
      setBusy(null);
    }
  };

  return (
    <View
      testID={`incident-report-card-${block.reportId}`}
      style={[
        styles.card,
        {
          borderColor: colors.border,
          backgroundColor: colors.surface,
          borderRadius: radius.lg,
          padding: spacing.md,
          gap: spacing.sm,
        },
      ]}
    >
      <View style={styles.row}>
        <View style={[styles.badge, { borderColor: badgeColor, backgroundColor: colors.surfaceRaised }]}>
          <Text variant="caption" weight="600" style={{ color: badgeColor }}>
            {opsStatusLabel(block.status)}
          </Text>
        </View>
        <Text variant="footnote" weight="600">
          {`Incident #${block.reportId}`}
        </Text>
        {block.previousReportId != null ? (
          <Text variant="caption" tone="tertiary">
            {`Follow-up to #${block.previousReportId}`}
          </Text>
        ) : null}
        <Text variant="caption" tone="tertiary" style={styles.right}>
          {clientTime && clientTime !== serverTime ? `${serverTime} · Captured ${clientTime}` : serverTime}
        </Text>
      </View>

      {block.note ? <Text variant="callout">{block.note}</Text> : null}

      <View
        style={[
          styles.excerptBox,
          { borderColor: colors.border, backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm },
        ]}
      >
        <View style={styles.row}>
          <Text variant="caption" weight="600" tone="secondary" numberOfLines={1} style={styles.flex}>
            {`${block.source.spaceName} / #${block.source.roomName} · ${block.source.authorLabel}${block.source.authorIsGuest ? " (guest)" : ""}`}
          </Text>
          {onJumpToMessage ? (
            <Pressable
              testID={`incident-jump-source-${block.reportId}`}
              accessibilityRole="button"
              onPress={() => onJumpToMessage(block.source.roomId, block.source.messageId)}
            >
              <Text variant="caption" weight="600" style={{ color: colors.accent }}>
                Jump
              </Text>
            </Pressable>
          ) : null}
        </View>
        <Text variant="footnote">{block.source.excerpt}</Text>
      </View>

      {block.resolution ? (
        <View style={[styles.resolutionBox, { backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm }]}>
          <Text variant="footnote">
            <Text variant="footnote" weight="600">
              Resolution:{" "}
            </Text>
            {block.resolution}
          </Text>
        </View>
      ) : null}

      {hasForensics ? (
        <View style={{ gap: spacing.xs }}>
          <Pressable
            testID={`incident-forensics-toggle-${block.reportId}`}
            accessibilityRole="button"
            onPress={() => setDetailsOpen((v) => !v)}
            style={styles.row}
          >
            <Icon name={detailsOpen ? "chevron-down" : "chevron-forward"} size={14} color={colors.textSecondary} />
            <Text variant="caption" weight="600" tone="secondary">
              {`Forensics${block.context?.length ? ` · ${block.context.length} nearby` : ""}`}
            </Text>
          </Pressable>
          {detailsOpen ? (
            <View
              style={[
                styles.details,
                { borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md, padding: spacing.sm },
              ]}
            >
              <Text variant="caption" tone="secondary">
                {[
                  block.runtime.runId != null && `run:${block.runtime.runId}`,
                  block.runtime.sessionId && `session:${block.runtime.sessionId}`,
                  block.runtime.model && `model:${block.runtime.model}`,
                  block.runtime.driver && `driver:${block.runtime.driver}`,
                  block.runtime.machine && `machine:${block.runtime.machine}`,
                  block.runtime.traceSteps != null && `steps:${block.runtime.traceSteps}`,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </Text>
              {block.linked ? (
                <Text variant="caption" tone="secondary">
                  {`Linked: ${block.linked.taskKey ?? ""} ${block.linked.taskTitle ?? ""}${block.linked.parentRoomName ? ` (#${block.linked.parentRoomName})` : ""}`}
                </Text>
              ) : null}
              {block.telemetry ? (
                <Text variant="caption" tone="tertiary">
                  {[block.telemetry.platform, block.telemetry.appVersion, block.telemetry.networkState, block.telemetry.transport]
                    .filter(Boolean)
                    .join(" · ")}
                </Text>
              ) : null}
              {block.context && block.context.length > 0 ? (
                <View style={{ gap: 4, paddingTop: 4 }}>
                  <Text variant="caption" weight="600" tone="tertiary">
                    Nearby messages
                  </Text>
                  {block.context.map((c) => (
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
        </View>
      ) : null}

      {error ? (
        <Text variant="caption" tone="danger">
          {error}
        </Text>
      ) : null}

      {block.status !== "resolved" ? (
        <View style={[styles.actions, { borderTopColor: colors.border }]}>
          {!resolving ? (
            <View style={[styles.row, { justifyContent: "flex-end", gap: spacing.xs }]}>
              {block.pickedUpBy ? (
                <Text variant="caption" tone="tertiary" style={styles.flex}>
                  {`Picked up by ${block.pickedUpBy}`}
                </Text>
              ) : null}
              {block.status === "open" ? (
                <Button
                  label="Investigating"
                  variant="secondary"
                  loading={busy === "investigating"}
                  disabled={busy !== null}
                  onPress={() => {
                    transition("investigating").catch(() => undefined);
                  }}
                />
              ) : null}
              <Button label="Resolve" disabled={busy !== null} onPress={() => setResolving(true)} />
            </View>
          ) : (
            <View style={{ gap: spacing.xs }}>
              <TextInput
                value={resolutionText}
                maxLength={280}
                onChangeText={setResolutionText}
                placeholder="One-line resolution (optional)"
                placeholderTextColor={colors.textTertiary}
                style={[
                  styles.input,
                  { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
                ]}
              />
              <View style={[styles.row, { justifyContent: "flex-end", gap: spacing.xs }]}>
                <Button label="Cancel" variant="plain" disabled={busy !== null} onPress={() => setResolving(false)} />
                <Button
                  label="Confirm"
                  loading={busy === "resolved"}
                  disabled={busy !== null}
                  onPress={() => {
                    transition("resolved").catch(() => undefined);
                  }}
                />
              </View>
            </View>
          )}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  card: { borderWidth: StyleSheet.hairlineWidth, width: "100%" },
  row: { flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: 6 },
  flex: { flex: 1 },
  right: { marginLeft: "auto", fontVariant: ["tabular-nums"] },
  badge: { borderRadius: 999, borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 8, paddingVertical: 2 },
  excerptBox: { borderWidth: StyleSheet.hairlineWidth, gap: 4 },
  resolutionBox: {},
  details: { borderWidth: StyleSheet.hairlineWidth, gap: 4 },
  actions: { borderTopWidth: StyleSheet.hairlineWidth, paddingTop: 8 },
  input: { borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 10, paddingVertical: 8, fontSize: 14 },
});
