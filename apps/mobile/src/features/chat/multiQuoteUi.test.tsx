import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { AssistantBubble, UserBubble } from "./Bubbles";
import { Composer } from "./Composer";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("expo-clipboard", () => ({
  setStringAsync: vi.fn(async () => undefined),
}));

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  ActivityIndicator: () => <span data-spinner="true" />,
  Image: ({ accessibilityLabel }: { accessibilityLabel?: string }) => <img alt={accessibilityLabel ?? ""} />,
  Linking: { openSettings: vi.fn() },
  Pressable: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </button>
  ),
  ScrollView: ({ children, horizontal, testID }: { children?: ReactNode; horizontal?: boolean; testID?: string }) => (
    <div data-testid={testID} data-scroll="true" data-horizontal={String(Boolean(horizontal))}>
      {children}
    </div>
  ),
  StyleSheet: {
    hairlineWidth: 1,
    absoluteFill: {},
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  TextInput: ({ value, placeholder }: { value?: string; placeholder?: string }) => (
    <textarea defaultValue={value} placeholder={placeholder} />
  ),
  View: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

vi.mock("react-native-reanimated", () => {
  function MockAnimatedView({ children, testID }: { children?: ReactNode; testID?: string }) {
    return <div data-testid={testID}>{children}</div>;
  }
  return {
    default: { View: MockAnimatedView },
    View: MockAnimatedView,
    FadeIn: { duration: () => undefined },
    FadeOut: { duration: () => undefined },
    LinearTransition: { duration: () => undefined },
    useReducedMotion: () => false,
  };
});
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { fast: 140, base: 180 },
  useTheme: () => ({
    scheme: "dark" as const,
    chatStyle: "open" as const,
    colors: {
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#23262E",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#818CF8",
      accentSoft: "#1E1B4B",
      primary: "#818CF8",
      onPrimary: "#FFFFFF",
      bubbleMine: "#23262E",
      onBubbleMine: "#F2F3F5",
      bubbleTheirs: "#181A1F",
      track: "#181A1F",
      raised: "#23262E",
      raisedEdge: "#343844",
      outline: "#343844",
      danger: "#F87171",
      warning: "#FBBF24",
      done: "#34D399",
      needsYou: "#FBBF24",
      onStatus: "#FFFFFF",
    },
    radius: { xs: 4, sm: 8, md: 12, lg: 16, pill: 999 },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    type: {
      body: { fontSize: 16 },
      callout: { fontSize: 15 },
      footnote: { fontSize: 13 },
      caption: { fontSize: 12 },
    },
  }),
}));

vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  GlassPill: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Icon: ({ name }: { name: string }) => <span data-icon={name} />,
  Markdown: ({ text }: { text: string }) => <div>{text}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

vi.mock("./useDictation", () => ({
  useDictation: () => ({ listening: false, preparing: false, error: null, clearError: vi.fn(), toggle: vi.fn(), discard: vi.fn() }),
}));

vi.mock("./useUploads", () => ({
  useUploads: () => ({
    uploads: [],
    files: [],
    sending: false,
    error: null,
    clearError: vi.fn(),
    canScan: false,
    takePhoto: vi.fn(),
    recordVideo: vi.fn(),
    scanDocument: vi.fn(),
    pickMedia: vi.fn(),
    pickFile: vi.fn(),
    remove: vi.fn(),
  }),
}));

vi.mock("./VoiceBar", () => ({ VoiceBar: () => null, ListeningPill: () => null }));
vi.mock("./ComposerImageLightbox", () => ({ ComposerImageLightbox: () => null }));
vi.mock("./Attachments", () => ({ Attachments: () => null }));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./TraceRow", () => ({ TraceRow: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("@/features/files/ServerImage", () => ({ ServerImage: () => null }));

describe("Mobile multi-quote Composer and Bubble rendering", () => {
  it("renders horizontal composer quote cards with Reply pill, remove actions, and Clear affordance without N quotes header", () => {
    const quotes = [
      { id: 10, mine: false, text: "First quoted excerpt", quoted: true },
      { id: 10, mine: false, text: "Second quoted excerpt", quoted: true },
      { id: 11, mine: true, text: "Third whole message" },
      { id: 12, mine: false, text: "Fourth quoted excerpt", quoted: true },
    ];

    const html = renderToStaticMarkup(
      <Composer
        text=""
        setText={vi.fn()}
        placeholder="Message"
        quotes={quotes}
        onRemoveQuote={vi.fn()}
        onClearQuotes={vi.fn()}
        onSend={vi.fn()}
      />,
    );

    expect(html).toContain('data-testid="composer-reply-bar"');
    expect(html).toContain('data-testid="composer-reply-chip"');
    expect(html).toContain('data-testid="quote-card-pill"');
    expect(html).toContain(">Reply<");
    expect(html).not.toContain("4 quotes");
    expect(html).not.toContain("#10");
    expect(html).toContain('aria-label="Remove quote 1"');
    expect(html).toContain('aria-label="Remove quote 4"');
    expect(html).toContain('data-testid="composer-clear-all-quotes"');
    expect(html).toContain("First quoted excerpt");
    expect(html).toContain("Second quoted excerpt");
    expect(html).toContain("Third whole message");
    expect(html).toContain("Fourth quoted excerpt");
    expect(html).toContain('data-scroll="true"');
    expect(html).toContain('data-horizontal="true"');
  });

  it("renders horizontal quote cards on UserBubble and AssistantBubble and falls back cleanly to single/legacy reply", () => {
    const multiHtml = renderToStaticMarkup(
      <UserBubble
        text="Reply to both"
        reply={{ id: 5, mine: false, text: "Point A", quoted: true }}
        quotes={[
          { id: 5, mine: false, text: "Point A", quoted: true },
          { id: 6, mine: true, text: "Point B" },
        ]}
        onLink={vi.fn()}
        onQuote={vi.fn()}
      />,
    );

    expect(multiHtml).toContain('data-testid="bubble-quotes-scroll"');
    expect(multiHtml).toContain('data-horizontal="true"');
    expect(multiHtml).toContain('data-testid="quote-card-pill"');
    expect(multiHtml).toContain(">Reply<");
    expect(multiHtml).not.toContain("#5");
    expect(multiHtml).toContain("Point A");
    expect(multiHtml).toContain("Point B");
    expect(multiHtml).toContain("Reply to both");

    const legacyHtml = renderToStaticMarkup(
      <UserBubble text="Legacy answer" reply={{ id: 2, mine: false, text: "Single legacy target" }} onLink={vi.fn()} onQuote={vi.fn()} />,
    );
    expect(legacyHtml).not.toContain('data-testid="bubble-quotes-scroll"');
    expect(legacyHtml).toContain('data-testid="quote-card-pill"');
    expect(legacyHtml).toContain("Single legacy target");
    expect(legacyHtml).toContain("Legacy answer");

    const assistantHtml = renderToStaticMarkup(
      <AssistantBubble
        text="Assistant answer"
        quotes={[
          { id: 7, mine: true, text: "Clause X", quoted: true },
          { id: 8, mine: false, text: "Clause Y", quoted: true },
        ]}
        onLink={vi.fn()}
        onQuote={vi.fn()}
        taskStatus={() => undefined}
      />,
    );
    expect(assistantHtml).toContain('data-testid="bubble-quotes-scroll"');
    expect(assistantHtml).toContain("Clause X");
    expect(assistantHtml).toContain("Clause Y");
  });

  it("stacks commented quotes on a sent bubble, each comment under its own excerpt", () => {
    const html = renderToStaticMarkup(
      <UserBubble
        text=""
        quotes={[
          { id: 5, mine: false, text: "Ship on Friday", quoted: true, comment: "why not Thursday?" },
          { id: 5, mine: false, text: "Write the docs", quoted: true },
        ]}
        onLink={vi.fn()}
        onQuote={vi.fn()}
      />,
    );
    expect(html).toContain('data-testid="bubble-quotes-stack"');
    expect(html).not.toContain('data-testid="bubble-quotes-scroll"');
    expect(html).not.toContain('data-testid="quote-card-pill"');
    const first = html.indexOf("Ship on Friday");
    const comment = html.indexOf("why not Thursday?");
    const second = html.indexOf("Write the docs");
    expect(first).toBeGreaterThan(-1);
    expect(comment).toBeGreaterThan(first);
    expect(second).toBeGreaterThan(comment);
    expect(html.match(/why not Thursday\?/g)).toHaveLength(1);
  });
});
