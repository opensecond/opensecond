import React, { type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { FSI, NBSP, PDI, type MentionCandidate } from "@/plugins/agents/mentionsBridge";

type Lane = "sync" | "default";

interface Fragment {
  text: string;
  color?: string;
}

interface ShadowState {
  reactTreeFragments: Fragment[];
  mostRecentEventCount: number;
}

interface SelectionCall {
  start: number;
  end: number;
  eventCount: number;
  nativeText: string;
}

interface HookSlot {
  value: unknown;
  deps?: readonly unknown[];
  cleanup?: () => void;
}

interface PendingEffect {
  kind: "layout" | "passive";
  cb: () => void | (() => void);
  slot: HookSlot;
}

interface VirtualNode {
  type: unknown;
  props: Record<string, unknown>;
  children: unknown[];
}

const harness = vi.hoisted(() => {
  const slots: HookSlot[] = [];
  let cursor = 0;
  let activeLane: Lane = "default";
  let pendingEffects: PendingEffect[] = [];
  let queuedSync = false;
  let queuedDefault = false;
  let rafQueue: (() => void)[] = [];
  let storeText = "";
  let internalEventCount = 0;
  let internalEventCountSlot: HookSlot = { value: 0 };
  let nativeText = "";
  let nativeEventCount = 0;
  let nativeFragments: Fragment[] = [];
  let shadowState: ShadowState | null = null;
  let commitLog: { lane: Lane; eventCount: number; treeText: string; nativeText: string }[] = [];
  let selectionCalls: SelectionCall[] = [];
  let lastTextInputProps: Record<string, unknown> = {};
  let lastMentionListProps: Record<string, unknown> | null = null;
  let inputRefNode: {
    setSelection: (start: number, end: number) => void;
    clear: () => void;
    focus: () => void;
  } | null = null;

  const reset = (initialText = "") => {
    for (const s of slots) s.cleanup?.();
    slots.length = 0;
    cursor = 0;
    activeLane = "default";
    pendingEffects = [];
    queuedSync = false;
    queuedDefault = false;
    rafQueue = [];
    storeText = initialText;
    internalEventCount = 0;
    internalEventCountSlot = { value: 0 };
    nativeText = initialText;
    nativeEventCount = 0;
    nativeFragments = initialText ? [{ text: initialText, color: "#F5F2EC" }] : [];
    shadowState = null;
    commitLog = [];
    selectionCalls = [];
    lastTextInputProps = {};
    lastMentionListProps = null;
    inputRefNode = null;
  };

  return {
    slots,
    getCursor: () => cursor,
    setCursor: (n: number) => {
      cursor = n;
    },
    getActiveLane: () => activeLane,
    setActiveLane: (l: Lane) => {
      activeLane = l;
    },
    pendingEffects: () => pendingEffects,
    clearPendingEffects: () => {
      pendingEffects = [];
    },
    getQueuedSync: () => queuedSync,
    setQueuedSync: (v: boolean) => {
      queuedSync = v;
    },
    getQueuedDefault: () => queuedDefault,
    setQueuedDefault: (v: boolean) => {
      queuedDefault = v;
    },
    rafQueue: () => rafQueue,
    drainRaf: () => {
      const batch = rafQueue.splice(0, rafQueue.length);
      for (const fn of batch) fn();
    },
    getStoreText: () => storeText,
    setStoreText: (v: string) => {
      storeText = v;
    },
    getInternalEventCount: () => internalEventCount,
    setInternalEventCount: (v: number) => {
      internalEventCount = v;
    },
    internalEventCountSlot: () => internalEventCountSlot,
    getNativeText: () => nativeText,
    setNativeText: (v: string) => {
      nativeText = v;
    },
    getNativeEventCount: () => nativeEventCount,
    setNativeEventCount: (v: number) => {
      nativeEventCount = v;
    },
    getNativeFragments: () => nativeFragments,
    setNativeFragments: (f: Fragment[]) => {
      nativeFragments = f;
    },
    getShadowState: () => shadowState,
    setShadowState: (s: ShadowState | null) => {
      shadowState = s;
    },
    commitLog: () => commitLog,
    selectionCalls: () => selectionCalls,
    getLastTextInputProps: () => lastTextInputProps,
    setLastTextInputProps: (p: Record<string, unknown>) => {
      lastTextInputProps = p;
    },
    getLastMentionListProps: () => lastMentionListProps,
    setLastMentionListProps: (p: Record<string, unknown> | null) => {
      lastMentionListProps = p;
    },
    getInputRefNode: () => inputRefNode,
    setInputRefNode: (n: typeof inputRefNode) => {
      inputRefNode = n;
    },
    reset,
  };
});

function depsEqual(prev?: readonly unknown[], next?: readonly unknown[]): boolean {
  if (!prev || !next || prev.length !== next.length) return false;
  return prev.every((v, i) => Object.is(v, next[i]));
}

const pendingSlotUpdates = new Map<HookSlot, { lane: Lane; queue: unknown[] }>();

function enqueueSlotUpdate(slot: HookSlot, action: unknown, lane: Lane): void {
  let entry = pendingSlotUpdates.get(slot);
  if (!entry) {
    entry = { lane, queue: [] };
    pendingSlotUpdates.set(slot, entry);
  }
  entry.queue.push(action);
  if (lane === "sync") harness.setQueuedSync(true);
  else harness.setQueuedDefault(true);
}

function applySlotUpdates(lane: Lane): void {
  for (const [slot, entry] of pendingSlotUpdates.entries()) {
    if (lane === "default" || entry.lane === "sync") {
      let val = slot.value;
      for (const action of entry.queue) {
        val = typeof action === "function" ? (action as (prev: unknown) => unknown)(val) : action;
      }
      slot.value = val;
      pendingSlotUpdates.delete(slot);
      if (slot === harness.internalEventCountSlot()) {
        harness.setInternalEventCount(val as number);
      }
    }
  }
}

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  const nextSlot = (init?: () => unknown): HookSlot => {
    const idx = harness.getCursor();
    harness.setCursor(idx + 1);
    let slot = harness.slots[idx];
    if (!slot) {
      slot = { value: init ? init() : undefined };
      harness.slots[idx] = slot;
    }
    return slot;
  };
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => {
      const slot = nextSlot(() => (typeof initial === "function" ? (initial as () => T)() : initial));
      const setState = (action: T | ((prev: T) => T)) => {
        enqueueSlotUpdate(slot, action, harness.getActiveLane());
      };
      return [slot.value as T, setState] as const;
    },
    useRef: <T,>(initial: T) => {
      const slot = nextSlot(() => ({ current: initial }));
      return slot.value as { current: T };
    },
    useMemo: <T,>(factory: () => T, deps: readonly unknown[]) => {
      const slot = nextSlot();
      if (!depsEqual(slot.deps, deps)) {
        slot.value = factory();
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useCallback: <T extends (...args: never[]) => unknown>(fn: T, deps: readonly unknown[]) => {
      const slot = nextSlot();
      if (!depsEqual(slot.deps, deps)) {
        slot.value = fn;
        slot.deps = deps;
      }
      return slot.value as T;
    },
    useEffect: (cb: () => void | (() => void), deps?: readonly unknown[]) => {
      const slot = nextSlot();
      if (!deps || !depsEqual(slot.deps, deps)) {
        slot.deps = deps;
        harness.pendingEffects().push({ kind: "passive", cb, slot });
      }
    },
    useLayoutEffect: (cb: () => void | (() => void), deps?: readonly unknown[]) => {
      const slot = nextSlot();
      if (!deps || !depsEqual(slot.deps, deps)) {
        slot.deps = deps;
        harness.pendingEffects().push({ kind: "layout", cb, slot });
      }
    },
  };
});

vi.mock("expo-haptics", () => ({
  ImpactFeedbackStyle: { Light: "light" },
  impactAsync: async () => undefined,
}));

vi.mock("expo-clipboard", () => ({
  setStringAsync: async () => undefined,
}));

vi.mock("@/log", () => ({
  inBackground: () => undefined,
}));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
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
      borderDefault: "#3C3C3C",
      borderLight: "#2A2A2A",
      danger: "#F87171",
      warning: "#FFB84D",
      track: "#212121",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
    warm: { sun: "#FFB84D", sunInk: "#1B1712", glassEdge: "#2A2A2A" },
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
    },
  }),
}));

vi.mock("./useDictation", () => ({
  useDictation: () => ({
    listening: false,
    preparing: false,
    error: null,
    recorder: {},
    toggle: vi.fn(),
    discard: vi.fn(),
    clearError: vi.fn(),
  }),
}));

vi.mock("./useUploads", () => ({
  useUploads: () => ({
    uploads: [],
    files: [],
    sending: false,
    canScan: false,
    error: null,
    remove: vi.fn(),
    clearError: vi.fn(),
    takePhoto: vi.fn(),
    recordVideo: vi.fn(),
    scanDocument: vi.fn(),
    pickMedia: vi.fn(),
    pickFile: vi.fn(),
  }),
}));

vi.mock("./VoiceBar", () => ({
  ListeningPill: () => null,
  VoiceBar: () => null,
}));

vi.mock("./ComposerImageLightbox", () => ({
  ComposerImageLightbox: () => null,
}));

vi.mock("./QuoteView", () => ({
  QuoteView: () => null,
}));

vi.mock("@/plugins/agents/mentionsBridge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/plugins/agents/mentionsBridge")>();
  return {
    ...actual,
    LazyAgentsMentionList: function MockMentionList(props: Record<string, unknown>) {
      harness.setLastMentionListProps(props);
      return null;
    },
  };
});

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children }: { children?: ReactNode }) => children ?? null,
  },
  FadeIn: { duration: () => undefined },
  Easing: { bezier: () => undefined, inOut: () => undefined, sin: undefined },
  cancelAnimation: () => undefined,
  useAnimatedStyle: () => ({}),
  useReducedMotion: () => true,
  useSharedValue: (v: number) => ({ value: v }),
  withRepeat: () => 0,
  withSequence: () => 0,
  withSpring: (v: number) => v,
  withTiming: (v: number) => v,
}));

vi.mock("react-native-svg", () => {
  const none = () => null;
  return {
    default: none,
    Svg: none,
    Circle: none,
    Defs: none,
    Ellipse: none,
    G: none,
    LinearGradient: none,
    Path: none,
    RadialGradient: none,
    Stop: none,
  };
});

vi.mock("@/ui", async () => {
  const actual = await vi.importActual<typeof import("@/ui/MentionBadge")>("@/ui/MentionBadge");
  const cast = await vi.importActual<typeof import("@/ui/coreCast")>("@/ui/coreCast");
  return {
    ...actual,
    ...cast,
    ActionSheet: () => null,
    GlassPill: ({ children }: { children?: ReactNode }) => children ?? null,
    Icon: () => null,
    Text: ({ children }: { children?: ReactNode }) => children ?? null,
  };
});

vi.mock("react-native", () => ({
  AccessibilityInfo: { announceForAccessibility: vi.fn() },
  ActivityIndicator: "ActivityIndicator",
  Image: "Image",
  Linking: { openURL: async () => undefined, openSettings: async () => undefined },
  PixelRatio: { getFontScale: () => 1 },
  Platform: { OS: "ios" },
  Pressable: "Pressable",
  ScrollView: "ScrollView",
  StyleSheet: {
    hairlineWidth: 1,
    absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
    create: <T extends Record<string, unknown>>(s: T) => s,
  },
  Text: "RNText",
  TextInput: "RNTextInput",
  View: "RNView",
}));

const candidates: MentionCandidate[] = [
  { id: "designer", name: "Product Designer", kind: "agent", here: true, handle: "Product-Designer" },
  { id: "theo", name: "Theo", kind: "agent", here: true, handle: "Theo" },
];

const mentionables = (q: string) => (q.trim() ? candidates.filter((c) => c.name.toLowerCase().includes(q.toLowerCase())) : candidates);

function styleColor(style: unknown): string | undefined {
  if (!style) return undefined;
  const flat = Array.isArray(style) ? (style.flat(Infinity) as unknown[]) : [style];
  let color: string | undefined;
  for (const item of flat) {
    if (item && typeof item === "object" && "color" in item && typeof item.color === "string") {
      color = item.color;
    }
  }
  return color;
}

function collectFragments(node: unknown, inheritedColor?: string, out: Fragment[] = []): Fragment[] {
  if (node == null || typeof node === "boolean") return out;
  if (typeof node === "string" || typeof node === "number") {
    const str = String(node);
    if (str.length > 0) out.push({ text: str, color: inheritedColor });
    return out;
  }
  if (Array.isArray(node)) {
    for (const child of node) collectFragments(child, inheritedColor, out);
    return out;
  }
  if (React.isValidElement(node)) {
    const props = node.props as { style?: unknown; children?: ReactNode };
    const nextColor = styleColor(props.style) ?? inheritedColor;
    collectFragments(props.children, nextColor, out);
  }
  return out;
}

function fragmentsEqual(a: Fragment[], b: Fragment[]): boolean {
  return a.length === b.length && a.every((f, i) => f.text === b[i]!.text && f.color === b[i]!.color);
}

function walkTree(node: unknown): void {
  if (node == null || typeof node === "boolean" || typeof node === "string" || typeof node === "number") return;
  if (Array.isArray(node)) {
    for (const item of node) walkTree(item);
    return;
  }
  if (!React.isValidElement(node)) return;
  const el = node as VirtualNode & React.ReactElement;
  if (typeof el.type === "function") {
    const rendered = (el.type as (p: Record<string, unknown>) => unknown)(el.props);
    walkTree(rendered);
    return;
  }
  if (el.type === "RNTextInput") {
    harness.setLastTextInputProps(el.props);
    return;
  }
  if (el.props.children !== undefined) walkTree(el.props.children);
}

/** Models RN 0.88 `BaseTextInputShadowNode::updateStateIfNeeded` + `RCTTextInputComponentView::updateState:`. */
function commitToFabric(lane: Lane): void {
  const props = harness.getLastTextInputProps();
  const mostRecentEventCount = harness.getInternalEventCount();
  const reactTreeFragments =
    typeof props.value === "string"
      ? props.value
        ? [{ text: props.value, color: styleColor(props.style) }]
        : []
      : collectFragments(props.children, styleColor(props.style));

  const prev = harness.getShadowState();
  const isContentEqual = prev !== null && fragmentsEqual(prev.reactTreeFragments, reactTreeFragments);
  if (!isContentEqual) {
    const nextState: ShadowState = { reactTreeFragments, mostRecentEventCount };
    harness.setShadowState(nextState);
    if (harness.getNativeEventCount() === nextState.mostRecentEventCount) {
      harness.setNativeFragments(nextState.reactTreeFragments);
      harness.setNativeText(nextState.reactTreeFragments.map((f) => f.text).join(""));
    }
  }
  harness.commitLog().push({
    lane,
    eventCount: mostRecentEventCount,
    treeText: reactTreeFragments.map((f) => f.text).join(""),
    nativeText: harness.getNativeText(),
  });

  const refCountSnapshot = mostRecentEventCount;
  const refObj = {
    setSelection: (start: number, end: number) => {
      harness.selectionCalls().push({
        start,
        end,
        eventCount: refCountSnapshot,
        nativeText: harness.getNativeText(),
      });
    },
    clear: () => {
      harness.setNativeText("");
      harness.setNativeFragments([]);
    },
    focus: () => undefined,
  };
  harness.setInputRefNode(refObj);
  const refProp = props.ref as ((node: typeof refObj | null) => void) | { current: typeof refObj | null } | undefined;
  if (typeof refProp === "function") refProp(refObj);
  else if (refProp && typeof refProp === "object") refProp.current = refObj;
}

function renderOnce(lane: Lane = "default"): void {
  harness.setCursor(0);
  harness.clearPendingEffects();
  harness.setLastMentionListProps(null);
  const setText: React.Dispatch<React.SetStateAction<string>> = (change) => {
    const prev = harness.getStoreText();
    const next = typeof change === "function" ? change(prev) : change;
    if (next !== prev) {
      harness.setStoreText(next);
      // Zustand's `useSyncExternalStore` forces a synchronous React rerender (`SyncLane`).
      harness.setQueuedSync(true);
    }
  };
  const tree = Composer({
    text: harness.getStoreText(),
    setText,
    placeholder: "Message general",
    onSend: vi.fn(),
    mentionables,
  });
  walkTree(tree);
  commitToFabric(lane);
  const effects = harness.pendingEffects().slice();
  for (const eff of effects.filter((e) => e.kind === "layout")) {
    eff.slot.cleanup?.();
    const cleanup = eff.cb();
    eff.slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
  }
  for (const eff of effects.filter((e) => e.kind === "passive")) {
    eff.slot.cleanup?.();
    const cleanup = eff.cb();
    eff.slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
  }
}

function flushScheduler(): void {
  let guard = 0;
  while (harness.getQueuedSync() || harness.getQueuedDefault()) {
    guard += 1;
    if (guard > 20) throw new Error("Infinite render loop in Fabric sync test");
    if (harness.getQueuedSync()) {
      harness.setQueuedSync(false);
      applySlotUpdates("sync");
      renderOnce("sync");
    } else if (harness.getQueuedDefault()) {
      harness.setQueuedDefault(false);
      applySlotUpdates("default");
      renderOnce("default");
    }
  }
}

/** Models iOS `RCTTextInputComponentView` typing: native mutates text, bumps eventCount, fires `onChange` + `onSelectionChange`. */
function nativeType(nextText: string, nextSelection: number): void {
  harness.setNativeText(nextText);
  const nextEventCount = harness.getNativeEventCount() + 1;
  harness.setNativeEventCount(nextEventCount);
  harness.setActiveLane("default");
  const props = harness.getLastTextInputProps();
  (props.onChangeText as (t: string) => void)(nextText);
  enqueueSlotUpdate(harness.internalEventCountSlot(), nextEventCount, "default");
  (props.onSelectionChange as ((e: { nativeEvent: { selection: { start: number; end: number } } }) => void) | undefined)?.({
    nativeEvent: { selection: { start: nextSelection, end: nextSelection } },
  });
  flushScheduler();
  harness.drainRaf();
}

function pickProductDesigner(): void {
  const listProps = harness.getLastMentionListProps();
  expect(listProps).not.toBeNull();
  const onPick = listProps!.onPick as (c: MentionCandidate) => void;
  harness.setActiveLane("default");
  onPick(candidates[0]!);
  flushScheduler();
  harness.drainRaf();
}

describe("RN 0.88 Fabric TextInput synchronization", () => {
  const origRaf = globalThis.requestAnimationFrame;

  beforeEach(() => {
    pendingSlotUpdates.clear();
    harness.reset("");
    globalThis.requestAnimationFrame = (cb: FrameRequestCallback) => {
      harness.rafQueue().push(() => cb(0));
      return harness.rafQueue().length;
    };
  });

  afterEach(() => {
    globalThis.requestAnimationFrame = origRaf;
  });

  it("synchronizes colored text and post-punctuation caret for every auto-punctuation character after pick", () => {
    for (const p of [",", ".", "?", "!", ":", ";", ")"]) {
      pendingSlotUpdates.clear();
      harness.reset("");
      renderOnce();
      flushScheduler();
      harness.drainRaf();

      nativeType("@product d", 10);
      expect(harness.getLastMentionListProps()).not.toBeNull();

      pickProductDesigner();
      expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer `);
      expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer `);
      expect(harness.getNativeFragments().some((f) => f.text.includes(`@Product${NBSP}Designer`) && f.color === "#7FD9AE")).toBe(true);

      harness.selectionCalls().length = 0;
      harness.commitLog().length = 0;
      const beforeCommitEventCount = harness.getNativeEventCount();
      // Native inserts punctuation after the auto-space (len 19) and emits stale selection 19 before replacement.
      nativeType(`@Product${NBSP}Designer ${p}`, 19);

      // Commit #1 (SyncLane from Zustand) must NOT update `<TextInput>` children while eventCount is still stale.
      expect(harness.commitLog()[0]).toEqual({
        lane: "sync",
        eventCount: beforeCommitEventCount,
        treeText: `@Product${NBSP}Designer `,
        nativeText: `@Product${NBSP}Designer ${p}`,
      });
      // Commit #2 (DefaultLane) updates children and mostRecentEventCount together so Fabric applies `_setAttributedString:`.
      expect(harness.commitLog()[1]).toEqual({
        lane: "default",
        eventCount: beforeCommitEventCount + 1,
        treeText: `@Product${NBSP}Designer${p}`,
        nativeText: `@Product${NBSP}Designer${p}`,
      });

      expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer${p}`);
      expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer${p}`);
      expect(harness.getNativeFragments().some((f) => f.text.includes(`@Product${NBSP}Designer`) && f.color === "#7FD9AE")).toBe(true);
      expect(harness.selectionCalls().length).toBeGreaterThan(0);
      const lastSel = harness.selectionCalls().at(-1)!;
      expect(lastSel).toEqual({
        start: 18,
        end: 18,
        eventCount: beforeCommitEventCount + 1,
        nativeText: `@Product${NBSP}Designer${p}`,
      });

      // Typing immediately after the punctuation inserts after it (never before).
      nativeType(`@Product${NBSP}Designer${p}x`, 19);
      expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer${p}x`);
      expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer${p}x`);
    }
  });

  it("synchronizes mid-sentence single Backspace, hyphen tidy, and RTL FSI/PDI wrap on Commit #2", () => {
    harness.reset(`hi @Product${NBSP}Designer ok`);
    renderOnce();
    flushScheduler();
    harness.drainRaf();

    harness.selectionCalls().length = 0;
    const beforeDel = harness.getNativeEventCount();
    nativeType(`hi @Product${NBSP}Designe ok`, 19);
    expect(harness.getStoreText()).toBe("hi ok");
    expect(harness.getNativeText()).toBe("hi ok");
    expect(harness.selectionCalls().at(-1)).toEqual({
      start: 3,
      end: 3,
      eventCount: beforeDel + 1,
      nativeText: "hi ok",
    });

    // Live manual hyphen tidy converts to colored NBSP display name in native UITextView.
    pendingSlotUpdates.clear();
    harness.reset("");
    renderOnce();
    flushScheduler();
    nativeType("@Product-Designer", 17);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer`);
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer`);
    expect(harness.getNativeFragments().some((f) => f.text === `@Product${NBSP}Designer` && f.color === "#7FD9AE")).toBe(true);

    // Adding an RTL letter wraps the existing tag in FSI/PDI and updates native text cleanly.
    nativeType(`@Product${NBSP}Designer م`, 19);
    expect(harness.getStoreText()).toBe(`${FSI}@Product${NBSP}Designer${PDI} م`);
    expect(harness.getNativeText()).toBe(`${FSI}@Product${NBSP}Designer${PDI} م`);
  });

  it("forces Fabric updateState via fragment split when an out-of-band edit resolves to identical text", () => {
    harness.reset(`@Product${NBSP}Designer`);
    renderOnce();
    flushScheduler();
    harness.drainRaf();
    const initialFragmentCount = harness.getNativeFragments().length;

    // Simulate an orphan FSI mark typed/pasted at the start (stripped back to the exact same text;
    // `tidyMentionText` snaps the caret from inside the matched `\u2068@Name` span to its end, index 17).
    harness.selectionCalls().length = 0;
    nativeType(`${FSI}@Product${NBSP}Designer`, 1);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer`);
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer`);
    const splitFragmentCount = harness.getNativeFragments().length;
    expect(splitFragmentCount).not.toBe(initialFragmentCount);
    expect(harness.selectionCalls().at(-1)?.start).toBe(17);
    expect(harness.selectionCalls().at(-1)?.nativeText).toBe(`@Product${NBSP}Designer`);

    // A second identical-text resync flips fragment count back so Fabric re-applies `_setAttributedString:` again.
    harness.selectionCalls().length = 0;
    nativeType(`@Product${NBSP}Designer${PDI}`, 18);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer`);
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer`);
    expect(harness.getNativeFragments().length).toBe(initialFragmentCount);
    expect(harness.selectionCalls().at(-1)?.start).toBe(17);
    expect(harness.selectionCalls().at(-1)?.nativeText).toBe(`@Product${NBSP}Designer`);
  });

  it("ignores duplicate pre-commit multiline iOS Fabric onChange echoes after out-of-band rewrites", () => {
    const emitRawOnChangeWithEcho = (text: string, sel: number) => {
      harness.setNativeText(text);
      const nextCount = harness.getNativeEventCount() + 1;
      harness.setNativeEventCount(nextCount);
      harness.setActiveLane("default");
      const props = harness.getLastTextInputProps();
      const onChangeText = props.onChangeText as (t: string) => void;
      const onSel = props.onSelectionChange as ((e: { nativeEvent: { selection: { start: number; end: number } } }) => void) | undefined;
      onChangeText(text);
      enqueueSlotUpdate(harness.internalEventCountSlot(), nextCount, "default");
      onSel?.({ nativeEvent: { selection: { start: sel, end: sel } } });
      // iOS multiline `RCTTextInputComponentView::textInputDidChangeSelection` emits a second `onChange`
      // with the exact same pre-rewrite string before React commits the out-of-band update.
      const echoCount = harness.getNativeEventCount() + 1;
      harness.setNativeEventCount(echoCount);
      onChangeText(text);
      enqueueSlotUpdate(harness.internalEventCountSlot(), echoCount, "default");
      flushScheduler();
      harness.drainRaf();
      return echoCount;
    };

    pendingSlotUpdates.clear();
    harness.reset("");
    renderOnce();
    flushScheduler();
    harness.drainRaf();

    nativeType("@product d", 10);
    pickProductDesigner();
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer `);

    harness.selectionCalls().length = 0;
    const echoEventCount = emitRawOnChangeWithEcho(`@Product${NBSP}Designer ,`, 19);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer,`);
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer,`);
    expect(harness.getNativeFragments().some((f) => f.text.includes(`@Product${NBSP}Designer`) && f.color === "#7FD9AE")).toBe(true);
    expect(harness.selectionCalls().at(-1)).toEqual({
      start: 18,
      end: 18,
      eventCount: echoEventCount,
      nativeText: `@Product${NBSP}Designer,`,
    });

    // Follow-up typing inserts after the comma.
    nativeType(`@Product${NBSP}Designer,x`, 19);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer,x`);
    expect(harness.getNativeText()).toBe(`@Product${NBSP}Designer,x`);

    // Delete 'x', delete ',', then delete tag (with a duplicate echo on the atomic tag delete).
    nativeType(`@Product${NBSP}Designer,`, 18);
    nativeType(`@Product${NBSP}Designer`, 17);
    expect(harness.getStoreText()).toBe(`@Product${NBSP}Designer`);
    emitRawOnChangeWithEcho(`@Product${NBSP}Designe`, 16);
    expect(harness.getStoreText()).toBe("");
    expect(harness.getNativeText()).toBe("");
  });
});
