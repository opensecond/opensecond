import { useState } from "react";
import { Pressable, StyleSheet, TextInput, View } from "react-native";
import type { IncidentReportBlock, OpsReportStatus } from "@/api";
import { useTheme } from "@/theme";
import { Button, Icon, Text } from "@/ui";
import {
  formatOpsAppLabel,
  formatOpsNetworkState,
  formatOpsPlatform,
  formatOpsTime,
  formatOpsTransport,
  opsStatusLabel,
} from "./opsBlocks";

export interface IncidentReportCardProps {
  block: IncidentReportBlock;
  onJumpToMessage?: (roomId: number, messageId: number) => void;
  onReportAgain?: (block: IncidentReportBlock) => void;
}

/** Structured incident card inside `#ops` with plain-language summary, expandable details, and status controls. */
export function IncidentReportCard({ block, onJumpToMessage, onReportAgain }: IncidentReportCardProps) {
  const { colors, radius, spacing } = useTheme();
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [nearbyOpen, setNearbyOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [resolutionText, setResolutionText] = useState("");
  const [busy, setBusy] = useState<OpsReportStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  const badgeColor = block.status === "resolved" ? colors.done : block.status === "investigating" ? colors.accent : colors.needsYou;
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

  const summaryItems: { label: string; value: string }[] = [{ label: "Room", value: roomDisplay }];
  if (block.runtime?.model) summaryItems.push({ label: "Model", value: block.runtime.model });
  if (block.runtime?.runId != null) summaryItems.push({ label: "Run", value: String(block.runtime.runId) });
  if (appDisplay) summaryItems.push({ label: "App", value: appDisplay });
  if (networkDisplay) summaryItems.push({ label: "Network", value: networkDisplay });

  const detailRows: { label: string; value: string }[] = [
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
    if (busy) return;
    setBusy(status);
    setError(null);
    try {
      const clean = resolutionText.trim();
      const { api } = await import("@/services");
      await api.ops.updateStatus(block.reportId, {
        status,
        ...(status === "resolved" && clean ? { resolution: Array.from(clean).slice(0, 280).join("") } : {}),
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
        <Text variant="caption" tone="secondary" style={styles.flex}>
          {`${reporterLabel} reported ${reportedTime}`.trim()}
        </Text>
        <View
          testID={`incident-status-badge-${block.reportId}`}
          style={[styles.badge, { borderColor: badgeColor, backgroundColor: colors.surfaceRaised }]}
        >
          {block.status === "resolved" ? (
            <Icon name="checkmark" size={12} color={badgeColor} />
          ) : (
            <View
              style={[
                styles.statusDot,
                block.status === "investigating"
                  ? { backgroundColor: badgeColor }
                  : { borderWidth: 1.5, borderColor: badgeColor, backgroundColor: "transparent" },
              ]}
            />
          )}
          <Text variant="caption" weight="600" style={{ color: badgeColor }}>
            {statusText}
          </Text>
        </View>
      </View>

      <Text variant="callout" weight="600">
        {headline}
      </Text>

      {block.previousReportId != null ? (
        <Text variant="caption" tone="tertiary">
          {`Follow-up to #${block.previousReportId}`}
        </Text>
      ) : null}

      {block.resolution ? (
        <View style={[styles.resolutionBox, { backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm }]}>
          <Text variant="footnote">{block.resolution}</Text>
        </View>
      ) : null}

      <View
        style={[
          styles.excerptBox,
          { borderColor: colors.border, backgroundColor: colors.surfaceRaised, borderRadius: radius.md, padding: spacing.sm },
        ]}
      >
        {nearbyOpen && contextCount > 0 ? (
          <View testID={`incident-nearby-list-${block.reportId}`} style={styles.contextList}>
            {block.context!.map((c) => (
              <Text key={c.messageId} variant="caption" tone="secondary">
                <Text variant="caption" weight="600">
                  {`${c.authorLabel} `}
                </Text>
                {c.excerpt}
              </Text>
            ))}
          </View>
        ) : null}
        <View style={styles.row}>
          <Text variant="caption" weight="600" tone="secondary" numberOfLines={1} style={styles.authorLabel}>
            {block.source.authorLabel}
          </Text>
          {msgTime ? (
            <Text variant="caption" tone="tertiary">
              {msgTime}
            </Text>
          ) : null}
          {block.source.authorIsGuest ? (
            <View style={[styles.guestBadge, { borderColor: colors.border, backgroundColor: colors.background }]}>
              <Text variant="caption" tone="secondary">
                Guest
              </Text>
            </View>
          ) : null}
        </View>
        <Text variant="footnote">{block.source.excerpt}</Text>
      </View>

      {!detailsOpen ? (
        <View style={styles.summaryGrid}>
          {summaryItems.map((item) => (
            <View key={item.label} style={[styles.summaryItem, { backgroundColor: colors.surfaceRaised, borderRadius: radius.sm }]}>
              <Text variant="caption" tone="tertiary">
                {item.label}
              </Text>
              <Text variant="caption" weight="600" numberOfLines={1}>
                {item.value}
              </Text>
            </View>
          ))}
        </View>
      ) : (
        <View
          style={[
            styles.details,
            { borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md, padding: spacing.sm },
          ]}
        >
          {detailRows.map((row) => (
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
      )}

      <View style={styles.togglesRow}>
        <Pressable
          testID={`incident-details-toggle-${block.reportId}`}
          accessibilityRole="button"
          accessibilityState={{ expanded: detailsOpen }}
          onPress={() => setDetailsOpen((v) => !v)}
          style={[styles.toggleBtn, styles.touchTarget]}
        >
          <Icon name={detailsOpen ? "chevron-down" : "chevron-forward"} size={14} color={colors.textSecondary} />
          <Text variant="caption" weight="600" tone="secondary">
            All details
          </Text>
        </Pressable>
        {contextCount > 0 ? (
          <Pressable
            testID={`incident-nearby-toggle-${block.reportId}`}
            accessibilityRole="button"
            accessibilityState={{ expanded: nearbyOpen }}
            onPress={() => setNearbyOpen((v) => !v)}
            style={[styles.toggleBtn, styles.touchTarget]}
          >
            <Icon name={nearbyOpen ? "chevron-down" : "chevron-forward"} size={14} color={colors.textSecondary} />
            <Text variant="caption" weight="600" tone="secondary">
              {`${contextCount} nearby ${contextCount === 1 ? "message" : "messages"}`}
            </Text>
          </Pressable>
        ) : null}
      </View>

      {error ? (
        <Text accessibilityLiveRegion="assertive" variant="caption" tone="danger">
          {error}
        </Text>
      ) : null}

      <View style={[styles.actions, { borderTopColor: colors.border }]}>
        {!resolving ? (
          <View style={[styles.row, { gap: spacing.xs }]}>
            {onJumpToMessage ? (
              <Pressable
                testID={`incident-jump-source-${block.reportId}`}
                accessibilityRole="button"
                onPress={() => onJumpToMessage(block.source.roomId, block.source.messageId)}
                style={[styles.textAction, styles.touchTarget]}
              >
                <Text variant="caption" weight="600" style={{ color: colors.accent }}>
                  Go to message
                </Text>
              </Pressable>
            ) : null}
            <View style={styles.actionRight}>
              {block.status === "open" ? (
                <Button
                  label="Pick up"
                  variant="secondary"
                  loading={busy === "investigating"}
                  disabled={busy !== null}
                  onPress={() => {
                    transition("investigating").catch(() => undefined);
                  }}
                />
              ) : null}
              {block.status !== "resolved" ? (
                <Button label="Resolve" disabled={busy !== null} onPress={() => setResolving(true)} />
              ) : onReportAgain ? (
                <Button label="Report again" variant="secondary" onPress={() => onReportAgain(block)} />
              ) : null}
            </View>
          </View>
        ) : (
          <View style={{ gap: spacing.xs }}>
            <Text variant="caption" tone="tertiary">
              This line shows on the card
            </Text>
            <TextInput
              value={resolutionText}
              maxLength={280}
              accessibilityLabel="What changed? (optional)"
              onChangeText={(t) => setResolutionText(Array.from(t).slice(0, 280).join(""))}
              placeholder="What changed? (optional)"
              placeholderTextColor={colors.textTertiary}
              style={[
                styles.input,
                { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
              ]}
            />
            <View style={[styles.row, { justifyContent: "flex-end", gap: spacing.xs }]}>
              <Button label="Cancel" variant="plain" disabled={busy !== null} onPress={() => setResolving(false)} />
              <Button
                label="Mark as resolved"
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
    </View>
  );
}

const styles = StyleSheet.create({
  card: { borderWidth: StyleSheet.hairlineWidth, width: "100%" },
  row: { flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: 6 },
  flex: { flex: 1 },
  authorLabel: { flexShrink: 1 },
  badge: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 8,
    paddingVertical: 2,
  },
  statusDot: { width: 7, height: 7, borderRadius: 3.5 },
  guestBadge: { borderRadius: 999, borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 6, paddingVertical: 1 },
  contextList: { gap: 4, paddingBottom: 6 },
  excerptBox: { borderWidth: StyleSheet.hairlineWidth, gap: 4 },
  resolutionBox: {},
  summaryGrid: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  summaryItem: { paddingHorizontal: 8, paddingVertical: 5, gap: 1, minWidth: 72 },
  details: { borderWidth: StyleSheet.hairlineWidth, gap: 4 },
  detailRow: { flexDirection: "row", alignItems: "flex-start", gap: 8 },
  detailLabel: { width: 88 },
  togglesRow: { flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: 16 },
  toggleBtn: { flexDirection: "row", alignItems: "center", gap: 5 },
  touchTarget: { minHeight: 44, justifyContent: "center" },
  textAction: { paddingHorizontal: 4 },
  actionRight: { flexDirection: "row", alignItems: "center", gap: 6, marginLeft: "auto", flexWrap: "wrap" },
  actions: { borderTopWidth: StyleSheet.hairlineWidth, paddingTop: 4 },
  input: { borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 10, paddingVertical: 10, fontSize: 14, minHeight: 44 },
});
