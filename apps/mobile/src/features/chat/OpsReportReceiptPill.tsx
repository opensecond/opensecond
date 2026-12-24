import { Pressable, StyleSheet, View } from "react-native";
import type { OpsReportReceiptBlock } from "@/api";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { useTheme } from "@/theme";
import { Text } from "@/ui";

export interface OpsReportReceiptPillProps {
  receipt?: OpsReportReceiptBlock | null;
  localEntry?: LocalOpsReportEntry | null;
  serverUnreachable?: boolean;
  align?: "left" | "right";
  onPress?: (roomId: number, messageId: number) => void;
  onOpenReview?: () => void;
  onRetryLocal?: () => void;
}

const PILL_HIT_SLOP = { top: 11, bottom: 11, left: 6, right: 6 } as const;

/** Quiet receipt pill beneath a reported message showing either device-local outbox state or server `#ops` status. */
export function OpsReportReceiptPill({
  receipt,
  localEntry,
  serverUnreachable = false,
  align = "left",
  onPress,
  onOpenReview,
  onRetryLocal,
}: OpsReportReceiptPillProps) {
  const { colors, radius } = useTheme();

  if (localEntry) {
    const targetName = localEntry.payload.targetRoomName || "ops";
    let label: string;
    let dotColor: string;
    let handlePress: (() => void) | undefined;
    let testID = `ops-local-pill-${localEntry.payload.messageId}`;
    let accessibilityLabel: string;

    if (localEntry.status === "sending") {
      label = `Sending to #${targetName}`;
      dotColor = colors.accent;
      accessibilityLabel = label;
    } else if (localEntry.status === "pending") {
      label = serverUnreachable ? "Can't reach your server. It sends when it's back." : "Will send when you're back online";
      dotColor = colors.textTertiary;
      accessibilityLabel = label;
    } else if (localEntry.status === "review") {
      label = "Review before sending";
      dotColor = colors.needsYou;
      handlePress = onOpenReview;
      testID = `ops-review-pill-${localEntry.payload.messageId}`;
      accessibilityLabel = localEntry.payload.reviewMessage ? `${label}. ${localEntry.payload.reviewMessage}` : label;
    } else {
      label = "Didn't send. Try again";
      dotColor = colors.danger;
      handlePress = onRetryLocal;
      testID = `ops-failed-pill-${localEntry.payload.messageId}`;
      accessibilityLabel = label;
    }

    return (
      <Pressable
        testID={testID}
        hitSlop={PILL_HIT_SLOP}
        disabled={!handlePress}
        accessibilityRole={handlePress ? "button" : "text"}
        accessibilityLabel={accessibilityLabel}
        onPress={handlePress}
        style={[
          styles.pill,
          {
            alignSelf: align === "right" ? "flex-end" : "flex-start",
            borderColor: localEntry.status === "review" ? colors.needsYou : localEntry.status === "failed" ? colors.danger : colors.border,
            backgroundColor: colors.surfaceRaised,
            borderRadius: radius.pill ?? 999,
          },
        ]}
      >
        <View style={[styles.dot, { backgroundColor: dotColor }]} />
        <Text variant="caption" tone={localEntry.status === "failed" ? "danger" : "secondary"} numberOfLines={1}>
          {label}
        </Text>
      </Pressable>
    );
  }

  if (!receipt) return null;

  const label =
    receipt.status === "resolved"
      ? `Resolved in #${receipt.targetRoomName}`
      : receipt.status === "investigating"
        ? `Investigating in #${receipt.targetRoomName}`
        : `Reported to #${receipt.targetRoomName}`;
  const dotColor = receipt.status === "resolved" ? colors.done : receipt.status === "investigating" ? colors.accent : colors.needsYou;

  return (
    <Pressable
      testID={`ops-receipt-pill-${receipt.reportId}`}
      hitSlop={PILL_HIT_SLOP}
      accessibilityRole="button"
      accessibilityLabel={receipt.resolution ? `${label}: ${receipt.resolution}` : label}
      onPress={onPress ? () => onPress(receipt.targetRoomId, receipt.reportMessageId) : undefined}
      style={[
        styles.pill,
        {
          alignSelf: align === "right" ? "flex-end" : "flex-start",
          borderColor: colors.border,
          backgroundColor: colors.surfaceRaised,
          borderRadius: radius.pill ?? 999,
        },
      ]}
    >
      <View style={[styles.dot, { backgroundColor: dotColor }]} />
      <Text variant="caption" tone="secondary" numberOfLines={1}>
        {label}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  pill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 8,
    paddingVertical: 3,
    maxWidth: "100%",
  },
  dot: { width: 6, height: 6, borderRadius: 3 },
});
