import { BrowserScreen, type BrowserMobileUiKit } from "@opensecond/ext-browser/mobile";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserInfo, BrowserInput } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel }: Props) {
    const Tag = tag;
    return (
      <Tag data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </Tag>
    );
  }
  return Box;
}

const mock = vi.hoisted(() => ({
  browser: undefined as BrowserInfo | undefined,
  sessionUrl: "https://stream.example.com" as string | null,
  onInput: vi.fn<(input: BrowserInput) => void>(),
  pressed: new Map<string, () => void>(),
}));

const testUiKit: BrowserMobileUiKit = {
  theme: {
    scheme: "light",
    colors: {
      background: "#F8F6F2",
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      surface: "#FFFFFF",
      surfaceRaised: "#F4F0E9",
      surfaceL2: "#FFFFFF",
      surfaceL3: "#F4F0E9",
      border: "#E7E1D7",
      borderDefault: "#E7E1D7",
      borderHeavy: "#D6CEC1",
      danger: "#C4382A",
      working: "#2F7FCB",
      sun: "#FFB84D",
      sunInk: "#1B1712",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      glassShadow: "#3C280A",
      okDot: "#3BA56E",
      work: "#2F7FCB",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { sm: 6, md: 12, lg: 16 },
    minTap: 44,
    circleSize: 44,
    calloutFontSize: 16,
  },
  platformOs: "ios",
  insets: { top: 59, right: 0, bottom: 34, left: 0 },
  floatingTopInset: (top: number, circle = 44) => top + 4 + circle + 12,
  View: box("div"),
  Pressable: ({ children, testID, accessibilityLabel, onPress }: Props) => {
    if (accessibilityLabel && typeof onPress === "function") mock.pressed.set(accessibilityLabel, onPress as () => void);
    return (
      <div data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </div>
    );
  },
  Text: box("span"),
  TextInput: () => <input />,
  ActivityIndicator: () => <i data-spinner="true" />,
  KeyboardStickyView: box("div"),
  StatusBar: () => null,
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button type="button">{label}</button>,
  PillButton: ({ testID, label, accessibilityLabel, onPress }) => {
    if (accessibilityLabel) mock.pressed.set(accessibilityLabel, onPress);
    return (
      <button type="button" data-testid={testID} aria-label={accessibilityLabel} onClick={onPress}>
        {label}
      </button>
    );
  },
  FloatingTopBar: ({ left, center, testID }) => (
    <header data-testid={testID}>
      {left}
      {center}
    </header>
  ),
  GlassCircle: ({ label }) => <button type="button" aria-label={label} />,
  GlassPill: box("div"),
  Icon: ({ name }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, name, size }) => <b data-face={role} data-face-size={size} aria-label={name} />,
  TitleCapsule: ({ title, leading, accessibilityLabel }) => (
    <h1 aria-label={accessibilityLabel}>
      {leading}
      {title}
    </h1>
  ),
  WebView: () => <div data-live-view="true" />,
};

const info = (extra: Partial<BrowserInfo> = {}): BrowserInfo => ({
  connected: true,
  url: "https://www.example.com/book",
  title: "Book a room",
  control: "agent",
  ...extra,
});

function render(): string {
  return renderToStaticMarkup(
    <BrowserScreen
      uiKit={testUiKit}
      info={mock.browser ?? info()}
      device="this-phone"
      session={mock.sessionUrl ? { url: mock.sessionUrl, user: "u", password: "p", mode: "view" } : undefined}
      sessionError={false}
      stateLoaded
      navigation={{ openRoute: vi.fn(), openSettings: vi.fn(), goBack: vi.fn() }}
      onInput={mock.onInput}
      onRetrySession={vi.fn()}
    />,
  );
}

describe("the live browser on the phone", () => {
  beforeEach(() => {
    mock.sessionUrl = "https://stream.example.com";
    mock.onInput.mockClear();
    mock.pressed.clear();
  });

  it("floats back and the Live browser capsule over the page card, with the address row and who drives badged", () => {
    mock.browser = info({ driver: "Maya" });
    const html = render();
    expect(html).toContain('data-testid="browser-top-bar"');
    expect(html).toContain('aria-label="Close the browser"');
    expect(html).toContain('aria-label="Live browser, live"');
    expect(html).toContain('data-testid="browser-status"');
    expect(html).toContain("Maya is driving");
    expect(html).toContain('data-testid="browser-page"');
    expect(html).toContain('aria-label="Address example.com"');
    expect(html).toContain("example.com");
    expect(html).toContain("/book");
    expect(html).toContain('data-live-view="true"');
    expect(html).toContain('data-testid="browser-agent-badge"');
    expect(html).toContain('data-face-size="18"');
    expect(html).not.toContain('data-testid="browser-ask"');
    expect(html).toContain("Take over");
  });

  it("asks you at its foot while it waits on you: the handoff, and Yes, continue gives it back", () => {
    mock.browser = info({ control: "owner", device: "this-phone", handoff: "The room is $430 for two nights.", driver: "Everyday" });
    const html = render();
    expect(html).toContain("Paused · waiting on you");
    expect(html).toContain('data-testid="browser-ask"');
    expect(html).toContain("Everyday paused.");
    expect(html).toContain("The room is $430 for two nights.");
    expect(html).toContain('aria-label="Give back: Everyday continues"');
    expect(html).toContain("Yes, continue");
    expect(html).not.toContain("Take over");
    expect(html).not.toContain(">Give back</button>");
    expect(html).not.toContain('data-testid="browser-agent-badge"');
  });

  it("offers Dismiss beside Take over while nobody took it, and Dismiss gives it back at once", () => {
    mock.browser = info({ control: "owner", device: "", handoff: "Sign in to the bank.", driver: "Everyday" });
    const html = render();
    expect(html).toContain('data-testid="browser-dismiss"');
    expect(html).toContain("Dismiss");
    expect(html).toContain("Take over");
    expect(html).not.toContain("Yes, continue");
    mock.pressed.get("Dismiss: gives the browser back to Everyday")!();
    expect(mock.onInput.mock.calls).toEqual([[{ kind: "handback" }]]);
  });

  it("drops the live dot while the stream isn't up", () => {
    mock.browser = info();
    mock.sessionUrl = null;
    const html = render();
    expect(html).toContain('aria-label="Live browser"');
    expect(html).not.toContain("Live browser, live");
    expect(html).toContain("Watching");
  });
});
