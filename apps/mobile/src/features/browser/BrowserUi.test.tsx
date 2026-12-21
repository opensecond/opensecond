import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserInfo } from "@/api";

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
  mutate: vi.fn(),
  pressed: new Map<string, () => void>(),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
  View: box("div"),
  Pressable: ({ children, testID, accessibilityLabel, onPress }: Props) => {
    if (accessibilityLabel) mock.pressed.set(accessibilityLabel, onPress as () => void);
    return (
      <div data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </div>
    );
  },
  TextInput: () => <input />,
  ActivityIndicator: () => <i data-spinner="true" />,
}));

vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) }));
vi.mock("react-native-keyboard-controller", () => ({ KeyboardStickyView: box("div") }));
vi.mock("expo-status-bar", () => ({ StatusBar: () => null }));
vi.mock("expo-clipboard", () => ({ getStringAsync: vi.fn(async () => "") }));
vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("@tanstack/react-query", () => ({
  QueryClient: class {},
  useQuery: () => ({
    data: mock.sessionUrl ? { url: mock.sessionUrl, user: "u", password: "p", mode: "view" } : undefined,
    isError: false,
  }),
  useMutation: () => ({ mutate: mock.mutate, error: null, isPending: false, reset: vi.fn() }),
  useQueryClient: () => ({ invalidateQueries: vi.fn(async () => undefined) }),
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/services", () => ({ api: { browser: { session: vi.fn(), input: vi.fn() } } }));
vi.mock("@/state/hooks", () => ({ usePrefs: (sel: (s: { room: number }) => unknown) => sel({ room: 1 }) }));
vi.mock("@/state/queries", () => ({ useOpenSecondState: () => ({ data: { browser: mock.browser } }) }));
vi.mock("./browserDevice", () => ({ useBrowserDevice: () => "this-phone" }));
vi.mock("./LiveView", () => ({ LiveView: () => <div data-live-view="true" /> }));
vi.mock("./DriveKeys", () => ({ DriveKeys: () => null }));
vi.mock("./FileRequestNote", () => ({ FileRequestNote: () => <div data-file-request="true" /> }));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#F8F6F2",
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      surfaceL2: "#FFFFFF",
      surfaceL3: "#F4F0E9",
      borderDefault: "#E7E1D7",
      borderHeavy: "#D6CEC1",
      danger: "#C4382A",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    type: { callout: { fontSize: 16 } },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      glassShadow: "#3C280A",
      okDot: "#3BA56E",
      work: "#2F7FCB",
      circle: 44,
    },
  }),
}));

vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button type="button">{label}</button>,
  FloatingTopBar: ({ left, center, testID }: { left?: ReactNode; center?: ReactNode; testID?: string }) => (
    <header data-testid={testID}>
      {left}
      {center}
    </header>
  ),
  GlassCircle: ({ label }: { label: string }) => <button type="button" aria-label={label} />,
  GlassPill: box("div"),
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, name, size }: { role: string; name: string; size: number }) => (
    <b data-face={role} data-face-size={size} aria-label={name} />
  ),
  Text: box("span"),
  TitleCapsule: ({ title, leading, accessibilityLabel }: { title: string; leading?: ReactNode; accessibilityLabel?: string }) => (
    <h1 aria-label={accessibilityLabel}>
      {leading}
      {title}
    </h1>
  ),
  floatingTopInset: (top: number, circle = 44) => top + 4 + circle + 12,
}));

const { BrowserScreen } = await import("./BrowserScreen");

const info = (extra: Partial<BrowserInfo> = {}): BrowserInfo => ({
  connected: true,
  url: "https://www.example.com/book",
  title: "Book a room",
  control: "agent",
  ...extra,
});

function render(): string {
  const navigation = { goBack: vi.fn() } as never;
  return renderToStaticMarkup(<BrowserScreen navigation={navigation} route={{ key: "b", name: "Browser" } as never} />);
}

describe("the live browser on the phone", () => {
  beforeEach(() => {
    mock.sessionUrl = "https://stream.example.com";
    mock.mutate.mockClear();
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
    // Nobody asked you anything: no decision card, and the foot offers Take over.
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
    // You already hold it: no Take over, and the foot's own Give back makes way for the card's.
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
    expect(mock.mutate.mock.calls).toEqual([[{ kind: "handback" }]]);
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
