import * as Haptics from "expo-haptics";
import { useEffect, useId, useMemo, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withDelay,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { inBackground } from "@/log";
import type { TurnOutcome } from "@/state/live";
import { useTheme } from "@/theme";
import { Icon, Text, castRoleFor } from "@/ui";
import { AgentEmblem } from "./AgentMarks";
import { LivingHairBot } from "./LivingHairBot";
import { ThinkingSheet } from "./ThinkingSheet";
import { TYPING_DEBOUNCE_MS, stackedFaces, type WorkingTurn } from "./workingTurns";

export const SETTLE_HAPPY_MS = 360;
export const SETTLE_FADE_MS = 180;
export const SETTLE_TOTAL_MS = 545;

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

function sanitizeId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9_-]/g, "") || "shimmer";
}

function ShimmerDot({ delay, color, reduced }: { delay: number; color: string; reduced: boolean }) {
  const pulse = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(pulse);
      pulse.value = 0;
      return undefined;
    }
    pulse.value = withDelay(
      delay,
      withRepeat(
        withSequence(
          withTiming(1, { duration: 630, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: 630, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: 540 }),
        ),
        -1,
        false,
      ),
    );
    return () => cancelAnimation(pulse);
  }, [delay, pulse, reduced]);

  const style = useAnimatedStyle(() =>
    reduced
      ? { opacity: delay === 0 ? 0.88 : delay === 240 ? 0.58 : 0.32 }
      : { opacity: 0.32 + pulse.value * 0.62, transform: [{ scale: 0.9 + pulse.value * 0.18 }] },
  );

  return <Animated.View style={[styles.shimmerDot, { backgroundColor: color }, style]} />;
}

function ShimmerCapsule({ dark, reduced }: { dark: boolean; reduced: boolean }) {
  const uid = sanitizeId(useId());
  const sweep = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(sweep);
      sweep.value = 0.5;
      return undefined;
    }
    sweep.value = withRepeat(withTiming(1, { duration: 2800, easing: Easing.inOut(Easing.sin) }), -1, false);
    return () => cancelAnimation(sweep);
  }, [reduced, sweep]);

  const sweepStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: 48 - sweep.value * 96 }],
  }));

  const baseBg = dark ? "#1E1C19" : "#FFFFFF";
  const border = dark ? "rgba(255, 184, 77, 0.36)" : "rgba(224, 148, 30, 0.40)";
  const mid1 = dark ? "rgba(255, 184, 77, 0.18)" : "#FFF6E4";
  const mid2 = dark ? "rgba(255, 208, 133, 0.28)" : "#FFE9BE";
  const dotColor = dark ? "#FFD085" : "#8A5200";

  return (
    <View testID="waiting-shimmer-pill" style={[styles.shimmerPill, { backgroundColor: baseBg, borderColor: border }]}>
      <Animated.View pointerEvents="none" style={[styles.shimmerSweep, sweepStyle]}>
        <Svg width={96} height={32} viewBox="0 0 96 32">
          <Defs>
            <LinearGradient id={`${uid}-grad`} x1="0" y1="0" x2="1" y2="0.25">
              <Stop offset="0" stopColor={baseBg} stopOpacity={0} />
              <Stop offset="0.45" stopColor={mid1} stopOpacity={1} />
              <Stop offset="0.58" stopColor={mid2} stopOpacity={1} />
              <Stop offset="1" stopColor={baseBg} stopOpacity={0} />
            </LinearGradient>
          </Defs>
          <Rect x={0} y={0} width={96} height={32} fill={`url(#${uid}-grad)`} />
        </Svg>
      </Animated.View>
      <View style={styles.dotsRow} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
        <ShimmerDot delay={0} color={dotColor} reduced={reduced} />
        <ShimmerDot delay={240} color={dotColor} reduced={reduced} />
        <ShimmerDot delay={480} color={dotColor} reduced={reduced} />
      </View>
    </View>
  );
}

/** Room-chat live turn renderer: calm Hair Bot character(s) beside a text-free warm shimmer capsule. */
export function LiveTurns({
  turns,
  handedOffId = null,
}: {
  turns: { streaming: readonly WorkingTurn[]; waiting: readonly WorkingTurn[] };
  handedOffId?: number | null;
  onLink?: (url: string) => void;
}) {
  const all = [...turns.streaming, ...turns.waiting];
  return <WorkingGroup turns={all} handedOffId={handedOffId} />;
}

/**
 * Calm W12.4/W12.5 inline waiting row:
 * - Official `@opensecond/bot-icons` Hair Bot character(s) with full headroom above `y = -35` (max 3 + `+N`).
 * - Compact, text-free `[• • •]` warm shimmer capsule (`48×32`, `borderRadius: 16`).
 * - Tapping either the character or capsule opens the Liquid Glass `Thinking` sheet showing ONLY server `thinkingSteps`.
 * - Settles with happy `^ ^` eyes + micro-hop (`360ms`) and gentle fade (`180ms`) when the reply arrives.
 */
export function WorkingGroup({
  turns,
  handedOffId = null,
  defaultPeekOpen = false,
}: {
  turns: readonly WorkingTurn[];
  handedOffId?: number | null;
  defaultPeekOpen?: boolean;
}) {
  const { scheme } = useTheme();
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
  const botSize = shown.length >= 3 ? 36 : 38;
  const orbSize = shown.length >= 3 ? 40 : 42;
  const botGap = shown.length >= 3 ? 5 : 7;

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
            return (
              <LivingHairBot
                key={t.key}
                role={role}
                name={t.agent.name}
                size={botSize}
                orbSize={orbSize}
                index={i}
                happy={settling}
                testID={`waiting-bot-${t.agent.id}`}
              />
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

        <Pressable
          testID="waiting-pill-trigger"
          onPress={togglePeek}
          accessibilityRole="button"
          accessibilityLabel="Peek at thinking steps"
          style={({ pressed }) => [styles.pillHit, pressed && styles.pressed]}
        >
          <ShimmerCapsule dark={dark} reduced={reduced} />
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

const styles = StyleSheet.create({
  group: {
    alignSelf: "flex-start",
    paddingVertical: 4,
  },
  hitRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    minHeight: 44,
  },
  charHit: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    minHeight: 44,
  },
  pillHit: {
    alignItems: "center",
    justifyContent: "center",
    minHeight: 44,
  },
  pressed: {
    opacity: 0.78,
  },
  shimmerPill: {
    width: 48,
    height: 32,
    borderRadius: 16,
    borderWidth: 1,
    overflow: "hidden",
    alignItems: "center",
    justifyContent: "center",
  },
  shimmerSweep: {
    position: "absolute",
    left: -24,
    top: 0,
    width: 96,
    height: 32,
  },
  dotsRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    height: 12,
  },
  shimmerDot: {
    width: 4.5,
    height: 4.5,
    borderRadius: 2.25,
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
