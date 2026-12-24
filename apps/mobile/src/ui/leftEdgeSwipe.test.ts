import { describe, expect, it, vi } from "vitest";
import {
  EDGE_SWIPE_WIDTH,
  clampEdgeSwipeOffset,
  resolveEdgeSwipeStartX,
  shouldActivateEdgeSwipe,
  shouldCommitEdgeSwipe,
} from "./leftEdgeSwipe";

interface ResponderConfig {
  onStartShouldSetPanResponderCapture?: (evt: { nativeEvent?: { pageX?: number } }) => boolean;
  onMoveShouldSetPanResponder?: (
    evt: { nativeEvent?: { pageX?: number } },
    gesture: { x0: number; moveX: number; dx: number; dy: number },
  ) => boolean;
  onMoveShouldSetPanResponderCapture?: (
    evt: { nativeEvent?: { pageX?: number } },
    gesture: { x0: number; moveX: number; dx: number; dy: number },
  ) => boolean;
  onPanResponderGrant?: () => void;
  onPanResponderMove?: (evt: unknown, gesture: { dx: number; dy: number }) => void;
  onPanResponderRelease?: (evt: unknown, gesture: { dx: number; vx: number }) => void;
  onPanResponderTerminate?: () => void;
}

const captured: ResponderConfig[] = [];

vi.mock("react-native", () => ({
  I18nManager: { isRTL: false },
  Platform: { OS: "ios" },
  StyleSheet: { absoluteFill: {}, create: <T>(s: T) => s },
  View: () => null,
  useWindowDimensions: () => ({ width: 390, height: 844, scale: 3, fontScale: 1 }),
  PanResponder: {
    create: (config: ResponderConfig) => {
      captured.push(config);
      return { panHandlers: {} };
    },
  },
}));
vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 0, left: 0 }),
}));
vi.mock("react-native-reanimated", () => ({
  default: { View: () => null },
  cancelAnimation: vi.fn(),
  useAnimatedStyle: () => ({}),
  useReducedMotion: () => false,
  useSharedValue: (v: number) => ({ value: v, set: vi.fn() }),
  withSpring: (v: number) => v,
  withTiming: (v: number) => v,
}));

const { createEdgeSwipeController } = await import("./LeftEdgeSwipeBack");

describe("leftEdgeSwipe math", () => {
  it("prefers recorded touch-down pageX, then pageX - dx, then moveX - dx, else undefined", () => {
    expect(resolveEdgeSwipeStartX(8, 120, 140, 24)).toBe(8);
    expect(resolveEdgeSwipeStartX(null, 36, 40, 24)).toBe(12);
    expect(resolveEdgeSwipeStartX(Number.NaN, undefined, 40, 24)).toBe(16);
    expect(resolveEdgeSwipeStartX(null, undefined, 0, 24)).toBeUndefined();
  });

  it("activates only for horizontal back drags starting in the leading edge", () => {
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 10, screenWidth: 390 })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: EDGE_SWIPE_WIDTH, screenWidth: 390 })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 120, screenWidth: 390 })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: 12, dy: 20, startX: 10, screenWidth: 390 })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: -24, dy: 0, startX: 10, screenWidth: 390 })).toBe(false);
    // RTL mirrors the leading edge to the right side of the screen.
    expect(shouldActivateEdgeSwipe({ dx: -24, dy: 0, startX: 380, screenWidth: 390, isRtl: true })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: -24, dy: 0, startX: 300, screenWidth: 390, isRtl: true })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 380, screenWidth: 390, isRtl: true })).toBe(false);
    // Landscape leading safe-area insets widen the edge zone in both LTR and RTL, ignoring negative/NaN values.
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 60, screenWidth: 844, leadingInset: 44 })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 76, screenWidth: 844, leadingInset: 44 })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: -24, dy: 0, startX: 780, screenWidth: 844, isRtl: true, leadingInset: 44 })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: -24, dy: 0, startX: 768, screenWidth: 844, isRtl: true, leadingInset: 44 })).toBe(false);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 20, screenWidth: 390, leadingInset: -12 })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: 20, screenWidth: 390, leadingInset: Number.NaN })).toBe(true);
    expect(shouldActivateEdgeSwipe({ dx: 24, dy: 0, startX: EDGE_SWIPE_WIDTH, screenWidth: 390, leadingInset: -12 })).toBe(false);
  });

  it("clamps drag offsets to valid directional bounds and normalizes -0", () => {
    expect(clampEdgeSwipeOffset(-15, 390)).toBe(0);
    expect(clampEdgeSwipeOffset(150, 390)).toBe(150);
    expect(clampEdgeSwipeOffset(500, 390)).toBe(390);
    expect(clampEdgeSwipeOffset(15, 390, true)).toBe(0);
    expect(clampEdgeSwipeOffset(-150, 390, true)).toBe(-150);
    expect(clampEdgeSwipeOffset(-500, 390, true)).toBe(-390);
    expect(Object.is(clampEdgeSwipeOffset(-0, 390), 0)).toBe(true);
  });

  it("commits on drag distance past threshold or fast directional flick, otherwise cancels", () => {
    expect(shouldCommitEdgeSwipe({ offset: 150, vx: 0.1, screenWidth: 390 })).toBe(true);
    expect(shouldCommitEdgeSwipe({ offset: 40, vx: 0.8, screenWidth: 390 })).toBe(true);
    expect(shouldCommitEdgeSwipe({ offset: 80, vx: 0.2, screenWidth: 390 })).toBe(false);
    expect(shouldCommitEdgeSwipe({ offset: -150, vx: -0.1, screenWidth: 390, isRtl: true })).toBe(true);
    expect(shouldCommitEdgeSwipe({ offset: -40, vx: -0.8, screenWidth: 390, isRtl: true })).toBe(true);
    expect(shouldCommitEdgeSwipe({ offset: -80, vx: -0.2, screenWidth: 390, isRtl: true })).toBe(false);
  });
});

describe("createEdgeSwipeController", () => {
  it("tracks left-edge drag, commits once on release, and ignores mid-screen drags", () => {
    captured.length = 0;
    const onBack = vi.fn();
    const onGrant = vi.fn();
    const onOffset = vi.fn();
    const onCommit = vi.fn((_target: number, _reduced: boolean, onDone: () => void) => onDone());
    const controller = createEdgeSwipeController({ onGrant, onOffset, onCommit });
    controller.sync({ enabled: true, screenWidth: 390, isRtl: false, leadingInset: 0, reducedMotion: false, onBack });
    const config = captured[0]!;

    // Mid-screen drag is rejected in both capture and bubble phases.
    expect(config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 120 } })).toBe(false);
    expect(config.onMoveShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 144 } }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(false);
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 144 } }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(false);

    // Vertical drag from the leading edge is also rejected so scrolling still works.
    expect(config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 12 } })).toBe(false);
    expect(config.onMoveShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 24 } }, { x0: 0, moveX: 24, dx: 12, dy: 20 })).toBe(false);

    // Left-edge drag activates in capture phase so inner ScrollView/FlatList cannot swallow it, then cancels below threshold.
    expect(config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 12 } })).toBe(false);
    expect(config.onMoveShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 36 } }, { x0: 0, moveX: 36, dx: 24, dy: 0 })).toBe(true);
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 36 } }, { x0: 0, moveX: 36, dx: 24, dy: 0 })).toBe(true);
    config.onPanResponderGrant?.();
    config.onPanResponderMove?.({}, { dx: 60, dy: 0 });
    config.onPanResponderRelease?.({}, { dx: 60, vx: 0.1 });
    expect(onOffset).toHaveBeenLastCalledWith(0, "spring", false);
    expect(onBack).not.toHaveBeenCalled();

    // Left-edge drag past threshold commits and invokes onBack once without snapping offset back to 0.
    onOffset.mockClear();
    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 8 } });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: { pageX: 32 } }, { x0: 0, moveX: 32, dx: 24, dy: 0 })).toBe(true);
    config.onPanResponderGrant?.();
    config.onPanResponderMove?.({}, { dx: 180, dy: 0 });
    config.onPanResponderRelease?.({}, { dx: 180, vx: 0.2 });
    expect(onCommit).toHaveBeenCalledOnce();
    expect(onBack).toHaveBeenCalledOnce();
    expect(onOffset).not.toHaveBeenCalledWith(0, expect.anything(), expect.anything());
  });

  it("resets touchStartX on terminate so later touches cannot inherit an old edge start", () => {
    captured.length = 0;
    const onOffset = vi.fn();
    const controller = createEdgeSwipeController({
      onGrant: vi.fn(),
      onOffset,
      onCommit: vi.fn(),
    });
    controller.sync({ enabled: true, screenWidth: 390, isRtl: false, leadingInset: 0, reducedMotion: false, onBack: vi.fn() });
    const config = captured[0]!;

    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: { pageX: 10 } });
    config.onPanResponderTerminate?.();
    expect(onOffset).toHaveBeenLastCalledWith(0, "spring", false);

    // Next move lacks start pageX; fallback moveX - dx yields 120 (mid-screen) so it must not activate.
    config.onStartShouldSetPanResponderCapture?.({ nativeEvent: {} });
    expect(config.onMoveShouldSetPanResponder?.({ nativeEvent: {} }, { x0: 0, moveX: 144, dx: 24, dy: 0 })).toBe(false);
  });
});
