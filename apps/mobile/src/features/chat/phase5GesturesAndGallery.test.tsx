import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { computeTonightTimestamp, formatScheduledTimeLabel } from "@opensecond/client-sync/scheduledAndGestures";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface CapturedElement {
  type: string;
  props: Record<string, unknown>;
}

const captured: CapturedElement[] = [];
const platformState = vi.hoisted(() => ({ OS: "ios" as "ios" | "android" }));

interface PanMock {
  runOnJS: (flag: boolean) => PanMock;
  minDistance: (d: number) => PanMock;
  onStart: (fn: (e: { x: number; y: number }) => void) => PanMock;
  onUpdate: (fn: (e: { x: number; y: number }) => void) => PanMock;
  onEnd: (fn: (e: { translationY: number; velocityY: number }) => void) => PanMock;
  _handlers: {
    start?: (e: { x: number; y: number }) => void;
    update?: (e: { x: number; y: number }) => void;
    end?: (e: { translationY: number; velocityY: number }) => void;
  };
}

const createdPans: PanMock[] = [];

const hookHost = vi.hoisted(() => {
  interface HookSlot {
    value: unknown;
    deps?: readonly unknown[];
  }
  let enabled = false;
  let slots: HookSlot[] = [];
  let cursor = 0;
  let pendingEffects: (() => void)[] = [];

  const sameDeps = (a?: readonly unknown[], b?: readonly unknown[]) => {
    if (!a || !b || a.length !== b.length) return false;
    return a.every((v, i) => Object.is(v, b[i]));
  };

  return {
    enable() {
      enabled = true;
    },
    disable() {
      enabled = false;
    },
    reset() {
      slots = [];
      cursor = 0;
      pendingEffects = [];
    },
    beginRender() {
      cursor = 0;
      pendingEffects = [];
    },
    flushEffects() {
      const batch = pendingEffects.splice(0, pendingEffects.length);
      for (const eff of batch) eff();
    },
    isEnabled: () => enabled,
    useState<T>(init?: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] {
      const idx = cursor++;
      if (!slots[idx]) {
        slots[idx] = { value: typeof init === "function" ? (init as () => T)() : init };
      }
      const setState = (next: T | ((prev: T) => T)) => {
        const prev = slots[idx]!.value as T;
        slots[idx]!.value = typeof next === "function" ? (next as (p: T) => T)(prev) : next;
      };
      return [slots[idx]!.value as T, setState];
    },
    useRef<T>(init?: T): { current: T } {
      const idx = cursor++;
      if (!slots[idx]) {
        slots[idx] = { value: { current: init } };
      }
      return slots[idx]!.value as { current: T };
    },
    useMemo<T>(fn: () => T, deps?: readonly unknown[]): T {
      const idx = cursor++;
      if (!slots[idx] || !sameDeps(slots[idx]!.deps, deps)) {
        slots[idx] = { value: fn(), deps };
      }
      return slots[idx]!.value as T;
    },
    useCallback<T>(fn: T, deps?: readonly unknown[]): T {
      const idx = cursor++;
      if (!slots[idx] || !sameDeps(slots[idx]!.deps, deps)) {
        slots[idx] = { value: fn, deps };
      }
      return slots[idx]!.value as T;
    },
    useEffect(cb: () => void | (() => void), deps?: readonly unknown[]) {
      const idx = cursor++;
      if (!slots[idx] || !sameDeps(slots[idx]!.deps, deps)) {
        slots[idx] = { value: undefined, deps };
        pendingEffects.push(() => {
          cb();
        });
      }
    },
  };
});

vi.mock("react", async () => {
  const actual = await vi.importActual<typeof import("react")>("react");
  return {
    ...actual,
    useState: (init?: unknown) => (hookHost.isEnabled() ? hookHost.useState(init) : actual.useState(init)),
    useRef: (init?: unknown) => (hookHost.isEnabled() ? hookHost.useRef(init) : actual.useRef(init)),
    useMemo: (fn: () => unknown, deps?: readonly unknown[]) =>
      hookHost.isEnabled() ? hookHost.useMemo(fn, deps) : actual.useMemo(fn, deps as never),
    useCallback: (fn: unknown, deps?: readonly unknown[]) =>
      hookHost.isEnabled() ? hookHost.useCallback(fn, deps) : actual.useCallback(fn as never, deps as never),
    useEffect: (cb: () => void | (() => void), deps?: readonly unknown[]) =>
      hookHost.isEnabled() ? hookHost.useEffect(cb, deps) : actual.useEffect(cb, deps as never),
  };
});

const mediaMock = vi.hoisted(() => ({
  getPermissionsAsync: vi.fn(),
  requestPermissionsAsync: vi.fn(),
  getAssetsAsync: vi.fn(),
  presentPermissionsPickerAsync: vi.fn(),
}));

vi.mock("expo-media-library/legacy", () => mediaMock);

vi.mock("expo-image", () => ({
  Image: ({ source, contentFit, recyclingKey }: { source?: { uri?: string }; contentFit?: string; recyclingKey?: string }) => (
    <img src={source?.uri} data-content-fit={contentFit} data-recycling-key={recyclingKey} alt="" />
  ),
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 16, left: 0 }),
}));

vi.mock("react-native-gesture-handler", () => ({
  Gesture: {
    Pan: () => {
      const handlers: PanMock["_handlers"] = {};
      const pan: PanMock = {
        _handlers: handlers,
        runOnJS: () => pan,
        minDistance: () => pan,
        onStart: (fn) => {
          handlers.start = fn;
          return pan;
        },
        onUpdate: (fn) => {
          handlers.update = fn;
          return pan;
        },
        onEnd: (fn) => {
          handlers.end = fn;
          return pan;
        },
      };
      createdPans.push(pan);
      return pan;
    },
  },
  GestureDetector: ({ gesture, children }: { gesture: PanMock; children?: ReactNode }) => {
    captured.push({ type: "GestureDetector", props: { gesture } });
    return <div data-gesture="true">{children}</div>;
  },
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID, style }: { children?: ReactNode; testID?: string; style?: unknown }) => {
      captured.push({ type: "Animated.View", props: { testID, style } });
      return (
        <div data-testid={testID} data-style={JSON.stringify(style)}>
          {children}
        </div>
      );
    },
  },
  useReducedMotion: () => true,
  useSharedValue: (initial: number) => ({ value: initial }),
  useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
  withSpring: (value: number) => value,
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  MOTION: { instant: 90, fast: 140, base: 180 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "dark",
    colors: {
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
      accent: "#FFB84D",
      surface: "#141414",
      surfaceRaised: "#212121",
      border: "#2A2A2A",
      danger: "#F87171",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
    warm: { sun: "#FFB84D", sunInk: "#1B1712" },
  }),
}));

vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <span data-icon={name} />,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));

vi.mock("react-native", () => {
  const makeHost = (tag: string) => {
    const Host = ({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) => {
      captured.push({ type: tag, props: { ...props, children } });
      return <div data-testid={props.testID as string | undefined}>{children}</div>;
    };
    Host.displayName = `Mock${tag}`;
    return Host;
  };
  return {
    ActivityIndicator: makeHost("ActivityIndicator"),
    Dimensions: { get: () => ({ width: 390, height: 844 }) },
    FlatList: ({
      data,
      renderItem,
    }: {
      data: readonly unknown[];
      renderItem: (info: { item: unknown; index: number }) => ReactElement | null;
    }) => (
      <div data-testid="flatlist">
        {data.map((item, index) => (
          <div key={index}>{renderItem({ item, index })}</div>
        ))}
      </div>
    ),
    Modal: ({ visible, children }: { visible?: boolean; children?: ReactNode }) => (visible ? <div>{children}</div> : null),
    Platform: {
      get OS() {
        return platformState.OS;
      },
    },
    Pressable: makeHost("Pressable"),
    StyleSheet: { hairlineWidth: 1, absoluteFill: {}, create: <T,>(s: T) => s },
    View: makeHost("View"),
  };
});

function createHooksHost<P extends object>(Component: (props: P) => ReactElement | null, initialProps: P) {
  let props = initialProps;
  hookHost.reset();

  return {
    async render(nextProps?: P) {
      if (nextProps) props = nextProps;
      captured.length = 0;
      createdPans.length = 0;
      hookHost.enable();
      hookHost.beginRender();
      let tree: ReactElement | null = null;
      try {
        tree = Component(props);
        if (tree && typeof tree.type === "function") {
          tree = (tree.type as (p: unknown) => ReactElement | null)(tree.props);
        }
        hookHost.flushEffects();
      } finally {
        hookHost.disable();
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
      return tree;
    },
    reset() {
      hookHost.reset();
    },
  };
}

type AnyReactElement = ReactElement<Record<string, unknown>>;

function findElements(node: unknown, predicate: (el: AnyReactElement) => boolean, out: AnyReactElement[] = []): AnyReactElement[] {
  if (!node || typeof node !== "object") return out;
  if (Array.isArray(node)) {
    for (const child of node) findElements(child, predicate, out);
    return out;
  }
  const el = node as AnyReactElement;
  if ("type" in el && "props" in el && el.props && typeof el.props === "object") {
    if (predicate(el)) out.push(el);
    findElements(el.props.children, predicate, out);
  }
  return out;
}

const { SendOptionsSheet, ScheduledMessagesBar } = await import("./SendOptionsSheet");
const { PullBackAction } = await import("./PullBackAction");
const { InAppPhotoGallery } = await import("./InAppPhotoGallery");

describe("Phase 5B-3 SendOptionsSheet & ScheduledMessagesBar", () => {
  beforeEach(() => {
    captured.length = 0;
  });

  it("shows Now and Tonight when idle, and invokes onSelect with option.sendAt for Tonight", () => {
    const now = new Date(2026, 11, 31, 14, 0, 0);
    const onSelect = vi.fn();
    const onClose = vi.fn();

    const html = renderToStaticMarkup(<SendOptionsSheet visible isBusy={false} now={now} onSelect={onSelect} onClose={onClose} />);
    expect(html).toContain('data-testid="mobile-send-options-sheet"');
    expect(html).toContain('data-testid="mobile-send-option-now"');
    expect(html).not.toContain('data-testid="mobile-send-option-after_this"');
    expect(html).toContain('data-testid="mobile-send-option-tonight"');
    expect(html).toContain("Tonight");

    const tonightBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-send-option-tonight");
    expect(tonightBtn).toBeDefined();
    (tonightBtn!.props.onPress as () => void)();
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: "tonight", sendAt: computeTonightTimestamp(now) }));
  });

  it("shows After this one when busy and marks Now as interrupt mode", () => {
    const now = new Date(2026, 11, 31, 14, 0, 0);
    const onSelect = vi.fn();

    const html = renderToStaticMarkup(<SendOptionsSheet visible isBusy now={now} onSelect={onSelect} onClose={vi.fn()} />);
    expect(html).toContain('data-testid="mobile-send-option-after_this"');
    expect(html).toContain("After this one");

    const nowBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-send-option-now");
    const afterBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-send-option-after_this");
    (nowBtn!.props.onPress as () => void)();
    (afterBtn!.props.onPress as () => void)();
    expect(onSelect).toHaveBeenNthCalledWith(1, expect.objectContaining({ id: "now", mode: "interrupt" }));
    expect(onSelect).toHaveBeenNthCalledWith(2, expect.objectContaining({ id: "after_this", mode: "queue" }));
  });

  it("renders ScheduledMessagesBar with formatted time label and cancel action", () => {
    const now = new Date(2026, 11, 31, 14, 0, 0);
    const deliverAt = computeTonightTimestamp(now);
    const onCancel = vi.fn();

    expect(renderToStaticMarkup(<ScheduledMessagesBar items={[]} now={now} onCancel={onCancel} />)).toBe("");

    const html = renderToStaticMarkup(
      <ScheduledMessagesBar
        items={[
          {
            id: 42,
            roomId: 1,
            text: "Check the nightly build",
            deliverAt,
            status: "pending",
            createdAt: now.toISOString(),
          },
        ]}
        now={now}
        onCancel={onCancel}
      />,
    );
    expect(html).toContain('data-testid="mobile-scheduled-messages-bar"');
    expect(html).toContain(formatScheduledTimeLabel(deliverAt, now));
    expect(html).toContain("Check the nightly build");

    const cancelBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-scheduled-cancel-btn");
    expect(cancelBtn).toBeDefined();
    (cancelBtn!.props.onPress as () => void)();
    expect(onCancel).toHaveBeenCalledWith(42);
  });
});

describe("Phase 5B-3 PullBackAction", () => {
  beforeEach(() => {
    captured.length = 0;
  });

  it("shows Pull back on own message before assistant reply and invokes onPullBack", () => {
    const onPullBack = vi.fn();
    const html = renderToStaticMarkup(
      <PullBackAction messageId={10} allMessages={[{ id: 10, mine: true, text: "Wait" }]} onPullBack={onPullBack} />,
    );
    expect(html).toContain('data-testid="mobile-pull-back-btn"');
    expect(html).toContain("Pull back");

    const btn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-pull-back-btn");
    expect(btn).toBeDefined();
    (btn!.props.onPress as () => void)();
    expect(onPullBack).toHaveBeenCalledWith(10);
  });

  it("hides Pull back after an assistant reply lands or for non-own messages", () => {
    const afterReply = renderToStaticMarkup(
      <PullBackAction
        messageId={10}
        allMessages={[
          { id: 10, mine: true, text: "Hello" },
          { id: 11, mine: false, text: "Hi there" },
        ]}
        onPullBack={vi.fn()}
      />,
    );
    expect(afterReply).toBe("");

    const notMine = renderToStaticMarkup(
      <PullBackAction messageId={11} allMessages={[{ id: 11, mine: false, text: "Hi there" }]} onPullBack={vi.fn()} />,
    );
    expect(notMine).toBe("");
  });
});

describe("Phase 5B-3 InAppPhotoGallery", () => {
  beforeEach(() => {
    captured.length = 0;
    createdPans.length = 0;
    platformState.OS = "ios";
    mediaMock.getPermissionsAsync.mockReset();
    mediaMock.requestPermissionsAsync.mockReset();
    mediaMock.getAssetsAsync.mockReset();
    mediaMock.presentPermissionsPickerAsync.mockReset();
  });

  it("returns null on Android, invokes onFallbackSystemPicker, and never calls expo-media-library", async () => {
    platformState.OS = "android";
    const onFallback = vi.fn();
    const host = createHooksHost(InAppPhotoGallery, {
      visible: true,
      keyboardHeight: 300,
      onSelectPhotos: vi.fn(),
      onClose: vi.fn(),
      onFallbackSystemPicker: onFallback,
    });

    const tree = await host.render();
    expect(tree).toBeNull();
    expect(onFallback).toHaveBeenCalledTimes(1);
    expect(mediaMock.getPermissionsAsync).not.toHaveBeenCalled();
    expect(mediaMock.requestPermissionsAsync).not.toHaveBeenCalled();
    expect(mediaMock.getAssetsAsync).not.toHaveBeenCalled();
    expect(mediaMock.presentPermissionsPickerAsync).not.toHaveBeenCalled();
  });

  it("renders recent photos on iOS, shows Limited Library banner, supports multi-select attach, and honors detent transitions", async () => {
    platformState.OS = "ios";
    const assets = [
      { id: "p1", uri: "file:///photos/1.jpg", filename: "1.jpg" },
      { id: "p2", uri: "file:///photos/2.jpg", filename: "2.jpg" },
      { id: "p3", uri: "file:///photos/3.jpg", filename: "3.jpg" },
    ];
    mediaMock.getPermissionsAsync.mockResolvedValue({ granted: true, accessPrivileges: "limited" });
    mediaMock.getAssetsAsync.mockResolvedValue({ assets });
    mediaMock.presentPermissionsPickerAsync.mockResolvedValue(undefined);

    const onSelectPhotos = vi.fn();
    const onClose = vi.fn();
    const host = createHooksHost(InAppPhotoGallery, {
      visible: true,
      keyboardHeight: 312,
      onSelectPhotos,
      onClose,
    });

    // Initial mount kicks off async media loading
    await host.render();
    await vi.waitFor(() => {
      expect(mediaMock.getAssetsAsync).toHaveBeenCalledTimes(1);
    });
    // Flush final setAssets/setLoading microtasks and re-render
    await new Promise((resolve) => setTimeout(resolve, 0));
    const loadedTree = await host.render();

    const gallery = findElements(loadedTree, (el) => el.props.testID === "ios-in-app-photo-gallery")[0];
    expect(gallery).toBeDefined();
    const styleArr = gallery!.props.style as Record<string, unknown>[];
    expect(styleArr).toEqual(expect.arrayContaining([expect.objectContaining({ height: 312 })]));

    // Limited Library banner & "Select more photos" button
    expect(findElements(loadedTree, (el) => el.props.testID === "ios-gallery-limited-banner")).toHaveLength(1);
    const selectMoreBtn = findElements(loadedTree, (el) => el.props.testID === "ios-gallery-select-more-btn")[0];
    expect(selectMoreBtn).toBeDefined();
    (selectMoreBtn!.props.onPress as () => void)();
    await Promise.resolve();
    await Promise.resolve();
    expect(mediaMock.presentPermissionsPickerAsync).toHaveBeenCalledTimes(1);

    // Recent assets rendered with expo-image
    const flatList = findElements(loadedTree, (el) => Array.isArray(el.props.data))[0];
    expect(flatList).toBeDefined();
    const renderItem = flatList!.props.renderItem as (info: { item: (typeof assets)[number] }) => AnyReactElement;
    const item1 = renderItem({ item: assets[0]! });
    const item2 = renderItem({ item: assets[1]! });
    expect(item1.props.testID).toBe("ios-gallery-item-p1");

    // Multi-select two photos and attach
    (item1.props.onPress as () => void)();
    (item2.props.onPress as () => void)();
    const selectedTree = await host.render();
    const attachBtn = findElements(selectedTree, (el) => el.props.testID === "ios-gallery-attach-btn")[0];
    expect(attachBtn).toBeDefined();
    (attachBtn!.props.onPress as () => void)();
    expect(onSelectPhotos).toHaveBeenCalledWith(["file:///photos/1.jpg", "file:///photos/2.jpg"]);
    expect(onClose).toHaveBeenCalledTimes(1);

    // Two-detent drag handle transitions: keyboard -> expanded -> keyboard -> closed
    onClose.mockClear();
    const getHandlePan = (tree: ReactNode): PanMock | undefined => {
      const detectors = findElements(tree, (el) => el.props.gesture !== undefined);
      return detectors[0]?.props.gesture as PanMock | undefined;
    };
    const handlePan = getHandlePan(selectedTree);
    expect(handlePan).toBeDefined();
    handlePan!._handlers.end?.({ translationY: -120, velocityY: -600 });
    const expandedTree = await host.render();
    const expandedGallery = findElements(expandedTree, (el) => el.props.testID === "ios-in-app-photo-gallery")[0];
    const expandedHeight = (expandedGallery!.props.style as Record<string, unknown>[]).find((s) => typeof s?.height === "number")?.height;
    expect(expandedHeight).toBeGreaterThan(312);

    const expandedHandlePan = getHandlePan(expandedTree);
    expandedHandlePan!._handlers.end?.({ translationY: 100, velocityY: 550 });
    const collapsedTree = await host.render();
    const collapsedGallery = findElements(collapsedTree, (el) => el.props.testID === "ios-in-app-photo-gallery")[0];
    const collapsedHeight = (collapsedGallery!.props.style as Record<string, unknown>[]).find((s) => typeof s?.height === "number")?.height;
    expect(collapsedHeight).toBe(312);

    const collapsedHandlePan = getHandlePan(collapsedTree);
    collapsedHandlePan!._handlers.end?.({ translationY: 120, velocityY: 700 });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
