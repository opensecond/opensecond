import { createRequire } from "node:module";
import React, { type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FileScreen } from "./FileScreen";
import { ServerImage } from "./ServerImage";
import { ZoomableImage } from "./ZoomableImage";
import { VIEWER_BACKDROP } from "./zoomMath";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: React.ReactElement) => string;
};

interface CapturedElement {
  type: string;
  props: Record<string, unknown>;
}

interface MockPanCallbacks {
  onStartShouldSetPanResponder?: (evt: unknown, gs: unknown) => boolean;
  onMoveShouldSetPanResponder?: (evt: unknown, gs: unknown) => boolean;
  onPanResponderTerminationRequest?: (evt: unknown, gs: unknown) => boolean;
  onPanResponderGrant?: (evt: unknown, gs: unknown) => void;
  onPanResponderMove?: (evt: unknown, gs: unknown) => void;
  onPanResponderRelease?: (evt: unknown, gs: unknown) => void;
  onPanResponderTerminate?: (evt: unknown, gs: unknown) => void;
}

const mocks = vi.hoisted(() => {
  const platformState = { os: "ios" as "ios" | "android" };
  const motionState = { reduced: false };
  const scrollZoomCalls: { rect: { x: number; y: number; width: number; height: number; animated?: boolean }; animated?: boolean }[] = [];
  const withTimingCalls: { toValue: number; config?: unknown }[] = [];
  const cancelAnimationCalls: unknown[] = [];
  const sharedValues: { value: number; set: (next: number | ((prev: number) => number)) => void }[] = [];
  const animatedStyles: Record<string, unknown>[] = [];
  const shareCalls: { path: string; name: string }[] = [];
  const captured: {
    elements: CapturedElement[];
    panConfig: MockPanCallbacks | null;
    screenProps: Record<string, unknown> | null;
    zoomableProps: Record<string, unknown> | null;
    emptyStateProps: Record<string, unknown> | null;
    layoutEffects: (() => void)[];
  } = {
    elements: [],
    panConfig: null,
    screenProps: null,
    zoomableProps: null,
    emptyStateProps: null,
    layoutEffects: [],
  };

  return {
    platformState,
    motionState,
    scrollZoomCalls,
    withTimingCalls,
    cancelAnimationCalls,
    sharedValues,
    animatedStyles,
    shareCalls,
    captured,
  };
});

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useLayoutEffect: (effect: () => void) => {
      mocks.captured.layoutEffects.push(effect);
    },
  };
});

function assignMockRef(ref: unknown, value: unknown): void {
  if (typeof ref === "function") {
    (ref as (v: unknown) => void)(value);
    return;
  }
  if (ref && typeof ref === "object" && "current" in ref) {
    (ref as { current: unknown }).current = value;
  }
}

vi.mock("react-native", () => {
  const makeHost = (tag: string) => {
    const Host = (props: Record<string, unknown> & { children?: ReactNode }) => {
      mocks.captured.elements.push({ type: tag, props });
      const { children, ...rest } = props;
      if (tag === "ScrollView" && "ref" in props) {
        const responder = {
          scrollResponderZoomTo: (
            rect: { x: number; y: number; width: number; height: number; animated?: boolean },
            animated?: boolean,
          ) => {
            mocks.scrollZoomCalls.push({ rect, animated });
          },
          getScrollResponder: () => responder,
        };
        assignMockRef(props.ref, responder);
      }
      return React.createElement(`rn-${tag.toLowerCase()}`, { "data-props": JSON.stringify(Object.keys(rest)) }, children);
    };
    Host.displayName = `Mock${tag}`;
    return Host;
  };

  return {
    Platform: {
      get OS() {
        return mocks.platformState.os;
      },
    },
    StyleSheet: {
      create: <T extends Record<string, unknown>>(styles: T): T => styles,
      absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
    },
    View: makeHost("View"),
    ScrollView: makeHost("ScrollView"),
    Pressable: makeHost("Pressable"),
    Image: makeHost("Image"),
    ActivityIndicator: makeHost("ActivityIndicator"),
    PanResponder: {
      create: (config: MockPanCallbacks) => {
        mocks.captured.panConfig = config;
        return { panHandlers: { "data-pan-responder": "true" } };
      },
    },
  };
});

vi.mock("react-native-reanimated", () => {
  const AnimatedView = (props: Record<string, unknown> & { children?: ReactNode }) => {
    mocks.captured.elements.push({ type: "Animated.View", props });
    return React.createElement("rn-animated-view", null, props.children);
  };
  return {
    default: { View: AnimatedView },
    Easing: { out: () => "ease-out", cubic: "cubic" },
    useReducedMotion: () => mocks.motionState.reduced,
    useSharedValue: (initial: number) => {
      const sv = {
        value: initial,
        set(next: number | ((prev: number) => number)) {
          sv.value = typeof next === "function" ? next(sv.value) : next;
        },
      };
      mocks.sharedValues.push(sv);
      return sv;
    },
    useAnimatedStyle: (factory: () => Record<string, unknown>) => {
      const computed = factory();
      mocks.animatedStyles.push(computed);
      return computed;
    },
    withTiming: (toValue: number, config?: unknown) => {
      mocks.withTimingCalls.push({ toValue, config });
      return toValue;
    },
    cancelAnimation: (sv: unknown) => {
      mocks.cancelAnimationCalls.push(sv);
    },
  };
});

vi.mock("@/services", () => ({
  api: {
    files: {
      source: (path: string) => ({ uri: `https://example.com${path}`, headers: { Authorization: "Bearer tok" } }),
    },
  },
  mobileTransport: {
    getRouteKind: () => null,
    isRelayPrimary: () => false,
  },
  serverImageLoader: undefined,
}));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  useTheme: () => ({
    colors: {
      background: "#FFFFFF",
      surfaceRaised: "#F2F2F2",
      textTertiary: "#777777",
      accent: "#0066CC",
    },
    spacing: { lg: 16 },
  }),
}));

vi.mock("@/ui", () => ({
  Button: ({ label }: { label: string }) => React.createElement("mock-button", null, label),
  EmptyState: (props: Record<string, unknown>) => {
    mocks.captured.emptyStateProps = props;
    return React.createElement("mock-empty-state", { "data-title": String(props.title ?? "") });
  },
  ErrorState: ({ message }: { message: string }) => React.createElement("mock-error-state", null, message),
  Icon: ({ name }: { name: string }) => React.createElement("mock-icon", { "data-name": name }),
  Loading: () => React.createElement("mock-loading"),
  Screen: (props: Record<string, unknown> & { children?: ReactNode }) => {
    mocks.captured.screenProps = props;
    return React.createElement("mock-screen", null, props.children);
  },
  Text: ({ children }: { children?: ReactNode }) => React.createElement("mock-text", null, children),
}));

vi.mock("expo-video", () => ({
  useVideoPlayer: () => ({}),
  VideoView: () => React.createElement("mock-video"),
}));

vi.mock("@tanstack/react-query", () => ({
  QueryClient: class {},
  useQuery: () => ({ data: undefined, isError: false, refetch: async () => undefined }),
}));

vi.mock("@/state/query", () => ({
  queryKeys: {
    fileText: (path: string) => ["file-text", path],
  },
}));

vi.mock("./fileOut", () => ({
  openOutside: async () => undefined,
  readText: async () => "",
  share: async (path: string, name: string) => {
    mocks.shareCalls.push({ path, name });
  },
}));

vi.mock("./ReportView", () => ({
  ReportView: () => React.createElement("mock-report"),
}));

function findElements(type: string): CapturedElement[] {
  return mocks.captured.elements.filter((el) => el.type === type);
}

function resetCaptured(): void {
  mocks.captured.elements = [];
  mocks.captured.panConfig = null;
  mocks.captured.screenProps = null;
  mocks.captured.zoomableProps = null;
  mocks.captured.emptyStateProps = null;
  mocks.captured.layoutEffects = [];
  mocks.scrollZoomCalls.length = 0;
  mocks.withTimingCalls.length = 0;
  mocks.cancelAnimationCalls.length = 0;
  mocks.sharedValues.length = 0;
  mocks.animatedStyles.length = 0;
  mocks.shareCalls.length = 0;
  mocks.motionState.reduced = false;
}

describe("ZoomableImage", () => {
  beforeEach(() => {
    resetCaptured();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  describe("iOS", () => {
    beforeEach(() => {
      mocks.platformState.os = "ios";
    });

    it("configures ScrollView for native pinch-to-zoom, momentum pan, and swipe-down at 1x", () => {
      renderToStaticMarkup(React.createElement(ZoomableImage, { path: "/uploads/shot.png", accessibilityLabel: "shot.png" }));

      const scrollViews = findElements("ScrollView");
      expect(scrollViews).toHaveLength(1);
      const svProps = scrollViews[0]!.props;
      expect(svProps.maximumZoomScale).toBe(5);
      expect(svProps.minimumZoomScale).toBe(1);
      expect(svProps.bouncesZoom).toBe(true);
      expect(svProps.centerContent).toBe(true);
      expect(svProps.showsHorizontalScrollIndicator).toBe(false);
      expect(svProps.showsVerticalScrollIndicator).toBe(false);
      expect(svProps.alwaysBounceVertical).toBe(false);
      expect(svProps.alwaysBounceHorizontal).toBe(false);
      expect(svProps.contentInsetAdjustmentBehavior).toBe("never");
      expect(svProps.pinchGestureEnabled).toBe(true);
      expect(svProps.scrollEnabled).toBe(true);

      const outerView = findElements("View")[0]!;
      expect(outerView.props.style).toEqual([expect.objectContaining({ backgroundColor: VIEWER_BACKDROP }), undefined]);

      const images = findElements("Image");
      expect(images).toHaveLength(1);
      expect(images[0]!.props.resizeMode).toBe("contain");
      expect(images[0]!.props.accessibilityLabel).toBe("shot.png");
    });

    it("toggles 1x <-> 2.5x on double-tap around tap location and respects useReducedMotion", () => {
      const nowSpy = vi.spyOn(Date, "now");
      renderToStaticMarkup(React.createElement(ZoomableImage, { path: "/uploads/shot.png", accessibilityLabel: "shot.png" }));

      const outerView = findElements("View")[0]!;
      const onLayout = outerView.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void;
      onLayout({ nativeEvent: { layout: { width: 400, height: 800 } } });

      const pressable = findElements("Pressable")[0]!;
      const onPress = pressable.props.onPress as (e: { nativeEvent: { locationX: number; locationY: number } }) => void;

      nowSpy.mockReturnValue(1000);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      expect(mocks.scrollZoomCalls).toHaveLength(0);

      nowSpy.mockReturnValue(1180);
      onPress({ nativeEvent: { locationX: 204, locationY: 402 } });
      expect(mocks.scrollZoomCalls).toHaveLength(1);
      expect(mocks.scrollZoomCalls[0]).toEqual({
        rect: { x: 124, y: 242, width: 160, height: 320, animated: true },
        animated: true,
      });

      // Double-tap again while zoomed resets back to 1x full viewport.
      nowSpy.mockReturnValue(2000);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      nowSpy.mockReturnValue(2150);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      expect(mocks.scrollZoomCalls).toHaveLength(2);
      expect(mocks.scrollZoomCalls[1]).toEqual({
        rect: { x: 0, y: 0, width: 400, height: 800, animated: true },
        animated: true,
      });

      // Reduced motion disables zoom animation.
      resetCaptured();
      mocks.motionState.reduced = true;
      renderToStaticMarkup(React.createElement(ZoomableImage, { path: "/uploads/shot.png", accessibilityLabel: "shot.png" }));
      (findElements("View")[0]!.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void)({
        nativeEvent: { layout: { width: 400, height: 800 } },
      });
      const reducedPress = findElements("Pressable")[0]!.props.onPress as (e: {
        nativeEvent: { locationX: number; locationY: number };
      }) => void;
      nowSpy.mockReturnValue(3000);
      reducedPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      nowSpy.mockReturnValue(3100);
      reducedPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      expect(mocks.scrollZoomCalls[0]).toEqual({
        rect: { x: 120, y: 240, width: 160, height: 320, animated: false },
        animated: false,
      });
    });

    it("tracks pinch zoomScale from scroll events so subsequent double-tap zooms back out to 1x", () => {
      const nowSpy = vi.spyOn(Date, "now");
      renderToStaticMarkup(React.createElement(ZoomableImage, { path: "/uploads/shot.png" }));

      (findElements("View")[0]!.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void)({
        nativeEvent: { layout: { width: 400, height: 800 } },
      });
      const svProps = findElements("ScrollView")[0]!.props;
      (svProps.onScrollEndDrag as (e: { nativeEvent: { zoomScale: number } }) => void)({ nativeEvent: { zoomScale: 3.1 } });

      const onPress = findElements("Pressable")[0]!.props.onPress as (e: { nativeEvent: { locationX: number; locationY: number } }) => void;
      nowSpy.mockReturnValue(1000);
      onPress({ nativeEvent: { locationX: 100, locationY: 150 } });
      nowSpy.mockReturnValue(1150);
      onPress({ nativeEvent: { locationX: 100, locationY: 150 } });

      expect(mocks.scrollZoomCalls).toEqual([{ rect: { x: 0, y: 0, width: 400, height: 800, animated: true }, animated: true }]);
    });

    it("renders localUri images directly inside the zoomable ScrollView and supports double-tap zoom", () => {
      const nowSpy = vi.spyOn(Date, "now");
      renderToStaticMarkup(React.createElement(ZoomableImage, { localUri: "file:///tmp/photo.jpg", accessibilityLabel: "photo.jpg" }));

      const scrollViews = findElements("ScrollView");
      expect(scrollViews).toHaveLength(1);
      expect(scrollViews[0]!.props.maximumZoomScale).toBe(5);
      expect(scrollViews[0]!.props.pinchGestureEnabled).toBe(true);

      const images = findElements("Image");
      expect(images).toHaveLength(1);
      expect(images[0]!.props.source).toEqual({ uri: "file:///tmp/photo.jpg" });
      expect(images[0]!.props.resizeMode).toBe("contain");
      expect(images[0]!.props.accessibilityLabel).toBe("photo.jpg");

      (findElements("View")[0]!.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void)({
        nativeEvent: { layout: { width: 400, height: 800 } },
      });
      const onPress = findElements("Pressable")[0]!.props.onPress as (e: { nativeEvent: { locationX: number; locationY: number } }) => void;
      nowSpy.mockReturnValue(1000);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      nowSpy.mockReturnValue(1160);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      expect(mocks.scrollZoomCalls).toEqual([{ rect: { x: 120, y: 240, width: 160, height: 320, animated: true }, animated: true }]);

      nowSpy.mockReturnValue(2000);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      nowSpy.mockReturnValue(2160);
      onPress({ nativeEvent: { locationX: 200, locationY: 400 } });
      expect(mocks.scrollZoomCalls[1]).toEqual({ rect: { x: 0, y: 0, width: 400, height: 800, animated: true }, animated: true });
    });
  });

  describe("Android", () => {
    beforeEach(() => {
      mocks.platformState.os = "android";
    });

    function setupAndroid(viewport = { width: 400, height: 800 }, imageSize = { width: 1600, height: 800 }) {
      renderToStaticMarkup(React.createElement(ZoomableImage, { path: "/uploads/wide.png", accessibilityLabel: "wide.png" }));

      const outerView = findElements("View")[0]!;
      expect(outerView.props.style).toEqual([expect.objectContaining({ backgroundColor: VIEWER_BACKDROP }), undefined]);
      expect(outerView.props.accessibilityLabel).toBe("wide.png");

      const animatedView = findElements("Animated.View")[0]!;
      expect(animatedView.props.pointerEvents).toBe("none");
      expect(mocks.animatedStyles[0]).toEqual({
        transform: [{ translateX: 0 }, { translateY: 0 }, { scale: 1 }],
      });

      const onLayout = outerView.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void;
      onLayout({ nativeEvent: { layout: viewport } });

      const img = findElements("Image")[0]!;
      (img.props.onLoad as (e: { nativeEvent: { source: { width: number; height: number; uri: string } } }) => void)({
        nativeEvent: { source: { ...imageSize, uri: "https://example.com/uploads/wide.png" } },
      });

      const pan = mocks.captured.panConfig!;
      const [scale, translateX, translateY] = mocks.sharedValues;
      return { pan, scale: scale!, translateX: translateX!, translateY: translateY! };
    }

    it("supports two-finger pinch within 1x..5x, clamped pan while zoomed, and clean 2-to-1 finger handoff", () => {
      const { pan, scale, translateX, translateY } = setupAndroid();

      expect(pan.onStartShouldSetPanResponder?.({}, {})).toBe(true);
      expect(pan.onMoveShouldSetPanResponder?.({}, { numberActiveTouches: 1 })).toBe(false);
      expect(pan.onMoveShouldSetPanResponder?.({}, { numberActiveTouches: 2 })).toBe(true);

      // Start 2-finger pinch (distance = 100 at midpoint (200, 400)).
      pan.onPanResponderGrant?.(
        {
          nativeEvent: {
            touches: [
              { locationX: 150, locationY: 400 },
              { locationX: 250, locationY: 400 },
            ],
          },
        },
        {},
      );
      // Spread to distance = 250 -> 2.5x centered.
      pan.onPanResponderMove?.(
        {
          nativeEvent: {
            touches: [
              { locationX: 75, locationY: 400 },
              { locationX: 325, locationY: 400 },
            ],
          },
        },
        {},
      );
      expect(scale.value).toBe(2.5);
      expect(translateX.value).toBe(0);
      expect(translateY.value).toBe(0);

      // Pinch further beyond max -> clamped to 5x.
      pan.onPanResponderMove?.(
        {
          nativeEvent: {
            touches: [
              { locationX: -150, locationY: 400 },
              { locationX: 550, locationY: 400 },
            ],
          },
        },
        {},
      );
      expect(scale.value).toBe(5);

      // Lift one finger -> switches cleanly to pan without jumping.
      pan.onPanResponderMove?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      expect(scale.value).toBe(5);
      expect(translateX.value).toBe(0);

      // Drag far past bounds on wide 1600x800 image (fitted 400x200 -> at 5x, maxX = 800, maxY = 100).
      pan.onPanResponderMove?.({ nativeEvent: { touches: [{ locationX: 1400, locationY: 900 }] } }, {});
      expect(translateX.value).toBe(800);
      expect(translateY.value).toBe(100);

      pan.onPanResponderRelease?.({}, {});
      expect(pan.onMoveShouldSetPanResponder?.({}, { numberActiveTouches: 1 })).toBe(true);
      expect(pan.onPanResponderTerminationRequest?.({}, {})).toBe(false);

      // Re-pan while zoomed, then interrupt via terminate -> preserves clamped zoomed state.
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      pan.onPanResponderMove?.({ nativeEvent: { touches: [{ locationX: 0, locationY: 400 }] } }, {});
      pan.onPanResponderTerminate?.({}, {});
      expect(scale.value).toBe(5);
      expect(translateX.value).toBe(600);
    });

    it("transitions cleanly from 1-finger tap candidate into 2-finger pinch without jumping", () => {
      const { pan, scale } = setupAndroid();

      expect(pan.onPanResponderTerminationRequest?.({}, {})).toBe(true);
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 180, locationY: 400 }] } }, {});
      // Second finger lands -> initializes pinch baseline cleanly.
      pan.onPanResponderMove?.(
        {
          nativeEvent: {
            touches: [
              { locationX: 180, locationY: 400 },
              { locationX: 280, locationY: 400 },
            ],
          },
        },
        {},
      );
      expect(scale.value).toBe(1);
      expect(pan.onPanResponderTerminationRequest?.({}, {})).toBe(false);

      // Spread fingers 2x -> scales smoothly to 2x.
      pan.onPanResponderMove?.(
        {
          nativeEvent: {
            touches: [
              { locationX: 130, locationY: 400 },
              { locationX: 330, locationY: 400 },
            ],
          },
        },
        {},
      );
      expect(scale.value).toBe(2);

      // Terminate below zoomed threshold resets cleanly to 1x.
      pan.onPanResponderMove?.(
        {
          nativeEvent: {
            touches: [
              { locationX: 210, locationY: 400 },
              { locationX: 250, locationY: 400 },
            ],
          },
        },
        {},
      );
      pan.onPanResponderTerminate?.({}, {});
      expect(scale.value).toBe(1);
    });

    it("toggles 1x <-> 2.5x on double-tap and respects useReducedMotion", () => {
      const nowSpy = vi.spyOn(Date, "now");
      const { pan, scale, translateX, translateY } = setupAndroid();

      // First tap near right side (320, 400) on wide 1600x800 image (fitted 400x200, at 2.5x maxX=300, maxY=0).
      nowSpy.mockReturnValue(1000);
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 320, locationY: 400 }] } }, {});
      pan.onPanResponderRelease?.({}, {});
      expect(scale.value).toBe(1);

      // Second tap completes double-tap -> animated zoom to 2.5x.
      nowSpy.mockReturnValue(1160);
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 320, locationY: 400 }] } }, {});
      pan.onPanResponderRelease?.({}, {});
      expect(mocks.withTimingCalls).toHaveLength(3);
      expect(scale.value).toBe(2.5);
      expect(translateX.value).toBe(-300);
      expect(translateY.value).toBe(0);

      // Double-tap again -> resets to 1x.
      nowSpy.mockReturnValue(2000);
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      pan.onPanResponderRelease?.({}, {});
      nowSpy.mockReturnValue(2150);
      pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      pan.onPanResponderRelease?.({}, {});
      expect(scale.value).toBe(1);
      expect(translateX.value).toBe(0);
      expect(translateY.value).toBe(0);

      // Reduced motion skips withTiming and assigns directly.
      resetCaptured();
      mocks.motionState.reduced = true;
      const reduced = setupAndroid();
      nowSpy.mockReturnValue(3000);
      reduced.pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      reduced.pan.onPanResponderRelease?.({}, {});
      nowSpy.mockReturnValue(3120);
      reduced.pan.onPanResponderGrant?.({ nativeEvent: { touches: [{ locationX: 200, locationY: 400 }] } }, {});
      reduced.pan.onPanResponderRelease?.({}, {});
      expect(mocks.withTimingCalls).toHaveLength(0);
      expect(reduced.scale.value).toBe(2.5);
    });
  });
});

describe("ServerImage onImageSize", () => {
  beforeEach(() => {
    resetCaptured();
  });

  it("reports positive intrinsic dimensions on load and ignores empty dimensions", () => {
    const onImageSize = vi.fn();
    renderToStaticMarkup(React.createElement(ServerImage, { path: "/uploads/pic.png", onImageSize }));

    const img = findElements("Image")[0]!;
    const onLoad = img.props.onLoad as (e: { nativeEvent: { source: { width: number; height: number; uri: string } } }) => void;

    onLoad({ nativeEvent: { source: { width: 0, height: 100, uri: "https://example.com/uploads/pic.png" } } });
    expect(onImageSize).not.toHaveBeenCalled();

    onLoad({ nativeEvent: { source: { width: 1200, height: 800, uri: "https://example.com/uploads/pic.png" } } });
    expect(onImageSize).toHaveBeenCalledWith({ width: 1200, height: 800 });
  });
});

describe("FileScreen image viewer integration", () => {
  beforeEach(() => {
    resetCaptured();
    mocks.platformState.os = "ios";
  });

  const navigation = {
    setOptions: vi.fn(),
    goBack: vi.fn(),
  } as unknown as Parameters<typeof FileScreen>[0]["navigation"];

  it("renders ZoomableImage inside dark neutral viewer framing and keeps Share / Done header actions working", async () => {
    let headerOptions: Record<string, unknown> | null = null;
    const setOptions = vi.fn((opts: Record<string, unknown>) => {
      headerOptions = opts;
    });
    const goBack = vi.fn();
    const typedNav = {
      setOptions,
      goBack,
    } as unknown as Parameters<typeof FileScreen>[0]["navigation"];

    renderToStaticMarkup(
      React.createElement(FileScreen, {
        navigation: typedNav,
        route: { key: "File-1", name: "File", params: { path: "/uploads/diagram.HEIC", name: "diagram.HEIC", kind: "image" } },
      }),
    );

    expect(mocks.captured.screenProps?.padded).toBe(false);
    expect(mocks.captured.screenProps?.edges).toEqual([]);
    expect(mocks.captured.screenProps?.style).toEqual(expect.objectContaining({ backgroundColor: VIEWER_BACKDROP }));

    const scrollViews = findElements("ScrollView");
    expect(scrollViews).toHaveLength(1);
    const images = findElements("Image");
    expect(images).toHaveLength(1);
    expect(images[0]!.props.accessibilityLabel).toBe("diagram.HEIC");

    // Trigger FileScreen's header setup and verify Share and Done actions.
    for (const effect of mocks.captured.layoutEffects) effect();
    expect(setOptions).toHaveBeenCalledTimes(1);
    const headerLeft = headerOptions!.headerLeft as () => React.ReactElement;
    const headerRight = headerOptions!.headerRight as () => React.ReactElement;
    resetCaptured();
    renderToStaticMarkup(headerLeft());
    renderToStaticMarkup(headerRight());
    const pressables = findElements("Pressable");
    expect(pressables).toHaveLength(2);
    expect(pressables[0]!.props.accessibilityLabel).toBe("Share diagram.HEIC");
    expect(pressables[1]!.props.accessibilityLabel).toBe("Done");

    await (pressables[0]!.props.onPress as () => Promise<void> | void)();
    expect(mocks.shareCalls).toEqual([{ path: "/uploads/diagram.HEIC", name: "diagram.HEIC" }]);
    (pressables[1]!.props.onPress as () => void)();
    expect(goBack).toHaveBeenCalledTimes(1);
  });

  it("renders EmptyState instead of ZoomableImage for non-server paths or non-image files", () => {
    renderToStaticMarkup(
      React.createElement(FileScreen, {
        navigation,
        route: { key: "File-2", name: "File", params: { path: "https://example.com/a.png", name: "a.png", kind: "image" } },
      }),
    );
    expect(findElements("ScrollView")).toHaveLength(0);
    expect(mocks.captured.emptyStateProps?.title).toBe("a.png");

    resetCaptured();
    renderToStaticMarkup(
      React.createElement(FileScreen, {
        navigation,
        route: { key: "File-3", name: "File", params: { path: "/uploads/archive.zip", name: "archive.zip", kind: "file" } },
      }),
    );
    expect(findElements("ScrollView")).toHaveLength(0);
    expect(mocks.captured.screenProps?.edges).toEqual(["bottom"]);
    expect(mocks.captured.emptyStateProps?.title).toBe("archive.zip");
  });
});

describe("ZoomableImage localUri on Android", () => {
  beforeEach(() => {
    resetCaptured();
    mocks.platformState.os = "android";
  });

  it("renders localUri Image inside PanResponder viewport, handles onLoad dimensions, and pinches to zoom", () => {
    renderToStaticMarkup(React.createElement(ZoomableImage, { localUri: "file:///tmp/photo.jpg", accessibilityLabel: "photo.jpg" }));

    const outerView = findElements("View")[0]!;
    expect(outerView.props.accessibilityLabel).toBe("photo.jpg");

    const img = findElements("Image")[0]!;
    expect(img.props.source).toEqual({ uri: "file:///tmp/photo.jpg" });
    expect(img.props.resizeMode).toBe("contain");

    (outerView.props.onLayout as (e: { nativeEvent: { layout: { width: number; height: number } } }) => void)({
      nativeEvent: { layout: { width: 400, height: 800 } },
    });
    (img.props.onLoad as (e: { nativeEvent: { source: { width: number; height: number; uri: string } } }) => void)({
      nativeEvent: { source: { width: 1600, height: 800, uri: "file:///tmp/photo.jpg" } },
    });

    const pan = mocks.captured.panConfig!;
    const [scale, translateX, translateY] = mocks.sharedValues;
    pan.onPanResponderGrant?.(
      {
        nativeEvent: {
          touches: [
            { locationX: 150, locationY: 400 },
            { locationX: 250, locationY: 400 },
          ],
        },
      },
      { numberActiveTouches: 2 },
    );
    pan.onPanResponderMove?.(
      {
        nativeEvent: {
          touches: [
            { locationX: 100, locationY: 400 },
            { locationX: 300, locationY: 400 },
          ],
        },
      },
      { numberActiveTouches: 2 },
    );
    expect(scale!.value).toBeCloseTo(2, 4);
    expect(translateX!.value).toBeCloseTo(0, 4);
    expect(translateY!.value).toBeCloseTo(0, 4);
  });
});
