import { Pressable, StyleSheet, View } from "react-native";
import type { OpsReportReceiptBlock } from "@/api";
import { useTheme } from "@/theme";
import { Text } from "@/ui";

export interface OpsReportReceiptPillProps {
  receipt: OpsReportReceiptBlock;
  align?: "left" | "right";
  onPress?: (roomId: number, messageId: number) => void;
}

/** Quiet receipt pill beneath a reported message jumping directly to its `#ops` tracking card. */
export function OpsReportReceiptPill({ receipt, align = "left", onPress }: OpsReportReceiptPillProps) {
  const { colors, radius } = useTheme();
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
