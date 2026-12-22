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
  onHeightChange?: (height: number) => void;
}

/**
 * Compact floating pill strip under the header inside a Thread second-screen:
 * status badge, Plan ring pill (opens checklist sheet), Outputs & Details pill,
 * and Live Screen pill when a browser handoff or Cloud VM display is active.
 */
export function ThreadPillBar({ summary, onOpenPlan, onOpenOutputs, onOpenLiveScreen, onHeightChange }: ThreadPillBarProps) {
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
  pressed: {
    opacity: 0.7,
  },
});
