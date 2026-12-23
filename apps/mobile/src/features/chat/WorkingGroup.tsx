import * as Haptics from "expo-haptics";
import { useEffect, useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, LinearTransition, useReducedMotion } from "react-native-reanimated";
import { inBackground } from "@/log";
import type { TurnOutcome } from "@/state/live";
import { MOTION, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { AgentEmblem, HelperChip, OverflowFace, StackedFace, TypingDots } from "./AgentMarks";
import { helperIdentity, helperStatusWord } from "./agentSurfaces";
import { resolveActivityGroups, visibleTrailSteps } from "./liveSteps";
import { ToolLines } from "./Working";
import {
  LONG_TURN_MS,
  TOOL_HINT_DELAY_MS,
  TYPING_DEBOUNCE_MS,
  groupSpoken,
  groupStepCount,
  stackedFaces,
  toolHintFor,
  turnPhase,
  typingCaption,
  type WorkingTurn,
} from "./workingTurns";

const FACE = 24;

function selectionFeedback() {
  if (Platform.OS === "ios" || Platform.OS === "android") {
    inBackground(Haptics.selectionAsync(), "WorkingGroup: haptics");
  }
}

function earliestStartMs(turns: readonly WorkingTurn[]): number | null {
  let min = Infinity;
  for (const t of turns) {
    if (!t.startedAt) continue;
    const ms = Date.parse(t.startedAt);
    if (Number.isFinite(ms) && ms < min) min = ms;
  }
  return Number.isFinite(min) ? min : null;
}

function formatElapsed(startMs: number, nowMs: number): string {
  const secs = Math.max(0, Math.floor((nowMs - startMs) / 1000));
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  return `${mins}m ${String(secs % 60).padStart(2, "0")}s`;
}

/**
 * Room-chat live turn renderer (Phase 1 client-buffered): renders all active turns inside the calm
 * WhatsApp-style typing bubble instead of streaming characters mid-word.
 */
export function LiveTurns({
  turns,
}: {
  turns: { streaming: readonly WorkingTurn[]; waiting: readonly WorkingTurn[] };
  onLink?: (url: string) => void;
}) {
  const all = [...turns.streaming, ...turns.waiting];
  if (all.length === 0) return null;
  return <WorkingGroup turns={all} />;
}

/**
 * WhatsApp-group style typing bubble:
 * - 150ms debounce from `startedAt` prevents flicker on instant replies.
 * - Single avatar or overlapping Eclipse-Cut stack (max 3 + `+N`).
 * - Plain muted tool hint after >3s (no shimmer wipe).
 * - Elapsed `tabular-nums` + "Working in background — safe to leave" after >20s (aligned with `liveActivity.ts`).
 */
export function WorkingGroup({ turns, defaultExpanded = false }: { turns: readonly WorkingTurn[]; defaultExpanded?: boolean }) {
  const { colors, spacing } = useTheme();
  const reduced = useReducedMotion();
  const [expanded, setExpanded] = useState(defaultExpanded);
  const startMs = useMemo(() => earliestStartMs(turns), [turns]);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const visible = startMs === null || Math.max(0, nowMs - startMs) >= TYPING_DEBOUNCE_MS;

  const isLong = startMs !== null && nowMs >= startMs + LONG_TURN_MS;
  useEffect(() => {
    if (turns.length === 0 || startMs === null) return undefined;
    const elapsed = Math.max(0, Date.now() - startMs);
    const timers: ReturnType<typeof setTimeout>[] = [];
    if (elapsed < TYPING_DEBOUNCE_MS) {
      timers.push(setTimeout(() => setNowMs(Date.now()), TYPING_DEBOUNCE_MS - elapsed));
    }
    if (elapsed < TOOL_HINT_DELAY_MS) {
      timers.push(setTimeout(() => setNowMs(Date.now()), TOOL_HINT_DELAY_MS - elapsed + 20));
    }
    if (elapsed < LONG_TURN_MS) {
      timers.push(setTimeout(() => setNowMs(Date.now()), LONG_TURN_MS - elapsed + 20));
    }
    const interval = isLong ? setInterval(() => setNowMs(Date.now()), 1000) : null;
    return () => {
      timers.forEach(clearTimeout);
      if (interval) clearInterval(interval);
    };
  }, [startMs, turns.length, isLong]);

  if (turns.length === 0 || !visible) return null;

  const names = turns.map((t) => t.agent.name);
  const { shown, overflow } = stackedFaces(turns);
  const steps = groupStepCount(turns);
  const caption = typingCaption(names);
  const elapsedMs = startMs === null ? 0 : Math.max(0, nowMs - startMs);
  const showToolHint = elapsedMs >= TOOL_HINT_DELAY_MS;
  const showLongCue = elapsedMs >= LONG_TURN_MS;
  const hint = showToolHint ? (turns.map((t) => toolHintFor(t)).find((h): h is string => Boolean(h)) ?? null) : null;
  const hasDrawerContent = turns.some(
    (t) => resolveActivityGroups(t.groups, t.steps).length > 0 || (t.thinking?.trim() ?? "") !== "" || t.subagents.length > 0,
  );
  const layoutAnim = !reduced && typeof LinearTransition?.duration === "function" ? LinearTransition.duration(MOTION.base) : undefined;
  const enterAnim = !reduced && typeof FadeIn?.duration === "function" ? FadeIn.duration(MOTION.fast) : undefined;

  return (
    <Animated.View testID="working-group" layout={layoutAnim} entering={enterAnim} style={styles.group}>
      <View style={styles.row}>
        <View testID="working-group-faces" style={styles.faces}>
          {shown.map((t, i) => (
            <StackedFace key={t.key} id={t.agent.id} name={t.agent.name} size={FACE} first={i === 0} />
          ))}
          {overflow > 0 ? <OverflowFace count={overflow} size={FACE} /> : null}
        </View>
        <View style={styles.bubbleCol}>
          <Pressable
            testID="working-group-pill"
            disabled={!hasDrawerContent}
            onPress={() => {
              selectionFeedback();
              setExpanded((was) => !was);
            }}
            accessibilityRole={hasDrawerContent ? "button" : "text"}
            accessibilityLabel={hasDrawerContent ? groupSpoken(names, expanded) : caption}
            accessibilityState={hasDrawerContent ? { expanded } : undefined}
            accessibilityLiveRegion="polite"
            style={({ pressed }) => [
              styles.bubble,
              {
                backgroundColor: colors.surfaceRaised,
                borderColor: colors.border,
                opacity: pressed && hasDrawerContent ? 0.78 : 1,
              },
            ]}
          >
            <View style={styles.dotsRow}>
              <TypingDots />
              {steps > 0 ? (
                <Text testID="working-group-steps" variant="caption" tone="tertiary" style={styles.tabular}>
                  {`· ${steps}`}
                </Text>
              ) : null}
              {hasDrawerContent ? <Icon name={expanded ? "chevron-up" : "chevron-down"} size={12} color={colors.textTertiary} /> : null}
            </View>
            {hint ? (
              <Text testID="working-group-hint" variant="caption" tone="secondary" numberOfLines={1}>
                {hint}
              </Text>
            ) : null}
          </Pressable>
          <View style={styles.captionRow}>
            <Text testID="working-group-label" variant="caption" tone="tertiary" numberOfLines={1}>
              {caption}
            </Text>
            {showLongCue && startMs !== null ? (
              <Text testID="working-group-long-cue" variant="caption" tone="tertiary" style={styles.tabular}>
                {`· ${formatElapsed(startMs, nowMs)} · Working in background — safe to leave`}
              </Text>
            ) : null}
          </View>
        </View>
      </View>

      {expanded && hasDrawerContent ? (
        <Animated.View
          testID="working-group-drawer"
          entering={enterAnim}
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

/** In-place outcome caption for Stopped (optional partial draft >40 chars) and Error/Timeout with Retry. */
export function TurnOutcomeRow({ outcome, onRetry, onDismiss }: { outcome: TurnOutcome; onRetry?: () => void; onDismiss?: () => void }) {
  const { colors, spacing } = useTheme();
  const [showDraft, setShowDraft] = useState(false);

  if (outcome.kind === "stopped") {
    const hasDraft = outcome.partialText.trim().length > 40;
    return (
      <View testID="turn-outcome-stopped" style={styles.stoppedWrap}>
        <View style={[styles.stoppedPill, { backgroundColor: colors.surfaceRaised, borderColor: colors.border }]}>
          <Icon name="stop" size={10} color={colors.textTertiary} weight="fill" />
          <Text variant="caption" tone="secondary">
            Stopped by you
          </Text>
        </View>
        {hasDraft ? (
          <Pressable testID="toggle-partial-draft" onPress={() => setShowDraft((v) => !v)} accessibilityRole="button">
            <Text variant="caption" tone="tertiary">
              {showDraft ? "Hide partial draft" : "Show partial draft"}
            </Text>
          </Pressable>
        ) : null}
        {showDraft && hasDraft ? (
          <View
            testID="partial-draft-content"
            style={[styles.draftBox, { backgroundColor: colors.surfaceRaised, borderColor: colors.border }]}
          >
            <Text variant="footnote" tone="secondary">
              {outcome.partialText}
            </Text>
          </View>
        ) : null}
      </View>
    );
  }

  const who = outcome.agentName?.trim() || "Assistant";
  return (
    <View
      testID="turn-outcome-failed"
      style={[
        styles.errorCard,
        {
          backgroundColor: colors.statusErrorBg ?? colors.surfaceRaised,
          borderColor: colors.danger,
          gap: spacing.sm,
        },
      ]}
    >
      <AgentEmblem id={outcome.agentId ?? "main"} name={who} size={22} />
      <View style={styles.errorText}>
        <Text variant="footnote" weight="600">
          {`${who} couldn't finish`}
        </Text>
        <Text variant="caption" tone="danger">
          {outcome.detail ?? "request timed out"}
        </Text>
      </View>
      {onRetry ? (
        <Pressable
          testID="turn-outcome-retry"
          onPress={onRetry}
          accessibilityRole="button"
          accessibilityLabel="Retry message"
          style={({ pressed }) => [
            styles.retryBtn,
            { backgroundColor: colors.surface, borderColor: colors.border, opacity: pressed ? 0.7 : 1 },
          ]}
        >
          <Text variant="caption" weight="600">
            Retry
          </Text>
        </Pressable>
      ) : null}
      {onDismiss ? (
        <Pressable onPress={onDismiss} hitSlop={8} accessibilityRole="button" accessibilityLabel="Dismiss">
          <Icon name="close" size={16} color={colors.textTertiary} />
        </Pressable>
      ) : null}
    </View>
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
      {groups.length > 0 ? <ToolLines groups={groups} stepById={stepById} reduced={reduced} /> : null}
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
  row: { flexDirection: "row", alignItems: "flex-end", gap: 8, maxWidth: "100%" },
  faces: { flexDirection: "row", alignItems: "center", paddingBottom: 2 },
  bubbleCol: { flexShrink: 1, minWidth: 0, gap: 4 },
  bubble: {
    alignSelf: "flex-start",
    maxWidth: "100%",
    minHeight: 34,
    borderRadius: 18,
    borderBottomLeftRadius: 6,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 13,
    paddingVertical: 8,
    gap: 3,
  },
  dotsRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  captionRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 4, paddingHorizontal: 4 },
  label: { flexShrink: 1, minWidth: 0 },
  tabular: { fontVariant: ["tabular-nums"] },
  drawer: { borderLeftWidth: StyleSheet.hairlineWidth, paddingVertical: 2 },
  wrap: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  stoppedWrap: { alignItems: "center", gap: 6, paddingVertical: 6 },
  stoppedPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    paddingVertical: 5,
  },
  draftBox: {
    alignSelf: "stretch",
    borderRadius: 12,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
  errorCard: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "flex-start",
    maxWidth: "92%",
    borderRadius: 16,
    borderWidth: 1,
    paddingHorizontal: 12,
    paddingVertical: 10,
  },
  errorText: { flex: 1, minWidth: 0, gap: 1 },
  retryBtn: {
    height: 30,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    alignItems: "center",
    justifyContent: "center",
  },
});
