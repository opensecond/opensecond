import { StyleSheet, View } from "react-native";
import type { GroupEventBlock } from "@/api";
import { useTheme } from "@/theme";
import { Icon, Text, type IconName } from "@/ui";

function eventIcon(kind: GroupEventBlock["kind"]): IconName {
  switch (kind) {
    case "member_added":
      return "person-add-outline";
    case "member_removed":
      return "remove-circle-outline";
    case "lead_changed":
      return "star-outline";
    case "history_sharing_changed":
      return "time-outline";
    case "brief_updated":
      return "create-outline";
    case "mode_changed":
    default:
      return "options-outline";
  }
}

/** Centered in-chat system event pill for `GroupEvent` blocks (no bubble chrome, no "noticed ·" prefix). */
export function GroupEventPill({ block, fallbackText }: { block: GroupEventBlock; fallbackText?: string }) {
  const { colors, scheme, warm } = useTheme();
  const label = block.text.trim() || fallbackText?.trim() || "";
  if (!label) return null;
  const bg = scheme === "dark" ? colors.surfaceL2 : colors.surfaceL1;
  return (
    <View style={styles.wrap}>
      <View
        testID="group-event-pill"
        accessibilityRole="text"
        accessibilityLabel={label}
        style={[
          styles.pill,
          {
            backgroundColor: bg,
            borderColor: scheme === "dark" ? warm.glassEdge : colors.borderLight,
          },
        ]}
      >
        <Icon name={eventIcon(block.kind)} size={13} color={colors.textSecondary} />
        <Text numberOfLines={2} style={[styles.text, { color: colors.textSecondary }]}>
          {label}
        </Text>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: {
    alignItems: "center",
    paddingVertical: 4,
    paddingHorizontal: 12,
  },
  pill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    maxWidth: "92%",
    paddingHorizontal: 12,
    paddingVertical: 5,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  text: {
    fontSize: 12.5,
    lineHeight: 16,
    fontWeight: "500",
    textAlign: "center",
    flexShrink: 1,
  },
});
