import { useEffect, useState, type ReactNode } from "react";
import { I18nManager, PanResponder, Platform, StyleSheet, View, useWindowDimensions } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Animated, {
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withSpring,
  withTiming,
} from "react-native-reanimated";
import { clampEdgeSwipeOffset, resolveEdgeSwipeStartX, shouldActivateEdgeSwipe, shouldCommitEdgeSwipe } from "./leftEdgeSwipe";

export interface LeftEdgeSwipeBackProps {
  /** Enables the iOS left-edge swipe-back gesture. */
  enabled?: boolean;
  /** Called once the back swipe commits (or immediately when reduced motion is enabled). */
  onBack: () => void;
  /** Renders a dimming backdrop behind the sliding screen (for transparent full-screen modals). */
  scrim?: boolean;
  children: ReactNode;
}

interface EdgeSwipeControllerConfig {
  enabled: boolean;
  screenWidth: number;
  isRtl: boolean;
  leadingInset?: number;
  reducedMotion: boolean;
  onBack: () => void;
}

const COMMIT_DURATION_MS = 180;
const SCRIM_MAX_OPACITY = 0.28;

export function createEdgeSwipeController(callbacks: {
  onGrant: () => void;
  onOffset: (value: number, animate: "none" | "spring" | "timing", reducedMotion: boolean) => void;
  onCommit: (target: number, reducedMotion: boolean, onDone: () => void) => void;
}) {
  let config: EdgeSwipeControllerConfig = {
    enabled: false,
    screenWidth: 0,
    isRtl: false,
    leadingInset: 0,
    reducedMotion: false,
    onBack: () => {},
  };
  let touchStartX: number | null = null;
  let committing = false;

  const cancelDrag = () => {
    touchStartX = null;
    if (!committing) callbacks.onOffset(0, "spring", config.reducedMotion);
  };

  const shouldClaim = (evt: { nativeEvent?: { pageX?: number } }, gesture: { moveX: number; dx: number; dy: number }) => {
    if (!config.enabled || committing) return false;
    const startX = resolveEdgeSwipeStartX(touchStartX, evt.nativeEvent?.pageX, gesture.moveX, gesture.dx);
    return shouldActivateEdgeSwipe({
      dx: gesture.dx,
      dy: gesture.dy,
      startX,
      screenWidth: config.screenWidth,
      isRtl: config.isRtl,
      leadingInset: config.leadingInset,
    });
  };

  const panResponder = PanResponder.create({
    onStartShouldSetPanResponder: () => false,
    onStartShouldSetPanResponderCapture: (evt) => {
      // PanResponder leaves gesture.x0 at 0 until grant, so capture touch-down pageX here to detect the leading edge.
      const pageX = evt.nativeEvent?.pageX;
      touchStartX = typeof pageX === "number" && Number.isFinite(pageX) ? pageX : null;
      return false;
    },
    onMoveShouldSetPanResponder: shouldClaim,
    onMoveShouldSetPanResponderCapture: shouldClaim,
    onPanResponderTerminationRequest: () => false,
    onShouldBlockNativeResponder: () => true,
    onPanResponderGrant: () => {
      callbacks.onGrant();
    },
    onPanResponderMove: (_evt, gesture) => {
      const nextOffset = clampEdgeSwipeOffset(gesture.dx, config.screenWidth, config.isRtl);
      callbacks.onOffset(nextOffset, "none", config.reducedMotion);
    },
    onPanResponderRelease: (_evt, gesture) => {
      touchStartX = null;
      const offset = clampEdgeSwipeOffset(gesture.dx, config.screenWidth, config.isRtl);
      const shouldCommit = shouldCommitEdgeSwipe({
        offset,
        vx: gesture.vx,
        screenWidth: config.screenWidth,
        isRtl: config.isRtl,
      });
      if (!shouldCommit) {
        callbacks.onOffset(0, "spring", config.reducedMotion);
        return;
      }
      committing = true;
      const target = config.isRtl ? -config.screenWidth : config.screenWidth;
      const finish = () => {
        committing = false;
        config.onBack();
      };
      callbacks.onCommit(target, config.reducedMotion, finish);
    },
    onPanResponderTerminate: cancelDrag,
  });

  return {
    panHandlers: panResponder.panHandlers,
    sync: (next: EdgeSwipeControllerConfig) => {
      config = next;
    },
  };
}

/**
 * Interactive iOS left-edge swipe-back wrapper for full-screen overlays that cannot live as pushed
 * React Navigation routes (such as the onboarding Welcome-to-Pair swap and the QR scanner modal).
 */
export function LeftEdgeSwipeBack({ enabled = true, onBack, scrim = false, children }: LeftEdgeSwipeBackProps) {
  const active = enabled && Platform.OS === "ios";
  const { width } = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const reducedMotion = useReducedMotion();
  const isRtl = I18nManager.isRTL;
  const leadingInset = isRtl ? insets.right : insets.left;
  const offset = useSharedValue(0);

  const [{ controller, clearTimer }] = useState(() => {
    let timer: ReturnType<typeof setTimeout> | null = null;
    const clear = () => {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    };
    const instance = createEdgeSwipeController({
      onGrant: () => {
        clear();
        cancelAnimation(offset);
      },
      onOffset: (value, animate, reduced) => {
        if (animate === "spring" && !reduced) {
          offset.set(withSpring(value, { damping: 24, stiffness: 280, mass: 0.8 }));
        } else if (animate === "timing" && !reduced) {
          offset.set(withTiming(value, { duration: COMMIT_DURATION_MS }));
        } else {
          offset.set(value);
        }
      },
      onCommit: (target, reduced, onDone) => {
        clear();
        if (reduced) {
          offset.set(0);
          onDone();
          return;
        }
        offset.set(withTiming(target, { duration: COMMIT_DURATION_MS }));
        timer = setTimeout(() => {
          timer = null;
          onDone();
        }, COMMIT_DURATION_MS);
      },
    });
    return { controller: instance, clearTimer: clear };
  });

  useEffect(() => {
    controller.sync({ enabled: active, screenWidth: width, isRtl, leadingInset, reducedMotion, onBack });
  }, [active, controller, isRtl, leadingInset, onBack, reducedMotion, width]);

  useEffect(() => {
    if (!active) {
      clearTimer();
      cancelAnimation(offset);
      offset.set(0);
    }
  }, [active, clearTimer, offset]);

  useEffect(
    () => () => {
      clearTimer();
      cancelAnimation(offset);
    },
    [clearTimer, offset],
  );

  const contentStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: offset.value }],
  }));

  const scrimStyle = useAnimatedStyle(() => {
    const progress = width > 0 ? Math.min(1, Math.abs(offset.value) / width) : 0;
    return { opacity: SCRIM_MAX_OPACITY * (1 - progress) };
  });

  if (!active) return <View style={styles.fill}>{children}</View>;

  return (
    <View style={styles.fill} {...controller.panHandlers}>
      {scrim ? <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, styles.scrim, scrimStyle]} /> : null}
      <Animated.View style={[styles.fill, contentStyle]}>{children}</Animated.View>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  scrim: { backgroundColor: "#000000" },
});
