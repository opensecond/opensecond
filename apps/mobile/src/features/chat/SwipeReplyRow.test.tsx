import { describe, expect, it, vi } from "vitest";

interface ResponderConfig {
  onStartShouldSetPanResponderCapture?: (evt: { nativeEvent?: { pageX?: number } }) => boolean;
  onMoveShouldSetPanResponder?: (
    evt: { nativeEvent?: { pageX?: number } },
    gesture: { x0: number; moveX: number; dx: number; dy: number },
  ) => boolean;
  onPanResponderGrant?: () => void;
  onPanResponderMove?: (evt: unknown, gesture: { dx: number; dy: number }) => void;
  onPanResponderRelease?: () => void;
  onPanResponderTerminate?: () => void;
}

const captured: ResponderConfig[] = [];

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(),
  ImpactFeedbackStyle: { Medium: "medium" },
}));
vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: () => null,
  PanResponder: {
    create: (config: ResponderConfig) => {
      captured.push(config);
      return { panHandlers: {} };
    },
  },
}));
vi.mock("react-native-reanimated", () => ({
  default: { View: () => null },
  cancelAnimation: vi.fn(),
  useAnimatedStyle: () => ({}),
  useSharedValue: (v: number) => ({ value: v, set: vi.fn() }),
  withSpring: (v: number) => v,
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({ useTheme: () => ({ colors: {} }) }));
vi.mock("@/ui", () => ({ Icon: () => null }));

const { createSwipeController } = await import("./SwipeReplyRow");

describe("SwipeReplyRow gesture controller", () => {
  it("ignores left-edge drags even when gesture.x0 is 0 before grant, while keeping mid-screen swipe-to-reply working", () => {
    captured.length = 0;
    const onReply = vi.fn();
    const controller = createSwipeController({
      onGrant: vi.fn(),
      onOffset: vi.fn(),
      onArmedChange: vi.fn(),
      onHaptic: vi.fn(),
    });
    controller.sync({ enabled: true, onReply, reducedMotion: false });
    const config = captured[0]!;

    // Left-edge drag: start capture records pageX = 12, then move reports dx = 24 with PanResponder's pre-grant x0 = 0.
    expect(config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 12 } })).toBe(false);
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 36 } }, { x0: 0, moveX: 36, dx: 24, dy: 0 })).toBe(false);
    config.onPanResponderTerminate?.();
    expect(onReply).not.toHaveBeenCalled();

    // Mid-screen drag: start capture records pageX = 120, move claims gesture, grant + drag past threshold triggers reply once.
    expect(config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 120 } })).toBe(false);
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 144 } }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(true);
    config.onPanResponderGrant?.();
    config.onPanResponderMove?.({}, { dx: 70, dy: 0 });
    config.onPanResponderRelease?.();
    expect(onReply).toHaveBeenCalledOnce();
  });

  it("resets recorded startX after release so a later left-edge touch without pageX cannot inherit mid-screen state", () => {
    captured.length = 0;
    const onReply = vi.fn();
    const controller = createSwipeController({
      onGrant: vi.fn(),
      onOffset: vi.fn(),
      onArmedChange: vi.fn(),
      onHaptic: vi.fn(),
    });
    controller.sync({ enabled: true, onReply, reducedMotion: false });
    const config = captured[0]!;

    // Complete a mid-screen swipe first.
    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 120 } });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 144 } }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(true);
    config.onPanResponderGrant?.();
    config.onPanResponderMove?.({}, { dx: 70, dy: 0 });
    config.onPanResponderRelease?.();
    expect(onReply).toHaveBeenCalledOnce();

    // Next gesture starts at left edge with pageX missing from start capture; fallback moveX - dx yields 10 (< 32).
    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: {} });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: {} }, { x0: 0, moveX: 34, dx: 24, dy: 0 })).toBe(false);
  });

  it("resets offset, armed state, and touch tracking immediately when a recycled cell switches message ids", () => {
    captured.length = 0;
    const onGrant = vi.fn();
    const onOffset = vi.fn();
    const onArmedChange = vi.fn();
    const onReply = vi.fn();
    const controller = createSwipeController({ onGrant, onOffset, onArmedChange, onHaptic: vi.fn() });
    controller.sync({ enabled: true, onReply, reducedMotion: false });
    const config = captured[0]!;

    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 120 } });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 144 } }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(true);
    config.onPanResponderGrant?.();
    config.onPanResponderMove?.({}, { dx: 70, dy: 0 });
    expect(onArmedChange).toHaveBeenLastCalledWith(true);

    onGrant.mockClear();
    onOffset.mockClear();
    onArmedChange.mockClear();
    controller.resetImmediate();

    expect(onGrant).toHaveBeenCalledOnce();
    expect(onArmedChange).toHaveBeenCalledWith(false);
    expect(onOffset).toHaveBeenCalledWith(0, false, true);

    // After immediate reset, a gesture release must not fire reply for the previous cell's drag.
    config.onPanResponderRelease?.();
    expect(onReply).not.toHaveBeenCalled();

    // And left-edge protection starts clean with no stale mid-screen startX.
    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: {} });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: {} }, { x0: 0, moveX: 34, dx: 24, dy: 0 })).toBe(false);
  });
});
