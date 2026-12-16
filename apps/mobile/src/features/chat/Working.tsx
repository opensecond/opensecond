import * as Haptics from "expo-haptics";
import { useEffect, useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  FadeIn,
  LinearTransition,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import type { LiveActivityGroup, LiveStep, LiveSubagent } from "@/api";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { HelperChip, PhaseWord } from "./AgentMarks";
import { helperIdentity, helperStatusWord, phaseWord } from "./agentSurfaces";
import { resolveActivityGroups, stepMark, stepSpoken, stepsWord, visibleTrailSteps } from "./liveSteps";
import { stepDetailSubline } from "./trace";

function selectionFeedback() {
  if (Platform.OS === "ios" || Platform.OS === "android") {
    inBackground(Haptics.selectionAsync(), "Working: haptics");
  }
}

export interface WorkingProps {
  doing: string | null;
  doingSeq?: number;
  steps?: readonly LiveStep[];
  groups?: readonly LiveActivityGroup[];
  subagents?: readonly LiveSubagent[];
  thinking?: string | null;
  thinkingHeading?: string | null;
  startedAt?: string | null;
  turnId?: number | null;
  hasStreamText?: boolean;
  /** The Agent whose turn this is: its emblem and name lead the phase word. */
  agent?: { id: string; name: string } | null;
}

/**
 * The working turn: one phase word beside the dotted live mark (no timer), one disclosure for the steps, helper chips
 * (hue disc + glyph + a plain status word), and grouped work activity that pre-folds as reply text starts streaming.
 */
export function Working({
  doing,
  steps = [],
  groups = [],
  subagents = [],
  thinking = null,
  thinkingHeading = null,
  turnId = null,
  hasStreamText = false,
  agent = null,
}: WorkingProps) {
  const { spacing, colors, radius } = useTheme();
  const reduced = useReducedMotion();
  const [foldState, setFoldState] = useState<{
    turnId: number | null | undefined;
    open: boolean;
    pinnedAfterStream: boolean;
  }>({ turnId, open: false, pinnedAfterStream: false });

  const expanded = foldState.turnId === turnId && (!hasStreamText || foldState.pinnedAfterStream) && foldState.open;

  const cleanSteps = useMemo(() => visibleTrailSteps(steps), [steps]);
  const activityGroups = useMemo(() => resolveActivityGroups(groups, steps), [groups, steps]);
  const stepById = useMemo(() => new Map(cleanSteps.map((s) => [s.id, s])), [cleanSteps]);

  const label = phaseWord(doing, thinkingHeading, steps, groups);
  const hasThinkingBody = thinking !== null && thinking.trim() !== "";
  const canExpand = activityGroups.length > 0 || hasThinkingBody;

  const badgeText =
    activityGroups.length > 0
      ? stepsWord(cleanSteps.length > 0 ? cleanSteps.length : activityGroups.length)
      : hasThinkingBody
        ? "Notes"
        : null;

  return (
    <Animated.View layout={reduced ? undefined : LinearTransition.duration(160)} style={{ paddingVertical: spacing.xs, gap: 6 }}>
      <View style={[styles.row, { gap: spacing.sm }]}>
        <View style={[styles.shrink, styles.fill]}>
          <PhaseWord label={label} agent={agent} />
        </View>
        {canExpand && badgeText !== null && (
          <Pressable
            onPress={() => {
              selectionFeedback();
              setFoldState((prev) => {
                const wasOpen = prev.turnId === turnId && (!hasStreamText || prev.pinnedAfterStream) && prev.open;
                return {
                  turnId,
                  open: !wasOpen,
                  pinnedAfterStream: hasStreamText ? true : prev.turnId === turnId && prev.pinnedAfterStream,
                };
              });
            }}
            hitSlop={10}
            accessibilityRole="button"
            accessibilityLabel={`${badgeText}, ${expanded ? "hide details" : "show details"}`}
            accessibilityState={{ expanded }}
            style={[styles.row, { gap: 3 }]}
          >
            <Text variant="footnote" tone="tertiary">
              · {badgeText}
            </Text>
            <Icon name={expanded ? "chevron-down" : "chevron-forward"} size={12} color={colors.textTertiary} />
          </Pressable>
        )}
      </View>

      {subagents.length > 0 ? (
        <View testID="working-helpers" style={[styles.wrap, { columnGap: spacing.lg, rowGap: spacing.sm }]}>
          {subagents.map((sub) => {
            const id = helperIdentity(sub.id);
            return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub.status)} />;
          })}
        </View>
      ) : null}

      {expanded && canExpand ? (
        <Animated.View
          entering={reduced ? undefined : FadeIn.duration(150)}
          style={[
            styles.spineDrawer,
            {
              marginLeft: 8,
              paddingLeft: 10 + spacing.sm,
              borderLeftColor: colors.border,
              gap: 6,
            },
          ]}
          accessibilityRole="list"
        >
          {hasThinkingBody ? (
            <View
              style={{
                backgroundColor: colors.surfaceRaised,
                borderRadius: radius.sm,
                paddingHorizontal: spacing.sm,
                paddingVertical: 6,
              }}
            >
              <Text variant="caption" tone="secondary">
                {thinking}
              </Text>
            </View>
          ) : null}
          {activityGroups.map((group) => (
            <GroupRow key={group.id} group={group} stepById={stepById} reduced={reduced} />
          ))}
        </Animated.View>
      ) : null}
    </Animated.View>
  );
}

/** One grouped piece of work in a drawer: its mark, its summary, and its steps behind a tap when it holds several. */
export function GroupRow({
  group,
  stepById,
  reduced,
}: {
  group: LiveActivityGroup;
  stepById: ReadonlyMap<string, LiveStep>;
  reduced: boolean;
}) {
  const { spacing, colors } = useTheme();
  const [open, setOpen] = useState(false);
  const pulse = useSharedValue(1);
  const mark = stepMark({ status: group.status });

  useEffect(() => {
    if (reduced || mark !== "running") {
      cancelAnimation(pulse);
      pulse.value = 1;
      return;
    }
    pulse.value = withRepeat(
      withSequence(
        withTiming(0.35, { duration: 700, easing: Easing.inOut(Easing.sin) }),
        withTiming(1, { duration: 700, easing: Easing.inOut(Easing.sin) }),
      ),
      -1,
      false,
    );
    return () => cancelAnimation(pulse);
  }, [reduced, mark, pulse]);

  const dotStyle = useAnimatedStyle(() => ({ opacity: pulse.value }));
  const childSteps = (group.stepIds ?? []).map((id) => stepById.get(id)).filter((s): s is LiveStep => s !== undefined);
  const firstStep = childSteps[0];
  const singleSubline = group.count <= 1 ? stepDetailSubline(firstStep?.detail) : null;
  const multiExpandable = group.count > 1 && childSteps.length > 0;

  return (
    <View style={{ gap: 3 }}>
      <Pressable
        disabled={!multiExpandable}
        onPress={() => {
          selectionFeedback();
          setOpen((was) => !was);
        }}
        style={[styles.rowStart, { gap: spacing.sm }]}
        accessible
        accessibilityLabel={stepSpoken({ label: group.summary, status: group.status })}
      >
        <View style={[styles.mark, { paddingTop: 4 }]}>
          {mark === "done" ? (
            <Icon name="checkmark" size={12} color={colors.textTertiary} />
          ) : mark === "failed" ? (
            <Text variant="caption" tone="danger" weight="600">
              !
            </Text>
          ) : (
            <Animated.View style={[styles.dot, { backgroundColor: colors.accent }, dotStyle]} />
          )}
        </View>
        <View style={styles.shrink}>
          <View style={[styles.row, { gap: 4 }]}>
            <Text variant="footnote" tone={mark === "running" ? "secondary" : "tertiary"} numberOfLines={1} style={styles.shrink}>
              {group.summary}
            </Text>
            {multiExpandable ? <Icon name={open ? "chevron-down" : "chevron-forward"} size={11} color={colors.textTertiary} /> : null}
          </View>
          {singleSubline ? (
            <Text variant="caption" tone="tertiary" numberOfLines={1}>
              {singleSubline}
            </Text>
          ) : null}
        </View>
      </Pressable>

      {open && multiExpandable ? (
        <View style={{ paddingLeft: 12 + spacing.sm, gap: 2 }}>
          {childSteps.map((step) => (
            <Text key={step.id} variant="caption" tone="tertiary" numberOfLines={1}>
              · {step.label}
            </Text>
          ))}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  rowStart: { flexDirection: "row", alignItems: "flex-start" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1, minWidth: 0 },
  mark: { width: 12, alignItems: "center", justifyContent: "center" },
  dot: { width: 6, height: 6, borderRadius: 3 },
  spineDrawer: { borderLeftWidth: StyleSheet.hairlineWidth },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
});
