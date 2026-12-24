import * as Haptics from "expo-haptics";
import { memo, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { PanResponder, Platform, StyleSheet, View } from "react-native";
import Animated, { cancelAnimation, useAnimatedStyle, useSharedValue, withSpring } from "react-native-reanimated";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon } from "@/ui";
import {
  finishSwipeReply,
  INITIAL_SWIPE_REPLY_STATE,
  resolveSwipeStartX,
  shouldActivateReplySwipe,
  stepSwipeReply,
  SWIPE_MAX_TRANSLATE,
  SWIPE_TRIGGER_THRESHOLD,
  type SwipeReplyState,
} from "./swipeReply";

export interface SwipeReplyRowProps {
  /** Stable identifier for the current row item; when a recycled FlashList cell changes ID, swipe state resets immediately. */
  recycleKey?: string | number;
  enabled: boolean;
  onReply: () => void;
  reducedMotion: boolean;
  children: ReactNode;
}

const useIsomorphicLayoutEffect = typeof window !== "undefined" ? useLayoutEffect : useEffect;

interface SwipeControllerConfig {
  enabled: boolean;
  onReply: () => void;
  reducedMotion: boolean;
}

function triggerReplyHaptic(): void {
  if (Platform.OS === "ios" || Platform.OS === "android") {
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium), "SwipeReplyRow: haptics");
  }
}

export function createSwipeController(callbacks: {
  onGrant: () => void;
  onOffset: (value: number, spring: boolean, reducedMotion: boolean) => void;
  onArmedChange: (armed: boolean) => void;
  onHaptic: () => void;
}) {
  let config: SwipeControllerConfig = { enabled: false, onReply: () => {}, reducedMotion: false };
  let swipeState: SwipeReplyState = INITIAL_SWIPE_REPLY_STATE;
  let touchStartX: number | null = null;

  const reset = () => {
    touchStartX = null;
    swipeState = INITIAL_SWIPE_REPLY_STATE;
    callbacks.onArmedChange(false);
    callbacks.onOffset(0, true, config.reducedMotion);
  };

  const panResponder = PanResponder.create({
    onStartShouldSetPanResponder: () => false,
    onStartShouldSetPanResponderCapture: (evt) => {
      // PanResponder leaves gesture.x0 at 0 until grant, so record touch-down pageX here to guard the left screen edge.
      const pageX = evt.nativeEvent?.pageX;
      touchStartX = typeof pageX === "number" && Number.isFinite(pageX) ? pageX : null;
      return false;
    },
    onMoveShouldSetPanResponder: (evt, gesture) => {
      if (!config.enabled) return false;
      const startX = resolveSwipeStartX(touchStartX, evt.nativeEvent?.pageX, gesture.moveX, gesture.dx);
      return shouldActivateReplySwipe(gesture.dx, gesture.dy, startX);
    },
    onMoveShouldSetPanResponderCapture: () => false,
    onPanResponderTerminationRequest: () => false,
    onShouldBlockNativeResponder: () => true,
    onPanResponderGrant: () => {
      callbacks.onGrant();
      swipeState = INITIAL_SWIPE_REPLY_STATE;
      callbacks.onArmedChange(false);
    },
    onPanResponderMove: (_evt, gesture) => {
      const step = stepSwipeReply(swipeState, gesture.dx);
      const armedChanged = step.state.armed !== swipeState.armed;
      swipeState = step.state;
      callbacks.onOffset(step.state.offset, false, config.reducedMotion);
      if (armedChanged) callbacks.onArmedChange(step.state.armed);
      if (step.shouldFireHaptic) callbacks.onHaptic();
    },
    onPanResponderRelease: () => {
      touchStartX = null;
      const { shouldReply, next } = finishSwipeReply(swipeState);
      swipeState = next;
      callbacks.onArmedChange(false);
      callbacks.onOffset(0, true, config.reducedMotion);
      if (shouldReply) config.onReply();
    },
    onPanResponderTerminate: reset,
  });

  const resetImmediate = () => {
    touchStartX = null;
    swipeState = INITIAL_SWIPE_REPLY_STATE;
    callbacks.onGrant();
    callbacks.onArmedChange(false);
    callbacks.onOffset(0, false, true);
  };

  return {
    panHandlers: panResponder.panHandlers,
    resetImmediate,
    sync: (next: SwipeControllerConfig) => {
      config = next;
    },
  };
}

/** Wraps a chat bubble row with a right-swipe gesture that triggers reply with a threshold haptic tick. */
export const SwipeReplyRow = memo(function SwipeReplyRow({ recycleKey, enabled, onReply, reducedMotion, children }: SwipeReplyRowProps) {
  const { colors } = useTheme();
  const offset = useSharedValue(0);
  const [armed, setArmed] = useState(false);
  const lastRecycleKey = useRef(recycleKey);

  const [controller] = useState(() =>
    createSwipeController({
      onGrant: () => cancelAnimation(offset),
      onOffset: (value, spring, reduced) => {
        offset.set(spring && !reduced ? withSpring(value, { damping: 20, stiffness: 260, mass: 0.8 }) : value);
      },
      onArmedChange: (nextArmed) => setArmed((was) => (was === nextArmed ? was : nextArmed)),
      onHaptic: triggerReplyHaptic,
    }),
  );

  useIsomorphicLayoutEffect(() => {
    if (lastRecycleKey.current !== recycleKey) {
      lastRecycleKey.current = recycleKey;
      controller.resetImmediate();
    }
  }, [controller, recycleKey]);

  useEffect(() => {
    controller.sync({ enabled, onReply, reducedMotion });
  }, [controller, enabled, onReply, reducedMotion]);

  useEffect(() => () => cancelAnimation(offset), [offset]);

  const rowStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: offset.value }],
  }));

  const badgeStyle = useAnimatedStyle(() => {
    const x = offset.value;
    const progress = x <= 0 ? 0 : Math.min(1, x / SWIPE_TRIGGER_THRESHOLD);
    const overshoot =
      x > SWIPE_TRIGGER_THRESHOLD ? Math.min(1, (x - SWIPE_TRIGGER_THRESHOLD) / (SWIPE_MAX_TRANSLATE - SWIPE_TRIGGER_THRESHOLD)) : 0;
    return {
      opacity: progress,
      transform: [{ translateX: -12 + 16 * progress }, { scale: 0.6 + 0.4 * progress + 0.08 * overshoot }],
    };
  });

  return (
    <View style={styles.container} {...controller.panHandlers}>
      {enabled ? (
        <View pointerEvents="none" style={styles.indicatorAnchor}>
          <Animated.View
            style={[
              styles.badge,
              {
                backgroundColor: armed ? colors.accent : colors.surfaceRaised,
                borderColor: armed ? colors.accent : colors.border,
              },
              badgeStyle,
            ]}
          >
            <Icon name="arrow-undo" size={16} color={armed ? colors.onAccent : colors.textSecondary} />
          </Animated.View>
        </View>
      ) : null}
      <Animated.View style={rowStyle}>{children}</Animated.View>
    </View>
  );
});

const badgeSize = 34;

const styles = StyleSheet.create({
  container: { position: "relative" },
  indicatorAnchor: { position: "absolute", left: 0, top: 0, bottom: 0, justifyContent: "center" },
  badge: {
    width: badgeSize,
    height: badgeSize,
    borderRadius: badgeSize / 2,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
});
