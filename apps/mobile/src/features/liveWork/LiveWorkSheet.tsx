import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { CircularProgressRing } from "@/features/tasks/CircularProgressRing";
import { minTap, useTheme } from "@/theme";
import { Icon, Sheet, Text } from "@/ui";
import { liveWorkLabel, liveWorkLine, type LiveWorkItem } from "./liveWork";

export interface LiveWorkSheetProps {
  visible: boolean;
  items: readonly LiveWorkItem[];
  onClose: () => void;
  /** One tap into the work: its thread, or its task. */
  onOpen: (item: LiveWorkItem) => void;
  onAllActivity: () => void;
  now?: Date;
}

/** The running work across every room, one row each, each opening its thread; "All activity" at its foot. */
export function LiveWorkSheet({ visible, items, onClose, onOpen, onAllActivity, now = new Date() }: LiveWorkSheetProps) {
  const { colors, spacing } = useTheme();
  return (
    <Sheet
      visible={visible}
      title={liveWorkLabel(items) ?? "Nothing running"}
      onClose={onClose}
      right={{ label: "Done", onPress: onClose }}
      maxHeight={0.7}
      footer={
        <Pressable
          testID="live-work-all-activity"
          onPress={onAllActivity}
          accessibilityRole="link"
          hitSlop={8}
          style={[styles.footer, { paddingVertical: spacing.sm }]}
        >
          <Text variant="footnote" tone="secondary">
            All activity →
          </Text>
        </Pressable>
      }
    >
      <ScrollView contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm, gap: spacing.xs }}>
        {items.map((item) => (
          <Pressable
            key={item.key}
            testID={`live-work-row-${item.key}`}
            onPress={() => onOpen(item)}
            accessibilityRole="button"
            accessibilityLabel={`${item.title}${item.roomName ? `, in ${item.roomName}` : ""}`}
            accessibilityHint="Opens its thread"
            style={({ pressed }) => [
              styles.row,
              { gap: spacing.md, paddingVertical: spacing.sm, backgroundColor: pressed ? colors.surfaceRaised : "transparent" },
            ]}
          >
            <CircularProgressRing done={item.planDone ?? 0} total={item.planTotal ?? 0} state="running" size={18} />
            <View style={styles.text}>
              {item.roomName ? (
                <Text variant="caption" tone="tertiary" numberOfLines={1}>
                  {item.roomName}
                </Text>
              ) : null}
              <Text weight="600" numberOfLines={1}>
                {item.title}
              </Text>
              <Text variant="footnote" tone="secondary" numberOfLines={1}>
                {liveWorkLine(item, now)}
              </Text>
            </View>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
        ))}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  row: { minHeight: minTap, flexDirection: "row", alignItems: "center" },
  text: { flex: 1, gap: 1 },
  footer: { alignItems: "center" },
});
