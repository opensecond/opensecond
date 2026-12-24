import { useEffect } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import Animated, { LinearTransition, useReducedMotion } from "react-native-reanimated";
import Svg, { Circle } from "react-native-svg";
import { CircularProgressRing } from "@/features/tasks/CircularProgressRing";
import { resolveThreadPhase, ringState, type ThreadPhase } from "@/features/tasks/threadState";
import { MOTION, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { formatWaitingSince } from "./decisionCards";
import type { ThreadPillSummary } from "./threadSecondScreen";

export interface ThreadPillBarProps {
  summary: ThreadPillSummary;
  onOpenPlan: () => void;
  onOpenOutputs: () => void;
  onOpenLiveScreen: () => void;
  onOpenAssignee?: () => void;
  onHeightChange?: (height: number) => void;
}

function phasePalette(phase: ThreadPhase, dark: boolean): { bg: string; ink: string; dot: string; border?: string } | null {
  if (phase.kind === "waiting") {
    return {
      bg: dark ? "rgba(255,184,77,0.14)" : "#FFF6E4",
      ink: dark ? "#FFD085" : "#8A5200",
      dot: "#FFB84D",
      border: dark ? "rgba(255,184,77,0.36)" : "rgba(224,148,30,0.40)",
    };
  }
  if (phase.kind === "blocked") {
    return { bg: dark ? "rgba(245,142,126,0.13)" : "#FFF1EE", ink: dark ? "#F8B4A8" : "#8F2F24", dot: dark ? "#F58E7E" : "#C4382A" };
  }
  if (phase.kind === "ci") {
    return { bg: dark ? "#262420" : "#F4EFE6", ink: dark ? "#E5E0D8" : "#3F3A34", dot: dark ? "#E5E0D8" : "#645B50" };
  }
  if (phase.kind === "merging") {
    return { bg: dark ? "rgba(127,211,163,0.12)" : "#ECFBF3", ink: dark ? "#9FE0BB" : "#145E3E", dot: dark ? "#7FD3A3" : "#1F7A4D" };
  }
  if (phase.kind === "running") {
    return { bg: dark ? "rgba(124,196,248,0.13)" : "#EDF7FE", ink: dark ? "#9DD4FC" : "#15528A", dot: dark ? "#7CC4F8" : "#2F7FCB" };
  }
  return null;
}

/**
 * Compact floating pill strip under the header inside a Thread second-screen:
 * quiet phase pill, inline Assignee chip, optional budget pill (only when capped),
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
  const { colors, radius, spacing, scheme } = useTheme();
  const reduced = useReducedMotion();

  useEffect(() => {
    return () => onHeightChange?.(0);
  }, [onHeightChange]);

  const phase = resolveThreadPhase({
    state: summary.state,
    statusLabel: summary.label,
    progressFraction: summary.planTotal > 0 ? summary.planDone / summary.planTotal : undefined,
  });
  const tone = phasePalette(phase, scheme === "dark");
  const statusColor =
    tone?.dot ?? (summary.state === "done" ? colors.done : summary.state === "failed" ? colors.danger : colors.textTertiary);
  const pillLabel = phase.kind === "waiting" ? "Needs you" : tone ? phase.label : summary.label;
  const waitingSinceLabel = phase.kind === "waiting" ? formatWaitingSince(summary.waitingSince) : null;
  const r = 4.5;
  const circ = 2 * Math.PI * r;
  const progress = phase.progress ?? 0.5;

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
        <Animated.View
          testID="thread-status-pill"
          accessible
          accessibilityLabel={waitingSinceLabel ? `Status: ${pillLabel} · ${waitingSinceLabel}` : `Status: ${pillLabel}`}
          layout={reduced ? undefined : LinearTransition.duration(MOTION.base)}
          style={[
            ...pillBase,
            tone && { backgroundColor: tone.bg, borderColor: tone.border ?? "transparent", borderWidth: tone.border ? 1 : 0, height: 26 },
          ]}
        >
          {phase.kind === "ci" ? (
            <Svg width={12} height={12} viewBox="0 0 12 12">
              <Circle cx={6} cy={6} r={r} fill="none" stroke={statusColor} strokeOpacity={0.25} strokeWidth={1.6} />
              <Circle
                cx={6}
                cy={6}
                r={r}
                fill="none"
                stroke={statusColor}
                strokeWidth={1.6}
                strokeLinecap="round"
                strokeDasharray={`${circ.toFixed(2)} ${circ.toFixed(2)}`}
                strokeDashoffset={(circ * (1 - progress)).toFixed(2)}
              />
            </Svg>
          ) : phase.kind === "merging" ? (
            <View style={styles.mergingDots}>
              <View style={[styles.smallDot, { backgroundColor: statusColor }]} />
              <View style={[styles.smallDot, { backgroundColor: statusColor, opacity: 0.6 }]} />
            </View>
          ) : (
            <View style={[styles.dot, { backgroundColor: statusColor }]} />
          )}
          <Text variant="caption" weight="600" style={{ color: tone?.ink ?? colors.text }}>
            {pillLabel}
          </Text>
          {waitingSinceLabel ? (
            <Text variant="caption" weight="500" style={{ color: colors.textSecondary }}>
              {`· ${waitingSinceLabel}`}
            </Text>
          ) : null}
        </Animated.View>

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
  mergingDots: {
    flexDirection: "row",
    alignItems: "center",
    gap: 2,
  },
  smallDot: {
    width: 4.5,
    height: 4.5,
    borderRadius: 2.25,
  },
  tabular: {
    fontVariant: ["tabular-nums"],
  },
  pressed: {
    opacity: 0.7,
  },
});
