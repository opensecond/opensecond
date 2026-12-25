import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Modal,
  PanResponder,
  Pressable,
  StyleSheet,
  View,
  useWindowDimensions,
  type LayoutChangeEvent,
  type TextLayoutEvent,
} from "react-native";
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { fitStoryLine, storyTitle } from "@opensecond/content-core/storyText";
import { LivingHairBot } from "@/features/chat/LivingHairBot";
import { useTheme } from "@/theme";
import { GlassPill, Icon, TeammateAvatar, Text } from "@/ui";
import type { StoryIssueState } from "./rings";
import {
  STORY_BODY_FONT_SIZE,
  STORY_BODY_LINE_HEIGHT,
  STORY_BODY_MAX_FONT_SCALE,
  STORY_CHROME_MAX_FONT_SCALE,
  STORY_DOCK_GAP,
  STORY_PILL_FONT_SIZE,
  STORY_PILL_PAD_H,
  STORY_TITLE_BODY_GAP,
  STORY_TITLE_FONT_SIZE,
  STORY_TITLE_LINE_HEIGHT,
  STORY_TITLE_MAX_FONT_SCALE,
  clampedFontScale,
  computeStoryStageLayout,
  estimateInitialStageHeight,
  isTextLayoutTruncated,
  twoAnswersFitSideBySide,
} from "./storyLayout";
import type { StorySession } from "./storyModel";

export interface IssueStoryModalProps {
  session: StorySession | null;
  onPrev: () => void;
  onNext: () => void;
  onClose: () => void;
  onAnswer: (taskId: number, threadRoom: number | null, choice: string) => Promise<void>;
  onOpenChat: (taskId: number, threadRoom: number | null) => void;
  onAutoAdvance: (token: number) => void;
}

const STATE_LABEL: Record<StoryIssueState, string> = {
  needs: "needs you",
  moving: "in progress",
  paused: "paused",
  waiting: "up next",
  done: "done",
};

interface StoryMeasurements {
  key: string;
  stageHeight: number;
  dockWidth: number;
  titleHeight: number;
  bodyNaturalLines: number;
  bodyTruncated: boolean;
  draftTruncated: boolean;
  forceStackAnswers: boolean;
}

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
 * Three non-overlapping rows (header, clipped middle stage, action dock):
 * - Nothing overlaps or scrolls across short/large phones and Dynamic Type sizes.
 * - Root swipe-down `PanResponder` NEVER claims taps (`onStartShouldSetPanResponder: () => false`).
 * - Left (`33%`) and right (`flex: 1`) tap zones sit behind visual content marked `pointerEvents="none"`.
 * - The character always renders `still` with equal width/height and a vertical-only confirmation hop.
 */
export function IssueStoryModal({ session, onPrev, onNext, onClose, onAnswer, onOpenChat, onAutoAdvance }: IssueStoryModalProps) {
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const { width, height, fontScale } = useWindowDimensions();
  const reduced = useReducedMotion() === true;
  const [busyChoice, setBusyChoice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const translateY = useSharedValue(0);
  const hopY = useSharedValue(0);
  const advanceTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const issue = session ? session.queue[session.index] : undefined;
  const isConfirming = Boolean(session?.confirmation);
  const resetKey = `${session?.teammateId ?? ""}:${issue?.taskId ?? ""}:${isConfirming ? "conf" : "item"}`;
  const [prevResetKey, setPrevResetKey] = useState(resetKey);

  if (resetKey !== prevResetKey) {
    setPrevResetKey(resetKey);
    setError(null);
    setBusyChoice(null);
  }

  const measureKey = `${resetKey}:${Math.round(width)}:${Math.round(height)}:${fontScale.toFixed(2)}`;
  const [measured, setMeasured] = useState<StoryMeasurements>({
    key: measureKey,
    stageHeight: 0,
    dockWidth: 0,
    titleHeight: 0,
    bodyNaturalLines: 1,
    bodyTruncated: false,
    draftTruncated: false,
    forceStackAnswers: false,
  });
  const activeMeasured: StoryMeasurements =
    measured.key === measureKey
      ? measured
      : {
          key: measureKey,
          stageHeight: 0,
          dockWidth: 0,
          titleHeight: 0,
          bodyNaturalLines: 1,
          bodyTruncated: false,
          draftTruncated: false,
          forceStackAnswers: false,
        };

  useEffect(() => {
    if (advanceTimer.current) {
      clearTimeout(advanceTimer.current);
      advanceTimer.current = null;
    }
    const conf = session?.confirmation;
    if (!conf) return;
    if (!reduced) {
      hopY.value = withSequence(withTiming(-14, { duration: 220 }), withTiming(0, { duration: 400 }));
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

  const updateMeasure = useCallback(
    (patch: Partial<Omit<StoryMeasurements, "key">>) => {
      setMeasured((prev) => {
        const base: StoryMeasurements =
          prev.key === measureKey
            ? prev
            : {
                key: measureKey,
                stageHeight: 0,
                dockWidth: 0,
                titleHeight: 0,
                bodyNaturalLines: 1,
                bodyTruncated: false,
                draftTruncated: false,
                forceStackAnswers: false,
              };
        const next = { ...base, ...patch };
        if (
          prev.key === next.key &&
          prev.stageHeight === next.stageHeight &&
          prev.dockWidth === next.dockWidth &&
          prev.titleHeight === next.titleHeight &&
          prev.bodyNaturalLines === next.bodyNaturalLines &&
          prev.bodyTruncated === next.bodyTruncated &&
          prev.draftTruncated === next.draftTruncated &&
          prev.forceStackAnswers === next.forceStackAnswers
        ) {
          return prev;
        }
        return next;
      });
    },
    [measureKey],
  );

  const onStageLayout = useCallback(
    (e: LayoutChangeEvent) => {
      const next = Math.round(e.nativeEvent.layout.height);
      if (next > 0) updateMeasure({ stageHeight: next });
    },
    [updateMeasure],
  );

  const onDockLayout = useCallback(
    (e: LayoutChangeEvent) => {
      const next = Math.round(e.nativeEvent.layout.width);
      if (next > 0) updateMeasure({ dockWidth: next });
    },
    [updateMeasure],
  );

  const onTitleLayout = useCallback(
    (e: LayoutChangeEvent) => {
      const next = Math.round(e.nativeEvent.layout.height);
      if (next > 0) updateMeasure({ titleHeight: next });
    },
    [updateMeasure],
  );

  if (!session || !issue) return null;

  const surface = warm.storySurface?.[issue.role] ?? colors.background;
  const trackOff = warm.ringUpNext ?? "rgba(128,128,128,0.28)";
  const draftText = issue.decision?.draft?.trim() ?? "";
  const hasDraft = draftText.length > 0;
  const displayTitle = session.confirmation ? session.confirmation.text : storyTitle(issue.title);
  const lineResult = isConfirming ? { text: "", cut: false } : fitStoryLine(issue.state, issue.bodySource ?? issue.body, fontScale);
  const isNeedsWithOptions = issue.state === "needs" && issue.options.length > 0;
  const dockWidthForFit = activeMeasured.dockWidth > 0 ? activeMeasured.dockWidth : Math.max(0, width - 32);
  const labels = issue.options.map((o) => o.label);
  const stackedAnswers =
    issue.options.length > 2 || activeMeasured.forceStackAnswers || !twoAnswersFitSideBySide(labels, dockWidthForFit, fontScale);

  const showNeedsChatLink =
    !isConfirming &&
    isNeedsWithOptions &&
    (lineResult.cut || Boolean(issue.bodyCut) || !lineResult.text || activeMeasured.bodyTruncated || activeMeasured.draftTruncated);

  const titleScale = clampedFontScale(fontScale, STORY_TITLE_MAX_FONT_SCALE);
  const defaultTitleHeight = (displayTitle.length > 26 ? 2 : 1) * STORY_TITLE_LINE_HEIGHT * titleScale;
  const stageHeight =
    activeMeasured.stageHeight > 0
      ? activeMeasured.stageHeight
      : estimateInitialStageHeight({
          windowHeight: height,
          insetTop: insets.top,
          insetBottom: insets.bottom,
          fontScale,
          hasDock: !isConfirming,
          hasDraft,
          hasMoreLink: showNeedsChatLink,
          answerCount: isNeedsWithOptions ? issue.options.length : 1,
          stackedAnswers,
        });

  const stageLayout = computeStoryStageLayout({
    stageHeight,
    fontScale,
    titleHeight: activeMeasured.titleHeight > 0 ? activeMeasured.titleHeight : defaultTitleHeight,
    hasBody: Boolean(lineResult.text),
    bodyNaturalLines: activeMeasured.bodyNaturalLines,
  });

  const handleBodyTextLayout = (e: TextLayoutEvent) => {
    const lines = e.nativeEvent.lines;
    const truncated = isTextLayoutTruncated(lines, lineResult.text, stageLayout.bodyLines);
    const naturalLines = Math.max(1, Math.min(3, lines.length));
    updateMeasure({
      bodyNaturalLines: naturalLines,
      bodyTruncated: activeMeasured.bodyTruncated || truncated,
    });
  };

  const handleDraftTextLayout = (e: TextLayoutEvent) => {
    if (isTextLayoutTruncated(e.nativeEvent.lines, draftText, 3)) {
      updateMeasure({ draftTruncated: true });
    }
  };

  const handleOptionTextLayout = (label: string) => (e: TextLayoutEvent) => {
    if (!stackedAnswers && issue.options.length === 2 && isTextLayoutTruncated(e.nativeEvent.lines, label, 1)) {
      updateMeasure({ forceStackAnswers: true });
    }
  };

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

  const handleOpenChatPress = () => onOpenChat(issue.taskId, issue.threadRoom);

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
              <Text
                numberOfLines={1}
                ellipsizeMode="tail"
                maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                style={[styles.name, { color: colors.text }]}
              >
                {issue.teammateName}
              </Text>
              <Text
                numberOfLines={1}
                ellipsizeMode="tail"
                maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                style={[styles.subtitle, { color: colors.textSecondary }]}
              >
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

        <View style={styles.stage} onLayout={onStageLayout}>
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
            {stageLayout.heroSize > 0 ? (
              <Animated.View
                testID="story-hero"
                style={[
                  styles.hero,
                  { marginTop: stageLayout.topGap, width: stageLayout.heroSize, height: stageLayout.heroSize },
                  hopStyle,
                ]}
              >
                <LivingHairBot
                  role={issue.role}
                  name={issue.teammateName}
                  size={stageLayout.heroSize}
                  orbSize={stageLayout.heroSize}
                  still
                  happy={isConfirming || issue.state === "done"}
                  showAura={false}
                />
              </Animated.View>
            ) : null}
            <View style={[styles.copy, { marginTop: stageLayout.heroSize > 0 ? stageLayout.titleGap : stageLayout.topGap }]}>
              <Text
                testID="story-title"
                numberOfLines={2}
                ellipsizeMode="tail"
                maxFontSizeMultiplier={STORY_TITLE_MAX_FONT_SCALE}
                android_hyphenationFrequency="full"
                lineBreakStrategyIOS="standard"
                onLayout={onTitleLayout}
                style={[styles.title, { color: colors.text }]}
              >
                {displayTitle}
              </Text>
              {!isConfirming && lineResult.text ? (
                <Text
                  testID="story-body"
                  numberOfLines={stageLayout.bodyLines}
                  ellipsizeMode="tail"
                  maxFontSizeMultiplier={STORY_BODY_MAX_FONT_SCALE}
                  android_hyphenationFrequency="full"
                  lineBreakStrategyIOS="standard"
                  onTextLayout={handleBodyTextLayout}
                  style={[styles.body, { color: colors.textSecondary }]}
                >
                  {lineResult.text}
                </Text>
              ) : null}
            </View>
          </View>
        </View>

        {!isConfirming ? (
          <View onLayout={onDockLayout} style={[styles.dock, { paddingBottom: Math.max(insets.bottom + 18, 32) }]}>
            {error ? (
              <Text
                numberOfLines={2}
                ellipsizeMode="tail"
                maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                style={[styles.error, { color: colors.danger }]}
              >
                {error}
              </Text>
            ) : null}
            {hasDraft ? (
              <View style={[styles.draftBox, { borderColor: trackOff, backgroundColor: colors.surface }]}>
                <Text
                  numberOfLines={3}
                  ellipsizeMode="tail"
                  maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                  onTextLayout={handleDraftTextLayout}
                  style={[styles.draftText, { color: colors.textSecondary }]}
                >
                  {draftText}
                </Text>
              </View>
            ) : null}
            {showNeedsChatLink ? (
              <Pressable
                testID="story-open-chat"
                onPress={handleOpenChatPress}
                accessibilityRole="button"
                accessibilityLabel="Open the chat"
                style={({ pressed }) => [styles.moreBtn, pressed && styles.pressed]}
              >
                <Text
                  numberOfLines={1}
                  maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                  style={[styles.moreText, { color: colors.textSecondary }]}
                >
                  Open the chat
                </Text>
              </Pressable>
            ) : null}
            {isNeedsWithOptions ? (
              <View style={stackedAnswers ? styles.btnStack : styles.btnRow}>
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
                          !stackedAnswers && styles.flex,
                          { backgroundColor: pressed ? warm.sunPressed : warm.sun },
                          disabled && styles.disabled,
                        ]}
                      >
                        <Text
                          numberOfLines={stackedAnswers ? 2 : 1}
                          ellipsizeMode="tail"
                          maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                          onTextLayout={handleOptionTextLayout(opt.label)}
                          style={[styles.pillText, { color: warm.sunInk }]}
                        >
                          {opt.label}
                        </Text>
                      </Pressable>
                    );
                  }
                  return (
                    <GlassPill key={opt.choiceValue} interactive style={[styles.pillWrap, !stackedAnswers && styles.flex]}>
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
                        <Text
                          numberOfLines={stackedAnswers ? 2 : 1}
                          ellipsizeMode="tail"
                          maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                          onTextLayout={handleOptionTextLayout(opt.label)}
                          style={[styles.pillText, { color: colors.text }]}
                        >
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
                  onPress={handleOpenChatPress}
                  accessibilityRole="button"
                  accessibilityLabel="Open the chat"
                  style={({ pressed }) => [styles.pillInner, pressed && styles.pressed]}
                >
                  <Text
                    numberOfLines={1}
                    maxFontSizeMultiplier={STORY_CHROME_MAX_FONT_SCALE}
                    style={[styles.pillText, { color: colors.text }]}
                  >
                    Open the chat
                  </Text>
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
  header: { flexShrink: 0, paddingHorizontal: 16, zIndex: 2 },
  progressRow: { flexDirection: "row", gap: 5 },
  progressBar: { flex: 1, height: 3, borderRadius: 9 },
  identityRow: { flexDirection: "row", alignItems: "center", gap: 10, paddingTop: 14 },
  identityText: { flex: 1, minWidth: 0 },
  name: { fontSize: 16, lineHeight: 20, fontWeight: "600" },
  subtitle: { fontSize: 13, lineHeight: 17, fontWeight: "500" },
  closeBtn: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center" },
  stage: { flex: 1, minHeight: 0, overflow: "hidden", position: "relative" },
  tapZones: { ...StyleSheet.absoluteFill, flexDirection: "row" },
  tapPrev: { width: "33%", height: "100%" },
  tapNext: { flex: 1, height: "100%" },
  stageContent: { flex: 1, minHeight: 0, overflow: "hidden", alignItems: "center", paddingHorizontal: 28 },
  hero: { alignItems: "center", justifyContent: "center", flexShrink: 0 },
  copy: { width: "100%", alignItems: "center", gap: STORY_TITLE_BODY_GAP },
  title: {
    width: "100%",
    fontSize: STORY_TITLE_FONT_SIZE,
    lineHeight: STORY_TITLE_LINE_HEIGHT,
    fontWeight: "700",
    letterSpacing: -0.9,
    textAlign: "center",
  },
  body: {
    width: "100%",
    fontSize: STORY_BODY_FONT_SIZE,
    lineHeight: STORY_BODY_LINE_HEIGHT,
    textAlign: "center",
  },
  dock: { flexShrink: 0, paddingHorizontal: 16, gap: STORY_DOCK_GAP, zIndex: 2 },
  error: { fontSize: 14, lineHeight: 19, textAlign: "center" },
  draftBox: { borderWidth: 1, borderRadius: 16, paddingHorizontal: 14, paddingVertical: 10 },
  draftText: { fontSize: 14, lineHeight: 20 },
  moreBtn: { minHeight: 44, alignSelf: "center", justifyContent: "center", paddingHorizontal: 18, marginVertical: -4 },
  moreText: { fontSize: 15, lineHeight: 20, fontWeight: "600" },
  btnRow: { flexDirection: "row", alignItems: "stretch", gap: STORY_DOCK_GAP },
  btnStack: { gap: STORY_DOCK_GAP },
  pill: {
    minHeight: 54,
    borderRadius: 999,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: STORY_PILL_PAD_H,
    paddingVertical: 8,
  },
  pillWrap: { minHeight: 54, borderRadius: 999, justifyContent: "center" },
  pillInner: {
    flexGrow: 1,
    minHeight: 54,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: STORY_PILL_PAD_H,
    paddingVertical: 8,
  },
  pillText: { fontSize: STORY_PILL_FONT_SIZE, lineHeight: 22, fontWeight: "600", textAlign: "center" },
});
