import { useEffect, useMemo, useRef, useState } from "react";
import { Modal, PanResponder, Pressable, StyleSheet, View } from "react-native";
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { LivingHairBot } from "@/features/chat/LivingHairBot";
import { useTheme } from "@/theme";
import { GlassPill, Icon, TeammateAvatar, Text } from "@/ui";
import type { RingIssueState } from "./rings";
import type { StorySession } from "./storyModel";

export interface IssueStoryModalProps {
  session: StorySession | null;
  onPrev: () => void;
  onNext: () => void;
  onClose: () => void;
  onAnswer: (taskId: number, threadRoom: number | null, choice: string) => Promise<void>;
  onOpenChat: (room: number) => void;
  onAutoAdvance: (token: number) => void;
}

const STATE_LABEL: Record<RingIssueState, string> = {
  needs: "needs you",
  moving: "in progress",
  paused: "paused",
  waiting: "up next",
};

/**
 * Pure helper exposed for unit tests so touch-phone PanResponder gating is verified
 * directly without needing a physical device gesture simulator.
 */
export const STORY_PAN_CONFIG = {
  shouldStart: () => false,
  shouldMove: (dx: number, dy: number) => dy > 14 && dy > Math.abs(dx) * 1.3,
  shouldDismiss: (dy: number, vy: number) => dy > 80 || vy > 0.7,
} as const;

/**
 * Full-screen teammate issue story viewer.
 *
 * Touch-phone safe:
 * - Root swipe-down `PanResponder` NEVER claims taps (`onStartShouldSetPanResponder: () => false`).
 * - Left (`33%`) and right (`flex: 1`) full-height `Pressable` tap zones sit behind visual content
 *   marked `pointerEvents="none"` — zero `nativeEvent.locationX` child-offset bugs on iOS.
 * - Header (progress bars, Close button) and bottom action dock (option pills / "Open the chat")
 *   render cleanly outside the tap zones.
 */
export function IssueStoryModal({ session, onPrev, onNext, onClose, onAnswer, onOpenChat, onAutoAdvance }: IssueStoryModalProps) {
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion() === true;
  const [busyChoice, setBusyChoice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const translateY = useSharedValue(0);
  const hopY = useSharedValue(0);
  const advanceTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const issue = session ? session.queue[session.index] : undefined;
  const isConfirming = Boolean(session?.confirmation);
  const resetKey = `${session?.teammateId ?? ""}:${issue?.taskId ?? ""}`;
  const [prevResetKey, setPrevResetKey] = useState(resetKey);

  if (resetKey !== prevResetKey) {
    setPrevResetKey(resetKey);
    setError(null);
    setBusyChoice(null);
  }

  useEffect(() => {
    if (advanceTimer.current) {
      clearTimeout(advanceTimer.current);
      advanceTimer.current = null;
    }
    const conf = session?.confirmation;
    if (!conf) return;
    if (!reduced) {
      hopY.value = withSequence(withTiming(-24, { duration: 220 }), withTiming(0, { duration: 360 }));
    } else {
      hopY.value = 0;
    }
    const token = conf.token;
    advanceTimer.current = setTimeout(() => {
      advanceTimer.current = null;
      onAutoAdvance(token);
    }, 1500);
    return () => {
      if (advanceTimer.current) {
        clearTimeout(advanceTimer.current);
        advanceTimer.current = null;
      }
    };
  }, [session?.confirmation, reduced, hopY, onAutoAdvance]);

  const panResponder = useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponder: () => STORY_PAN_CONFIG.shouldStart(),
        onMoveShouldSetPanResponder: (_, g) => STORY_PAN_CONFIG.shouldMove(g.dx, g.dy),
        onPanResponderMove: (_, g) => {
          translateY.set(Math.max(0, g.dy));
        },
        onPanResponderRelease: (_, g) => {
          if (STORY_PAN_CONFIG.shouldDismiss(g.dy, g.vy)) {
            translateY.set(0);
            onClose();
          } else {
            translateY.set(reduced ? 0 : withTiming(0, { duration: 180 }));
          }
        },
        onPanResponderTerminate: () => {
          translateY.set(reduced ? 0 : withTiming(0, { duration: 180 }));
        },
      }),
    [onClose, reduced, translateY],
  );

  const containerStyle = useAnimatedStyle(() => ({
    transform: [{ translateY: translateY.value }],
  }));

  const hopStyle = useAnimatedStyle(() => ({
    transform: [{ translateY: hopY.value }],
  }));

  if (!session || !issue) return null;

  const surface = warm.storySurface?.[issue.role] ?? colors.background;
  const trackOff = warm.ringUpNext ?? "rgba(128,128,128,0.28)";
  const handleAnswer = async (choice: string) => {
    if (busyChoice !== null) return;
    setError(null);
    setBusyChoice(choice);
    try {
      await onAnswer(issue.taskId, issue.threadRoom, choice);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not record your answer");
    } finally {
      setBusyChoice(null);
    }
  };

  return (
    <Modal visible transparent={false} animationType={reduced ? "none" : "fade"} presentationStyle="fullScreen" onRequestClose={onClose}>
      <Animated.View testID="story-modal" style={[styles.root, { backgroundColor: surface }, containerStyle]} {...panResponder.panHandlers}>
        <View style={[styles.header, { paddingTop: Math.max(insets.top + 8, 20) }]}>
          <View style={styles.progressRow} accessibilityRole="progressbar">
            {session.queue.map((item, idx) => (
              <View key={item.taskId} style={[styles.progressBar, { backgroundColor: idx <= session.index ? colors.text : trackOff }]} />
            ))}
          </View>
          <View style={styles.identityRow}>
            <TeammateAvatar role={issue.role} name={issue.teammateName} size={40} />
            <View style={styles.identityText}>
              <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
                {issue.teammateName}
              </Text>
              <Text numberOfLines={1} style={[styles.subtitle, { color: colors.textSecondary }]}>
                {`${issue.key}, ${STATE_LABEL[issue.state]}`}
              </Text>
            </View>
            <Pressable
              testID="story-close"
              onPress={onClose}
              accessibilityRole="button"
              accessibilityLabel="Close"
              hitSlop={8}
              style={({ pressed }) => [styles.closeBtn, pressed && styles.pressed]}
            >
              <Icon name="close" size={22} color={colors.text} />
            </Pressable>
          </View>
        </View>

        <View style={styles.stage}>
          <View style={styles.tapZones}>
            <Pressable
              testID="story-tap-prev"
              onPress={onPrev}
              accessibilityRole="button"
              accessibilityLabel="Previous issue"
              style={styles.tapPrev}
            />
            <Pressable
              testID="story-tap-next"
              onPress={onNext}
              accessibilityRole="button"
              accessibilityLabel="Next issue"
              style={styles.tapNext}
            />
          </View>
          <View pointerEvents="none" style={styles.stageContent}>
            <Animated.View style={[styles.hero, hopStyle]}>
              <LivingHairBot role={issue.role} name={issue.teammateName} size={196} orbSize={204} happy={isConfirming} showAura={false} />
            </Animated.View>
            <View style={styles.copy}>
              <Text style={[styles.title, { color: colors.text }]}>{session.confirmation ? session.confirmation.text : issue.title}</Text>
              {!session.confirmation && issue.body ? (
                <Text style={[styles.body, { color: colors.textSecondary }]}>{issue.body}</Text>
              ) : null}
            </View>
          </View>
        </View>

        {!isConfirming ? (
          <View style={[styles.dock, { paddingBottom: Math.max(insets.bottom + 18, 32) }]}>
            {error ? <Text style={[styles.error, { color: colors.danger }]}>{error}</Text> : null}
            {issue.decision?.draft?.trim() ? (
              <View style={[styles.draftBox, { borderColor: trackOff, backgroundColor: colors.surface }]}>
                <Text numberOfLines={3} style={[styles.draftText, { color: colors.textSecondary }]}>
                  {issue.decision.draft.trim()}
                </Text>
              </View>
            ) : null}
            {issue.state === "needs" && issue.options.length > 0 ? (
              <View style={issue.options.length <= 2 ? styles.btnRow : styles.btnStack}>
                {issue.options.map((opt, idx) => {
                  const primary = opt.recommended || (idx === 0 && !issue.options.some((o) => o.recommended));
                  const disabled = busyChoice !== null;
                  if (primary) {
                    return (
                      <Pressable
                        key={opt.choiceValue}
                        testID={`story-option-${idx}`}
                        disabled={disabled}
                        onPress={() => {
                          void handleAnswer(opt.choiceValue).catch(() => undefined);
                        }}
                        accessibilityRole="button"
                        accessibilityLabel={opt.label}
                        style={({ pressed }) => [
                          styles.pill,
                          issue.options.length <= 2 && styles.flex,
                          { backgroundColor: pressed ? warm.sunPressed : warm.sun },
                          disabled && styles.disabled,
                        ]}
                      >
                        <Text numberOfLines={1} style={[styles.pillText, { color: warm.sunInk }]}>
                          {opt.label}
                        </Text>
                      </Pressable>
                    );
                  }
                  return (
                    <GlassPill key={opt.choiceValue} interactive style={[styles.pillWrap, issue.options.length <= 2 && styles.flex]}>
                      <Pressable
                        testID={`story-option-${idx}`}
                        disabled={disabled}
                        onPress={() => {
                          void handleAnswer(opt.choiceValue).catch(() => undefined);
                        }}
                        accessibilityRole="button"
                        accessibilityLabel={opt.label}
                        style={({ pressed }) => [styles.pillInner, pressed && styles.pressed, disabled && styles.disabled]}
                      >
                        <Text numberOfLines={1} style={[styles.pillText, { color: colors.text }]}>
                          {opt.label}
                        </Text>
                      </Pressable>
                    </GlassPill>
                  );
                })}
              </View>
            ) : (
              <GlassPill interactive style={styles.pillWrap}>
                <Pressable
                  testID="story-open-chat"
                  onPress={() => onOpenChat(issue.threadRoom ?? issue.chatRoom)}
                  accessibilityRole="button"
                  accessibilityLabel="Open the chat"
                  style={({ pressed }) => [styles.pillInner, pressed && styles.pressed]}
                >
                  <Text style={[styles.pillText, { color: colors.text }]}>Open the chat</Text>
                </Pressable>
              </GlassPill>
            )}
          </View>
        ) : null}
      </Animated.View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
  flex: { flex: 1 },
  pressed: { opacity: 0.72 },
  disabled: { opacity: 0.55 },
  header: { paddingHorizontal: 16, zIndex: 2 },
  progressRow: { flexDirection: "row", gap: 5 },
  progressBar: { flex: 1, height: 3, borderRadius: 9 },
  identityRow: { flexDirection: "row", alignItems: "center", gap: 10, paddingTop: 14 },
  identityText: { flex: 1, minWidth: 0 },
  name: { fontSize: 16, lineHeight: 20, fontWeight: "600" },
  subtitle: { fontSize: 13, lineHeight: 17, fontWeight: "500" },
  closeBtn: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center" },
  stage: { flex: 1, position: "relative" },
  tapZones: { ...StyleSheet.absoluteFill, flexDirection: "row" },
  tapPrev: { width: "33%", height: "100%" },
  tapNext: { flex: 1, height: "100%" },
  stageContent: { flex: 1, alignItems: "center", justifyContent: "center", paddingHorizontal: 28 },
  hero: { alignItems: "center", justifyContent: "center", marginBottom: 22 },
  copy: { alignItems: "center", gap: 12 },
  title: { fontSize: 28, lineHeight: 33, fontWeight: "700", letterSpacing: -0.9, textAlign: "center" },
  body: { fontSize: 17, lineHeight: 24, textAlign: "center" },
  dock: { paddingHorizontal: 16, gap: 10, zIndex: 2 },
  error: { fontSize: 14, textAlign: "center" },
  draftBox: { borderWidth: 1, borderRadius: 16, paddingHorizontal: 14, paddingVertical: 10 },
  draftText: { fontSize: 14, lineHeight: 20 },
  btnRow: { flexDirection: "row", gap: 10 },
  btnStack: { gap: 10 },
  pill: { height: 54, borderRadius: 999, alignItems: "center", justifyContent: "center", paddingHorizontal: 16 },
  pillWrap: { height: 54, borderRadius: 999 },
  pillInner: { flex: 1, alignItems: "center", justifyContent: "center", paddingHorizontal: 16 },
  pillText: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
});
