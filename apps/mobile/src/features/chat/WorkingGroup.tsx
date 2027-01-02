import * as Haptics from "expo-haptics";
import { Suspense, useEffect, useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, { Easing, cancelAnimation, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from "react-native-reanimated";
import { inBackground } from "@/log";
import { usePluginEnabled } from "@/plugins/contributions";
import { LazyAgentsLivingHairBot } from "@/plugins/agents/mentionsBridge";
import { isTurnTyping, type TurnOutcome } from "@/state/live";
import { useTheme } from "@/theme";
import { Icon, Text, castRoleFor } from "@/ui";
import { StreamingBubble } from "./StreamingBubble";
import { ThinkingSheet } from "./ThinkingSheet";
import type { CoreThinkingPhase } from "./turnHelpers";
import { CoreThinkingIndicator, CoreTurnBadge } from "./turnMarks";
import { TYPING_DEBOUNCE_MS, stackedFaces, type WorkingTurn } from "./workingTurns";

export const SETTLE_HAPPY_MS = 480;
export const SETTLE_FADE_MS = 200;
export const SETTLE_TOTAL_MS = 680;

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

const NOOP_LINK = () => undefined;

/**
 * Room-chat live turn renderer:
 * - In 1:1 direct chats (`turns.streaming` non-empty), streams assistant reply text live via `StreamingBubble`.
 * - For turns still thinking/tooling and all turns in multi-agent group channels, renders the calm W12.6 Hair Bot
 *   `WorkingGroup` waiting row.
 */
export function LiveTurns({
  turns,
  handedOffId = null,
  paused = false,
  onLink,
}: {
  turns: { streaming: readonly WorkingTurn[]; waiting: readonly WorkingTurn[] };
  handedOffId?: number | null;
  paused?: boolean;
  onLink?: (url: string) => void;
}) {
  if (turns.streaming.length === 0) {
    return <WorkingGroup turns={turns.waiting} handedOffId={handedOffId} paused={paused} />;
  }
  const handleLink = onLink ?? NOOP_LINK;
  return (
    <View style={styles.liveTurnsStack}>
      {turns.streaming.map((t) => (
        <StreamingBubble key={t.key} text={t.text} turnId={t.turnId} onLink={handleLink} />
      ))}
      {turns.waiting.length > 0 ? <WorkingGroup turns={turns.waiting} handedOffId={handedOffId} paused={paused} /> : null}
    </View>
  );
}

/**
 * Inline waiting row:
 * - Renders a lightweight neutral Core thinking indicator when the optional `agents` extension is disabled.
 * - Delegates to the `agents` extension's animated character when enabled.
 * - Tapping opens the Liquid Glass `Thinking` sheet showing ONLY server `thinkingSteps`.
 */
export function WorkingGroup({
  turns,
  handedOffId = null,
  defaultPeekOpen = false,
  paused = false,
}: {
  turns: readonly WorkingTurn[];
  handedOffId?: number | null;
  defaultPeekOpen?: boolean;
  paused?: boolean;
}) {
  const { scheme } = useTheme();
  const agentsEnabled = usePluginEnabled("agents");
  const reduced = useReducedMotion();
  const dark = scheme === "dark";
  const [peekOpen, setPeekOpen] = useState(defaultPeekOpen);
  const [cachedTurns, setCachedTurns] = useState<readonly WorkingTurn[]>(turns);
  const [settling, setSettling] = useState(false);
  const [prevTurns, setPrevTurns] = useState<readonly WorkingTurn[]>(turns);
  const [prevHandedOff, setPrevHandedOff] = useState<number | null>(handedOffId);

  if (turns !== prevTurns || handedOffId !== prevHandedOff) {
    const handoffChanged = handedOffId !== null && handedOffId !== prevHandedOff;
    const becameEmpty = prevTurns.length > 0 && turns.length === 0;
    setPrevTurns(turns);
    setPrevHandedOff(handedOffId);
    if (turns.length > 0) {
      setCachedTurns(turns);
      setSettling(false);
    } else if ((handoffChanged || becameEmpty) && cachedTurns.length > 0) {
      setPeekOpen(false);
      if (reduced) {
        setSettling(false);
        setCachedTurns([]);
      } else {
        setSettling(true);
      }
    }
  }

  const startMs = useMemo(() => earliestStartMs(turns), [turns]);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const visible = settling || startMs === null || Math.max(0, nowMs - startMs) >= TYPING_DEBOUNCE_MS;

  const leaveOpacity = useSharedValue(1);
  const leaveY = useSharedValue(0);
  const leaveScale = useSharedValue(1);

  useEffect(() => {
    if (turns.length > 0) {
      cancelAnimation(leaveOpacity);
      cancelAnimation(leaveY);
      cancelAnimation(leaveScale);
      leaveOpacity.value = 1;
      leaveY.value = 0;
      leaveScale.value = 1;
    }
  }, [leaveOpacity, leaveScale, leaveY, turns.length]);

  useEffect(() => {
    if (!settling) return undefined;
    const fadeTimer = setTimeout(() => {
      leaveOpacity.value = withTiming(0, { duration: SETTLE_FADE_MS, easing: Easing.out(Easing.ease) });
      leaveY.value = withTiming(5, { duration: SETTLE_FADE_MS, easing: Easing.out(Easing.ease) });
      leaveScale.value = withTiming(0.95, { duration: SETTLE_FADE_MS, easing: Easing.out(Easing.ease) });
    }, SETTLE_HAPPY_MS);
    const doneTimer = setTimeout(() => {
      setSettling(false);
      setCachedTurns([]);
    }, SETTLE_TOTAL_MS);
    return () => {
      clearTimeout(fadeTimer);
      clearTimeout(doneTimer);
    };
  }, [leaveOpacity, leaveScale, leaveY, settling]);

  useEffect(() => {
    if (turns.length === 0 || startMs === null) return undefined;
    const elapsed = Math.max(0, Date.now() - startMs);
    if (elapsed >= TYPING_DEBOUNCE_MS) return undefined;
    const timer = setTimeout(() => setNowMs(Date.now()), TYPING_DEBOUNCE_MS - elapsed);
    return () => clearTimeout(timer);
  }, [startMs, turns.length]);

  const wrapStyle = useAnimatedStyle(() => ({
    opacity: leaveOpacity.value,
    transform: [{ translateY: leaveY.value }, { scale: leaveScale.value }],
  }));

  const displayTurns = turns.length > 0 ? turns : settling ? cachedTurns : [];
  if (displayTurns.length === 0 || !visible) return null;

  const { shown, overflow } = stackedFaces(displayTurns);
  const botSize = shown.length >= 3 ? 38 : shown.length === 2 ? 42 : 46;
  const orbSize = botSize;
  const botGap = shown.length >= 3 ? 8 : 10;

  const togglePeek = () => {
    if (settling) return;
    selectionFeedback();
    setPeekOpen((was) => !was);
  };

  return (
    <Animated.View testID="working-group" style={[styles.group, wrapStyle]}>
      <View style={styles.hitRow} accessibilityLiveRegion="polite">
        <Pressable
          testID="waiting-char-trigger"
          onPress={togglePeek}
          accessibilityRole="button"
          accessibilityLabel="Peek at thinking steps"
          style={[styles.charHit, { gap: botGap }]}
        >
          {shown.map((t, i) => {
            const role = castRoleFor({ id: t.agent.id, name: t.agent.name, lead: t.agent.id === "main" });
            const botPhase: CoreThinkingPhase = settling ? "done" : isTurnTyping({ text: t.text }, t.typingState) ? "typing" : "thinking";
            const fallback = (
              <CoreThinkingIndicator
                key={t.agent.id}
                name={t.agent.name}
                phase={botPhase}
                paused={paused || peekOpen}
                testID={`waiting-bot-${t.agent.id}`}
              />
            );
            if (!agentsEnabled) return fallback;
            return (
              <Suspense key={t.agent.id} fallback={fallback}>
                <LazyAgentsLivingHairBot
                  role={role}
                  name={t.agent.name}
                  size={botSize}
                  orbSize={orbSize}
                  index={i}
                  phase={botPhase}
                  paused={paused || peekOpen}
                  showAura={false}
                  testID={`waiting-bot-${t.agent.id}`}
                />
              </Suspense>
            );
          })}
          {overflow > 0 ? (
            <View
              testID="waiting-overflow-badge"
              style={[
                styles.overflowBadge,
                {
                  backgroundColor: dark ? "#282522" : "#F4F0E9",
                  borderColor: dark ? "rgba(255, 248, 238, 0.12)" : "rgba(40, 28, 12, 0.10)",
                },
              ]}
            >
              <Text style={[styles.overflowText, { color: dark ? "#B2ABA1" : "#645B50" }]}>{`+${overflow}`}</Text>
            </View>
          ) : null}
        </Pressable>
      </View>

      <ThinkingSheet visible={peekOpen && !settling} onClose={() => setPeekOpen(false)} turns={displayTurns} />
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
      <CoreTurnBadge id={outcome.agentId ?? "main"} name={who} size={22} />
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

const styles = StyleSheet.create({
  liveTurnsStack: {
    alignSelf: "stretch",
    gap: 8,
  },
  group: {
    alignSelf: "flex-start",
    paddingVertical: 8,
    overflow: "visible",
  },
  hitRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    minHeight: 44,
    overflow: "visible",
  },
  charHit: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    minHeight: 44,
    overflow: "visible",
  },
  overflowBadge: {
    minWidth: 26,
    height: 26,
    borderRadius: 13,
    borderWidth: 1,
    paddingHorizontal: 6,
    alignItems: "center",
    justifyContent: "center",
  },
  overflowText: {
    fontSize: 11.5,
    lineHeight: 14,
    fontWeight: "600",
    fontVariant: ["tabular-nums"],
  },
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
