import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearMarkdownCache,
  getMarkdownCacheStats,
  parseBlocks as realParseBlocks,
  type Block,
  type BlockOptions,
} from "@/ui/markdownParse";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const spy = vi.hoisted(() => ({
  parseBlocksCalls: 0,
}));

vi.mock("@/ui/markdownParse", async () => {
  const actual = await vi.importActual<typeof import("@/ui/markdownParse")>("@/ui/markdownParse");
  let localCache = actual.createMarkdownCache({
    maxEntries: actual.MARKDOWN_CACHE_MAX_ENTRIES,
    parseBlocksFn: (text: string, options?: BlockOptions): Block[] => {
      spy.parseBlocksCalls += 1;
      return actual.parseBlocks(text, options);
    },
  });
  return {
    ...actual,
    parseBlocks: (text: string, options?: BlockOptions): Block[] => {
      spy.parseBlocksCalls += 1;
      return actual.parseBlocks(text, options);
    },
    getCachedBlocks: (text: string, cacheKey?: string, options?: BlockOptions) => localCache.getCachedBlocks(text, cacheKey, options),
    clearMarkdownCache: () => {
      spy.parseBlocksCalls = 0;
      localCache.clear();
    },
    getMarkdownCacheStats: () => localCache.stats(),
  };
});

vi.mock("expo-clipboard", () => ({
  setStringAsync: vi.fn(async () => undefined),
}));

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#111111",
      textSecondary: "#666666",
      textTertiary: "#999999",
      accent: "#E0501E",
      accentSoft: "#FDECE6",
      surface: "#FFFFFF",
      surfaceRaised: "#F5F5F5",
      border: "#DDDDDD",
      done: "#1E7F4F",
      needsYou: "#9A5B00",
      onBubbleMine: "#111111",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    warm: { userBubble: "#EEE8DD" },
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
      chat: { fontSize: 14.5, lineHeight: 22, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
    },
  }),
}));

vi.mock("react-native", () => ({
  Linking: { openURL: vi.fn(async () => undefined) },
  Platform: { OS: "ios" },
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children }: { children?: ReactNode }) => <div>{children}</div> },
  useReducedMotion: () => true,
}));

vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Svg: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Line: () => null,
  Path: () => null,
  Text: () => null,
  Circle: () => null,
  Defs: () => null,
  Ellipse: () => null,
  G: () => null,
  LinearGradient: () => null,
  RadialGradient: () => null,
  Stop: () => null,
}));

vi.mock("@/ui", async () => {
  const { Markdown } = await import("@/ui/Markdown");
  return {
    Face: () => null,
    Icon: () => null,
    Markdown,
    TeammateAvatar: () => null,
    Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  };
});
vi.mock("@/features/files/ServerImage", () => ({
  ServerImage: () => null,
}));
vi.mock("./warmChat", () => ({ useWarmChat: () => true }));
vi.mock("./TraceRow", () => ({ TraceRow: () => null }));
vi.mock("./Attachments", () => ({ Attachments: () => null }));
vi.mock("./QuoteView", () => ({ QuoteView: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./DelegationGroupCard", () => ({ DelegationGroupCard: () => null }));
vi.mock("./chatCard", () => ({ chatInk: () => "#111111" }));
vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#EEEEEE" }));

const { AssistantBubble } = await import("./Bubbles");

describe("AssistantBubble memoized Markdown parsing", () => {
  beforeEach(() => {
    clearMarkdownCache();
  });

  it("parses blocks at most once per unique (messageId, text) across re-renders and recycled remounts", () => {
    const md = "## Summary\n\nFirst sentence. Second sentence. Third sentence.\n\n- item one\n- item two";
    const expectedBlocks = realParseBlocks(md, { split: true });
    expect(expectedBlocks.length).toBeGreaterThan(2);
    clearMarkdownCache();

    const html1 = renderToStaticMarkup(
      <AssistantBubble messageId={101} at="2026-12-24T10:00:00Z" text={md} onLink={vi.fn()} taskStatus={() => undefined} />,
    );
    expect(html1).toContain("Summary");
    expect(spy.parseBlocksCalls).toBe(1);
    expect(getMarkdownCacheStats().blockMisses).toBe(1);
    expect(getMarkdownCacheStats().blockHits).toBe(0);

    // Re-render with changed visual state and recycled mount with the same message identity and text.
    renderToStaticMarkup(
      <AssistantBubble
        messageId={101}
        at="2026-12-24T10:00:00Z"
        text={md}
        pinned
        highlighted
        workedMs={12_000}
        onLink={vi.fn()}
        taskStatus={() => undefined}
      />,
    );
    expect(spy.parseBlocksCalls).toBe(1);
    expect(getMarkdownCacheStats().blockMisses).toBe(1);
    expect(getMarkdownCacheStats().blockHits).toBe(1);

    // Editing text under the same messageId invalidates the cached AST and parses once for the new text.
    const updated = "## Summary\n\nUpdated body.";
    renderToStaticMarkup(
      <AssistantBubble messageId={101} at="2026-12-24T10:00:00Z" text={updated} onLink={vi.fn()} taskStatus={() => undefined} />,
    );
    expect(spy.parseBlocksCalls).toBe(2);
    expect(getMarkdownCacheStats().blockMisses).toBe(2);
  });
});
