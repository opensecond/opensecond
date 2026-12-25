import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import type { OpsReportReceiptBlock } from "@/api";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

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
    let handlePress: (() => void) | undefined;
    let testID = `ops-local-pill-${localEntry.payload.messageId}`;
    let accessibilityLabel: string;
    let showChevron = false;
    let leadingIcon;

    if (localEntry.status === "sending") {
      label = `Sending to #${targetName}`;
      accessibilityLabel = label;
      leadingIcon = <ActivityIndicator size="small" color={colors.textSecondary} style={styles.spinner} />;
    } else if (localEntry.status === "pending") {
      label = serverUnreachable ? "Can't reach your server. It sends when it's back." : "Will send when you're back online";
      accessibilityLabel = label;
      leadingIcon = <Icon name="time-outline" size={13} color={colors.textTertiary} />;
    } else if (localEntry.status === "review") {
      label = "Review before sending";
      handlePress = onOpenReview;
      testID = `ops-review-pill-${localEntry.payload.messageId}`;
      accessibilityLabel = localEntry.payload.reviewMessage ? `${label}. ${localEntry.payload.reviewMessage}` : label;
      showChevron = true;
      leadingIcon = <Icon name="eye-outline" size={13} color={colors.text} />;
    } else {
      label = "Didn't send. Try again";
      handlePress = onRetryLocal;
      testID = `ops-failed-pill-${localEntry.payload.messageId}`;
      accessibilityLabel = label;
      leadingIcon = <Icon name="refresh-outline" size={13} color={colors.danger} />;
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
        {leadingIcon}
        {localEntry.status === "failed" ? (
          <Text variant="caption" tone="danger" numberOfLines={1}>
            {"Didn't send. "}
            <Text variant="caption" weight="600" tone="danger" style={styles.underline}>
              Try again
            </Text>
          </Text>
        ) : (
          <Text
            variant="caption"
            tone={localEntry.status === "review" ? "primary" : "secondary"}
            weight={localEntry.status === "review" ? "600" : "400"}
            numberOfLines={1}
          >
            {label}
          </Text>
        )}
        {showChevron ? <Icon name="chevron-forward" size={12} color={colors.textTertiary} /> : null}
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
  const leadingIcon =
    receipt.status === "resolved" ? (
      <Icon name="checkmark" size={13} color={colors.done} />
    ) : receipt.status === "investigating" ? (
      <View style={[styles.dot, { backgroundColor: colors.accent }]} />
    ) : (
      <Icon name="bug" size={13} color={colors.textSecondary} />
    );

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
      {leadingIcon}
      <Text variant="caption" tone="secondary" numberOfLines={1}>
        {label}
      </Text>
      <Icon name="chevron-forward" size={12} color={colors.textTertiary} />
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
  dot: { width: 7, height: 7, borderRadius: 3.5 },
  spinner: { transform: [{ scale: 0.65 }], marginHorizontal: -3 },
  underline: { textDecorationLine: "underline" },
});
