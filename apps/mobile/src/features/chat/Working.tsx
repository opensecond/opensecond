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
import { monoFont, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { HelperChip, PhaseWord } from "./AgentMarks";
import { helperIdentity, helperStatusWord, phaseWord } from "./agentSurfaces";
import { chatCardSurface, chatInk } from "./chatCard";
import { groupGlyph, groupMeta, resolveActivityGroups, stepMark, stepSpoken, stepsWord, visibleTrailSteps } from "./liveSteps";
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
 * The working turn: one phase word beside the dotted live mark (no timer), helper chips (hue disc + glyph + a plain
 * status word), and a fold line ("› Read the billing docs · 6 steps") that opens the work as the frames' monospace tool
 * card; it pre-folds as reply text starts streaming.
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
  const theme = useTheme();
  const { spacing, colors } = theme;
  const ink = chatInk(theme);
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

  // The fold line under the phase: what the turn did so far, the newest finished piece of it named.
  const lastDone = activityGroups.findLast((g) => stepMark({ status: g.status }) === "done")?.summary;
  const foldWords = badgeText !== null && lastDone && activityGroups.length > 0 ? `${lastDone} · ${badgeText}` : badgeText;

  return (
    <Animated.View layout={reduced ? undefined : LinearTransition.duration(160)} style={{ paddingVertical: spacing.xs, gap: 6 }}>
      <PhaseWord label={label} agent={agent} />

      {subagents.length > 0 ? (
        <View testID="working-helpers" style={[styles.wrap, { columnGap: spacing.lg, rowGap: spacing.sm }]}>
          {subagents.map((sub) => {
            const id = helperIdentity(sub.id);
            return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub.status)} />;
          })}
        </View>
      ) : null}

      {canExpand && foldWords !== null ? (
        <Pressable
          testID="working-fold"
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
          style={styles.fold}
        >
          <Icon name={expanded ? "chevron-down" : "chevron-forward"} size={14} color={colors.textTertiary} weight="bold" />
          <Text numberOfLines={1} style={[styles.foldWords, { color: colors.textTertiary }]}>
            {foldWords}
          </Text>
        </Pressable>
      ) : null}

      {expanded && canExpand ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(150)} style={{ gap: 8 }}>
          {hasThinkingBody ? (
            <View style={{ backgroundColor: ink.card2, borderRadius: 14, paddingHorizontal: 12, paddingVertical: 8 }}>
              <Text variant="caption" tone="secondary">
                {thinking}
              </Text>
            </View>
          ) : null}
          {activityGroups.length > 0 ? <ToolLines groups={activityGroups} stepById={stepById} reduced={reduced} /> : null}
        </Animated.View>
      ) : null}
    </Animated.View>
  );
}

/** The turn's work as the frames' tool card: one monospace line per piece of work, hairlines between, on a card. */
export function ToolLines({
  groups,
  stepById,
  reduced,
}: {
  groups: readonly LiveActivityGroup[];
  stepById: ReadonlyMap<string, LiveStep>;
  reduced: boolean;
}) {
  const theme = useTheme();
  return (
    <View testID="working-tools" accessibilityRole="list" style={[chatCardSurface(theme, 20), styles.tools]}>
      {groups.map((group, i) => (
        <GroupRow key={group.id} group={group} stepById={stepById} reduced={reduced} first={i === 0} />
      ))}
    </View>
  );
}

/**
 * One grouped piece of work as a tool line: its glyph, what it did in monospace, and at its right how it went ("+64 −12",
 * "exit 0" in green, "Running…"); its steps behind a tap when it holds several.
 */
export function GroupRow({
  group,
  stepById,
  reduced,
  first = true,
}: {
  group: LiveActivityGroup;
  stepById: ReadonlyMap<string, LiveStep>;
  reduced: boolean;
  /** The card's first line has no hairline above it. */
  first?: boolean;
}) {
  const theme = useTheme();
  const { colors } = theme;
  const ink = chatInk(theme);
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

  const metaStyle = useAnimatedStyle(() => ({ opacity: pulse.value }));
  const childSteps = (group.stepIds ?? []).map((id) => stepById.get(id)).filter((s): s is LiveStep => s !== undefined);
  const firstStep = childSteps[0];
  const singleSubline = group.count <= 1 ? stepDetailSubline(firstStep?.detail) : null;
  const multiExpandable = group.count > 1 && childSteps.length > 0;
  const meta = groupMeta(group, childSteps);
  const metaColor = meta?.tone === "ok" ? colors.statusSuccess : meta?.tone === "danger" ? colors.danger : colors.textTertiary;

  return (
    <View style={[!first && { borderTopWidth: 1, borderTopColor: ink.line }]}>
      <Pressable
        disabled={!multiExpandable}
        onPress={() => {
          selectionFeedback();
          setOpen((was) => !was);
        }}
        style={styles.toolLine}
        accessible
        accessibilityLabel={stepSpoken({ label: group.summary, status: group.status })}
      >
        <Icon name={groupGlyph(group.kind)} size={17} color={colors.textTertiary} />
        <View style={styles.shrinkFill}>
          <Text numberOfLines={1} style={[styles.mono, { color: mark === "failed" ? colors.danger : colors.text }]}>
            {group.summary}
          </Text>
          {singleSubline ? (
            <Text numberOfLines={1} style={[styles.monoSub, { color: colors.textTertiary }]}>
              {singleSubline}
            </Text>
          ) : null}
        </View>
        {meta ? (
          <Animated.View style={mark === "running" ? metaStyle : undefined}>
            <Text style={[styles.meta, { color: metaColor }]}>{meta.text}</Text>
          </Animated.View>
        ) : null}
        {multiExpandable ? <Icon name={open ? "chevron-down" : "chevron-forward"} size={12} color={colors.textTertiary} /> : null}
      </Pressable>

      {open && multiExpandable ? (
        <View style={styles.children}>
          {childSteps.map((step) => (
            <Text key={step.id} numberOfLines={1} style={[styles.monoSub, { color: colors.textTertiary }]}>
              · {step.label}
            </Text>
          ))}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  // The frames' fold line: a small chevron and the faint words of what it did.
  fold: { flexDirection: "row", alignItems: "center", gap: 5, alignSelf: "flex-start", maxWidth: "100%", paddingHorizontal: 4 },
  foldWords: { flexShrink: 1, fontSize: 14.5, lineHeight: 19 },
  tools: { paddingHorizontal: 16 },
  toolLine: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 47, paddingVertical: 6 },
  shrinkFill: { flex: 1, minWidth: 0 },
  mono: { fontFamily: monoFont, fontSize: 13.5, lineHeight: 18, letterSpacing: -0.27 },
  monoSub: { fontFamily: monoFont, fontSize: 12, lineHeight: 16 },
  meta: { fontFamily: monoFont, fontSize: 13, lineHeight: 17 },
  children: { paddingLeft: 28, paddingBottom: 8, gap: 2 },
});
