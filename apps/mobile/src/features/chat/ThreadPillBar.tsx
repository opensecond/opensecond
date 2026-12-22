import { useEffect } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { CircularProgressRing } from "@/features/tasks/CircularProgressRing";
import { ringState } from "@/features/tasks/threadState";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import type { ThreadPillSummary } from "./threadSecondScreen";

export interface ThreadPillBarProps {
  summary: ThreadPillSummary;
  onOpenPlan: () => void;
  onOpenOutputs: () => void;
  onOpenLiveScreen: () => void;
  onOpenAssignee?: () => void;
  onHeightChange?: (height: number) => void;
}

/**
 * Compact floating pill strip under the header inside a Thread second-screen:
 * status badge, inline Assignee chip, optional budget pill (only when capped),
 * Plan ring pill, Outputs & Details pill, and Live Screen pill when active.
 */
export function ThreadPillBar({
  summary,
  onOpenPlan,
  onOpenOutputs,
  onOpenLiveScreen,
  onOpenAssignee,
  onHeightChange,
}: ThreadPillBarProps) {
  const { colors, radius, spacing } = useTheme();

  useEffect(() => {
    return () => onHeightChange?.(0);
  }, [onHeightChange]);

  const statusColor =
    summary.state === "waiting"
      ? colors.statusWarning
      : summary.state === "running"
        ? colors.working
        : summary.state === "done"
          ? colors.done
          : summary.state === "failed"
            ? colors.danger
            : colors.textTertiary;

  const pillBase = [
    styles.pill,
    {
      backgroundColor: colors.surface,
      borderColor: colors.border,
      borderRadius: radius.pill,
      paddingHorizontal: spacing.sm + 2,
      gap: 6,
    },
  ];

  return (
    <View
      testID="thread-pill-bar"
      onLayout={(e) => onHeightChange?.(e.nativeEvent.layout.height)}
      style={[styles.wrap, { paddingVertical: spacing.xs }]}
    >
      <ScrollView
        horizontal
        showsHorizontalScrollIndicator={false}
        contentContainerStyle={[styles.scroll, { paddingHorizontal: spacing.md, gap: spacing.xs + 2 }]}
      >
        <View
          testID="thread-status-pill"
          accessible
          accessibilityLabel={`Status: ${summary.label}`}
          style={[...pillBase, summary.state === "waiting" && { borderColor: colors.statusWarning }]}
        >
          <View style={[styles.dot, { backgroundColor: statusColor }]} />
          <Text variant="caption" weight="600" style={{ color: summary.state === "waiting" ? colors.needsYou : colors.text }}>
            {summary.label}
          </Text>
        </View>

        {onOpenAssignee ? (
          <Pressable
            testID="thread-assignee-pill"
            onPress={onOpenAssignee}
            accessibilityRole="button"
            accessibilityLabel={`Assigned to ${summary.assigneeLabel}. Tap to reassign.`}
            style={({ pressed }) => [...pillBase, pressed && styles.pressed]}
          >
            <Icon name="person-outline" size={13} color={colors.textSecondary} />
            <Text variant="caption" weight="600" numberOfLines={1}>
              {summary.assigneeLabel}
            </Text>
            <Icon name="chevron-down" size={12} color={colors.textTertiary} />
          </Pressable>
        ) : null}

        {summary.budgetAllocatedCents != null && summary.budgetAllocatedCents > 0 ? (
          <View testID="thread-budget-pill" style={pillBase}>
            <Text variant="caption" tone="secondary" style={styles.tabular}>
              {`$${((summary.budgetSpentCents ?? 0) / 100).toFixed(2)} / $${(summary.budgetAllocatedCents / 100).toFixed(2)}`}
            </Text>
          </View>
        ) : null}

        {summary.showPlan ? (
          <Pressable
            testID="thread-plan-pill"
            onPress={onOpenPlan}
            accessibilityRole="button"
            accessibilityLabel={summary.planTotal > 0 ? `Plan: ${summary.planDone} of ${summary.planTotal} done` : "Plan and progress"}
            style={({ pressed }) => [...pillBase, pressed && styles.pressed]}
          >
            <CircularProgressRing done={summary.planDone} total={summary.planTotal} state={ringState(summary.state)} size={15} />
            <Text variant="caption" weight="600">
              {summary.planTotal > 0 ? `${summary.planDone}/${summary.planTotal}` : "Plan"}
            </Text>
          </Pressable>
        ) : null}

        <Pressable
          testID="thread-outputs-pill"
          onPress={onOpenOutputs}
          accessibilityRole="button"
          accessibilityLabel={summary.outputsCount > 0 ? `Outputs and details, ${summary.outputsCount} items` : "Outputs and details"}
          style={({ pressed }) => [...pillBase, pressed && styles.pressed]}
        >
          <Icon name="document-text-outline" size={14} color={colors.textSecondary} />
          <Text variant="caption" weight="600">
            {summary.outputsCount > 0 ? `Outputs · ${summary.outputsCount}` : "Details"}
          </Text>
        </Pressable>

        {summary.liveScreen ? (
          <Pressable
            testID="thread-live-screen-pill"
            onPress={onOpenLiveScreen}
            accessibilityRole="button"
            accessibilityLabel={`Open ${summary.liveScreen.label}`}
            style={({ pressed }) => [...pillBase, { borderColor: colors.working }, pressed && styles.pressed]}
          >
            <View style={[styles.dot, { backgroundColor: colors.working }]} />
            <Icon name="desktop-outline" size={14} color={colors.working} />
            <Text variant="caption" weight="600" style={{ color: colors.text }}>
              {summary.liveScreen.label}
            </Text>
          </Pressable>
        ) : null}
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: {
    minHeight: 38,
    justifyContent: "center",
  },
  scroll: {
    flexDirection: "row",
    alignItems: "center",
  },
  pill: {
    height: 30,
    flexDirection: "row",
    alignItems: "center",
    borderWidth: StyleSheet.hairlineWidth,
  },
  dot: {
    width: 6,
    height: 6,
    borderRadius: 3,
  },
  tabular: {
    fontVariant: ["tabular-nums"],
  },
  pressed: {
    opacity: 0.7,
  },
});
