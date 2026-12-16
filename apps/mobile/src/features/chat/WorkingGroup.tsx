import * as Haptics from "expo-haptics";
import { useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, LinearTransition, useReducedMotion } from "react-native-reanimated";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { AgentEmblem, HelperChip, OverflowFace, StackedFace, TypingDots } from "./AgentMarks";
import { helperIdentity, helperStatusWord } from "./agentSurfaces";
import { resolveActivityGroups, visibleTrailSteps } from "./liveSteps";
import { StreamingBubble } from "./StreamingBubble";
import { GroupRow, Working } from "./Working";
import { groupNames, groupSpoken, groupStepCount, stackedFaces, turnPhase, type WorkingTurn } from "./workingTurns";

const FACE = 24;

function selectionFeedback() {
  if (Platform.OS === "ios" || Platform.OS === "android") {
    inBackground(Haptics.selectionAsync(), "WorkingGroup: haptics");
  }
}

/**
 * The Channel's live turns: each Agent already streaming its reply in its own attributed row with the words as they
 * come, then everyone still working before a word together in one pill under them.
 */
export function LiveTurns({
  turns,
  onLink,
}: {
  turns: { streaming: readonly WorkingTurn[]; waiting: readonly WorkingTurn[] };
  onLink: (url: string) => void;
}) {
  const { spacing } = useTheme();
  return (
    <View style={{ gap: spacing.xs }}>
      {turns.streaming.map((turn) => (
        <View key={turn.key} testID="live-streaming-turn" style={{ gap: spacing.xs }}>
          <Working
            doing={turn.doing}
            doingSeq={turn.doingSeq}
            steps={turn.steps}
            groups={turn.groups}
            subagents={turn.subagents}
            thinking={turn.thinking}
            thinkingHeading={turn.thinkingHeading}
            startedAt={turn.startedAt}
            turnId={turn.turnId}
            hasStreamText
            agent={turn.agent}
          />
          <StreamingBubble text={turn.text} turnId={turn.turnId} onLink={onLink} />
        </View>
      ))}
      <WorkingGroup turns={turns.waiting} />
    </View>
  );
}

/**
 * Every Agent working in the Channel before a word of its reply: one compact row, left-aligned and sized to its
 * content. Their faces overlap at the left (up to three, then `+N`), and one quiet pill beside them holds the typing
 * dots and who is working (`Your assistant · Thinking`, `Research Analyst & Release Ops`). A tap opens a drawer with
 * each Agent's phase, notes, steps and helpers.
 */
export function WorkingGroup({ turns, defaultExpanded = false }: { turns: readonly WorkingTurn[]; defaultExpanded?: boolean }) {
  const { colors, spacing } = useTheme();
  const reduced = useReducedMotion();
  const [expanded, setExpanded] = useState(defaultExpanded);
  const names = turns.map((t) => t.agent.name);
  const { shown, overflow } = stackedFaces(turns);
  const steps = groupStepCount(turns);
  const only = turns.length === 1 ? turns[0] : undefined;

  if (turns.length === 0) return null;
  return (
    <Animated.View testID="working-group" layout={reduced ? undefined : LinearTransition.duration(160)} style={styles.group}>
      <Pressable
        testID="working-group-pill"
        onPress={() => {
          selectionFeedback();
          setExpanded((was) => !was);
        }}
        accessibilityRole="button"
        accessibilityLabel={groupSpoken(names, expanded)}
        accessibilityState={{ expanded }}
        accessibilityLiveRegion="polite"
        style={({ pressed }) => [styles.row, { opacity: pressed ? 0.72 : 1 }]}
      >
        <View testID="working-group-faces" style={styles.faces}>
          {shown.map((t, i) => (
            <StackedFace key={t.key} id={t.agent.id} name={t.agent.name} size={FACE} first={i === 0} />
          ))}
          {overflow > 0 ? <OverflowFace count={overflow} size={FACE} /> : null}
        </View>
        <View style={[styles.pill, { backgroundColor: colors.surfaceRaised, borderColor: colors.border }]}>
          <TypingDots />
          <Text testID="working-group-label" variant="footnote" numberOfLines={1} style={styles.label}>
            {only ? (
              <>
                <Text variant="footnote" weight="600">
                  {only.agent.name}
                </Text>
                <Text variant="footnote" tone="tertiary">
                  {" · "}
                </Text>
                <Text variant="footnote" tone="secondary">
                  {turnPhase(only)}
                </Text>
              </>
            ) : (
              <Text variant="footnote" weight="600">
                {groupNames(names)}
              </Text>
            )}
          </Text>
          {steps > 0 ? (
            <Text testID="working-group-steps" variant="footnote" tone="tertiary" style={styles.tabular}>
              · {steps}
            </Text>
          ) : null}
          <Icon name={expanded ? "chevron-up" : "chevron-down"} size={12} color={colors.textTertiary} />
        </View>
      </Pressable>

      {expanded ? (
        <Animated.View
          testID="working-group-drawer"
          entering={reduced ? undefined : FadeIn.duration(150)}
          style={[styles.drawer, { borderLeftColor: colors.border, marginLeft: FACE / 2 + 2, paddingLeft: spacing.md, gap: spacing.md }]}
          accessibilityRole="list"
        >
          {turns.map((turn) => (
            <AgentWork key={turn.key} turn={turn} reduced={reduced} />
          ))}
        </Animated.View>
      ) : null}
    </Animated.View>
  );
}

/** One working Agent in the drawer: its emblem, `Name · phase`, its notes, its steps and its helpers. */
function AgentWork({ turn, reduced }: { turn: WorkingTurn; reduced: boolean }) {
  const { colors, spacing, radius } = useTheme();
  const groups = useMemo(() => resolveActivityGroups(turn.groups, turn.steps), [turn.groups, turn.steps]);
  const stepById = useMemo(() => new Map(visibleTrailSteps(turn.steps).map((s) => [s.id, s])), [turn.steps]);
  const thinking = turn.thinking?.trim() ?? "";
  return (
    <View testID={`working-group-agent-${turn.agent.id}`} style={{ gap: 6 }}>
      <View style={[styles.row, { gap: spacing.sm }]}>
        <AgentEmblem id={turn.agent.id} name={turn.agent.name} size={18} />
        <Text variant="footnote" numberOfLines={1} style={styles.label}>
          <Text variant="footnote" weight="600">
            {turn.agent.name}
          </Text>
          <Text variant="footnote" tone="tertiary">
            {" · "}
          </Text>
          <Text variant="footnote" tone="secondary">
            {turnPhase(turn)}
          </Text>
        </Text>
      </View>
      {thinking !== "" ? (
        <View style={{ backgroundColor: colors.surfaceRaised, borderRadius: radius.sm, paddingHorizontal: spacing.sm, paddingVertical: 6 }}>
          <Text variant="caption" tone="secondary" numberOfLines={2}>
            {thinking}
          </Text>
        </View>
      ) : null}
      {groups.map((group) => (
        <GroupRow key={group.id} group={group} stepById={stepById} reduced={reduced} />
      ))}
      {turn.subagents.length > 0 ? (
        <View style={[styles.wrap, { columnGap: spacing.lg, rowGap: spacing.sm }]}>
          {turn.subagents.map((sub) => {
            const id = helperIdentity(sub.id);
            return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub.status)} />;
          })}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  group: { alignSelf: "flex-start", maxWidth: "100%", paddingVertical: 4, gap: 8 },
  row: { flexDirection: "row", alignItems: "center", gap: 8, maxWidth: "100%" },
  faces: { flexDirection: "row", alignItems: "center" },
  pill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    flexShrink: 1,
    minWidth: 0,
    minHeight: 32,
    borderRadius: 18,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    paddingVertical: 6,
  },
  label: { flexShrink: 1, minWidth: 0 },
  tabular: { fontVariant: ["tabular-nums"] },
  drawer: { borderLeftWidth: StyleSheet.hairlineWidth, paddingVertical: 2 },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
});
