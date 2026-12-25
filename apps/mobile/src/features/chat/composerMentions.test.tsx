import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { castRoleFor, mentionTagColor } from "@/ui";
import { Markdown } from "@/ui/Markdown";
import { Composer } from "./Composer";
import { MentionList } from "./MentionList";
import { NBSP, prepareMentionTextForSend, tidyMentionText, type MentionCandidate } from "./mentions";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface CapturedElement {
  type: string;
  props: Record<string, unknown>;
}

const captured: CapturedElement[] = [];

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

const mockSchemeRef = vi.hoisted(() => ({ current: "dark" as "dark" | "light" }));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: mockSchemeRef.current,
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

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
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
  const passthrough = (tag: string) => {
    function MockSvgEl({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) {
      return React.createElement(tag, props, children);
    }
    return MockSvgEl;
  };
  return {
    default: passthrough("svg"),
    Svg: passthrough("svg"),
    Circle: passthrough("circle"),
    Defs: passthrough("defs"),
    Ellipse: passthrough("ellipse"),
    G: passthrough("g"),
    LinearGradient: passthrough("linearGradient"),
    Path: passthrough("path"),
    RadialGradient: passthrough("radialGradient"),
    Stop: passthrough("stop"),
  };
});

vi.mock("@/ui", async () => {
  const actual = await vi.importActual<typeof import("@/ui/AgentMentionChip")>("@/ui/AgentMentionChip");
  const cast = await vi.importActual<typeof import("@/ui/cast")>("@/ui/cast");
  return {
    ...actual,
    ...cast,
    ActionSheet: () => null,
    GlassPill: ({ children }: { children?: ReactNode }) => <div data-glass="true">{children}</div>,
    Icon: ({ name }: { name: string }) => <span data-icon={name} />,
    Text: ({ children, testID, style }: { children?: ReactNode; testID?: string; style?: unknown }) => {
      const styleObj = Array.isArray(style)
        ? Object.assign({}, ...(style.flat(Infinity) as unknown[]).filter(Boolean))
        : ((style as Record<string, unknown> | undefined) ?? undefined);
      return (
        <span data-testid={testID} data-dir={styleObj?.writingDirection} data-align={styleObj?.textAlign}>
          {children}
        </span>
      );
    },
  };
});

vi.mock("react-native", () => {
  const makeHost = (tag: string) => {
    const Host = ({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) => {
      captured.push({ type: tag, props: { ...props, children } });
      const styleObj = Array.isArray(props.style)
        ? Object.assign({}, ...(props.style.flat(Infinity) as unknown[]).filter(Boolean))
        : ((props.style as Record<string, unknown> | undefined) ?? undefined);
      if (tag === "Text") {
        return React.createElement(
          "span",
          {
            "data-testid": props.testID,
            "data-color": styleObj?.color,
            "data-dir": styleObj?.writingDirection,
            "data-align": styleObj?.textAlign,
            "aria-label": props.accessibilityLabel,
            role: props.accessibilityRole,
          },
          children,
        );
      }
      return React.createElement("div", { "data-testid": props.testID, "aria-label": props.accessibilityLabel }, children);
    };
    Host.displayName = `Mock${tag}`;
    return Host;
  };
  return {
    AccessibilityInfo: { announceForAccessibility: vi.fn() },
    ActivityIndicator: makeHost("ActivityIndicator"),
    Image: makeHost("Image"),
    Linking: { openURL: async () => undefined, openSettings: async () => undefined },
    PixelRatio: { getFontScale: () => 1 },
    Platform: { OS: "ios" },
    Pressable: makeHost("Pressable"),
    ScrollView: makeHost("ScrollView"),
    StyleSheet: {
      hairlineWidth: 1,
      absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
      create: <T extends Record<string, unknown>>(s: T) => s,
    },
    Text: makeHost("Text"),
    TextInput: makeHost("TextInput"),
    View: makeHost("View"),
  };
});

const candidates: MentionCandidate[] = [
  { id: "designer", name: "Product Designer", kind: "agent", here: true, handle: "Product-Designer" },
  { id: "theo", name: "Theo", kind: "agent", here: true, handle: "Theo" },
];

describe("mobile inline mention tags", () => {
  it("renders the tag once inline in the composer with no chip row and no hyphen", () => {
    captured.length = 0;
    const html = renderToStaticMarkup(
      React.createElement(Composer, {
        text: `@Product${NBSP}Designer `,
        setText: vi.fn(),
        placeholder: "Message general",
        onSend: vi.fn(),
        mentionables: (q: string) => candidates.filter((c) => c.name.toLowerCase().includes(q.toLowerCase())),
      }),
    );

    expect(html).not.toContain("composer-mention-chips");
    expect(html).not.toContain("composer-mention-chip");
    expect(html).toContain('data-testid="composer-inline-mention"');
    expect(html).toContain(`@Product${NBSP}Designer`);
    expect(html).not.toContain("@Product-Designer");
    expect(html).toContain('data-color="#7FD9AE"');
  });

  it("renders inline colored tags in bubbles for both spaced and legacy hyphenated names and calls onMentionPress", () => {
    captured.length = 0;
    const onMentionPress = vi.fn();
    const mentions = [{ id: "designer", handle: "Product-Designer", name: "Product Designer", role: "guard" as const }];

    const spacedHtml = renderToStaticMarkup(
      React.createElement(Markdown, {
        text: "Hey @Product Designer check this",
        taskRefs: true,
        mentions,
        onMentionPress,
      }),
    );
    expect(spacedHtml).toContain('data-testid="mention-tag"');
    expect(spacedHtml).toContain(`@Product${NBSP}Designer`);
    expect(spacedHtml).toContain('data-color="#7FD9AE"');
    expect(spacedHtml).not.toContain("mention-chip");

    const legacyHtml = renderToStaticMarkup(
      React.createElement(Markdown, {
        text: "Hey @Product-Designer check this",
        taskRefs: true,
        mentions,
        onMentionPress,
      }),
    );
    expect(legacyHtml).toContain(`@Product${NBSP}Designer`);
    expect(legacyHtml).not.toContain("@Product-Designer");

    const tagNode = captured.find((el) => el.type === "Text" && el.props.testID === "mention-tag");
    expect(tagNode).toBeDefined();
    (tagNode!.props.onPress as () => void)();
    expect(onMentionPress).toHaveBeenCalledWith(mentions[0]);
  });

  it("detects RTL paragraph direction after stripping leading @mention tags", () => {
    const mentions = [{ id: "designer", handle: "Product-Designer", name: "Product Designer", role: "guard" as const }];
    const html = renderToStaticMarkup(
      React.createElement(Markdown, {
        text: "@Product Designer مرحبا",
        taskRefs: true,
        mentions,
      }),
    );
    expect(html).toContain('data-dir="rtl"');
    expect(html).toContain('data-align="right"');
    expect(html).toContain(`\u2068@Product${NBSP}Designer\u2069`);
  });

  it("omits @handle subtitle in MentionList when no role exists and uses updated human tag colors", () => {
    const html = renderToStaticMarkup(
      React.createElement(MentionList, {
        items: [{ id: "designer", name: "Product Designer", kind: "agent", here: true, handle: "Product-Designer", role: null }],
        onPick: vi.fn(),
      }),
    );
    expect(html).toContain("Product Designer");
    expect(html).not.toContain("@Product-Designer");

    const humanHtml = renderToStaticMarkup(
      React.createElement(Markdown, {
        text: "cc @Maya",
        taskRefs: true,
        mentions: [{ id: "maya@example.com", handle: "Maya", name: "Maya", role: "human" as const }],
      }),
    );
    expect(humanHtml).toContain('data-color="#A9CBF6"');
  });

  it("leaves unknown names plain, keeps double-backtick code plain, and normalizes old dashed drafts", () => {
    const mentions = [{ id: "designer", handle: "Product-Designer", name: "Product Designer", role: "guard" as const }];
    const html = renderToStaticMarkup(
      React.createElement(Markdown, {
        text: "Not @Product Designers or @unknown or ``@Product Designer``",
        taskRefs: true,
        mentions,
      }),
    );
    expect(html).not.toContain('data-testid="mention-tag"');

    expect(tidyMentionText("@Product-Designer please check", candidates).text).toBe(`@Product${NBSP}Designer please check`);
  });

  it("renders no recipient label or chip row across no-tag, one-tag, and two-tag states in dark and light themes and formats wire payloads", () => {
    try {
      for (const scheme of ["dark", "light"] as const) {
        const designerColor = mentionTagColor(castRoleFor({ id: "designer", name: "Product Designer" }), scheme);
        const theoColor = mentionTagColor(castRoleFor({ id: "theo", name: "Theo" }), scheme);
        mockSchemeRef.current = scheme;
        for (const text of ["", `@Product${NBSP}Designer `, `@Product${NBSP}Designer and @Theo check`]) {
          const html = renderToStaticMarkup(
            React.createElement(Composer, {
              text,
              setText: vi.fn(),
              placeholder: "Message general",
              onSend: vi.fn(),
              mentionables: (q: string) => candidates.filter((c) => c.name.toLowerCase().includes(q.toLowerCase())),
            }),
          );
          expect(html).not.toContain("composer-to");
          expect(html).not.toContain("To:");
          expect(html).not.toContain("composer-mention-chips");
          expect(html).not.toContain("composer-mention-chip");
          if (text.includes("@Theo")) {
            expect(html).toContain(`data-color="${designerColor}"`);
            expect(html).toContain(`data-color="${theoColor}"`);
          }
        }
      }
    } finally {
      mockSchemeRef.current = "dark";
    }

    expect(prepareMentionTextForSend("Can you check the banner?", candidates)).toBe("Can you check the banner?");
    expect(prepareMentionTextForSend(`@Product${NBSP}Designer check the banner`, candidates)).toBe("@Product-Designer check the banner");
    expect(prepareMentionTextForSend(`@Product${NBSP}Designer and @Theo check the banner`, candidates)).toBe(
      "@Product-Designer and @Theo check the banner",
    );
  });
});
