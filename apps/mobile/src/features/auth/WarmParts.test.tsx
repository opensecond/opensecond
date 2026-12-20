import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup: render } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};
/** The markup with its styles' quotes as they were written, so a test reads `"height":54`. */
const renderToStaticMarkup = (element: ReactElement) => render(element).replaceAll("&quot;", '"');

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, style, accessibilityState }: Props) {
    const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    const Tag = tag;
    return (
      <Tag
        data-testid={testID}
        aria-label={accessibilityLabel}
        aria-disabled={(accessibilityState as { disabled?: boolean } | undefined)?.disabled ? "true" : undefined}
        data-style={flat ? JSON.stringify(flat) : undefined}
      >
        {children}
      </Tag>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  Pressable: box("div"),
  ScrollView: box("div"),
  ActivityIndicator: () => <i data-spinner />,
  TextInput: ({ testID, placeholder, value }: Props) => (
    <input data-testid={testID} placeholder={placeholder as string} value={value as string} readOnly />
  ),
}));

vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 47, bottom: 34, left: 0, right: 0 }) }));

vi.mock("@/services", () => ({ prefsStore: { getState: () => ({ setLight: vi.fn() }) } }));

vi.mock("@/theme", () => ({
  monoFont: "Menlo",
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      background: "#F8F6F2",
      surface: "#FFFFFF",
      surfaceL2: "#FFFFFF",
      surfaceL3: "#F4F0E9",
      brand: "#1B1712",
      brandPressed: "#3A332A",
      onBrand: "#FFFFFF",
      statusErrorText: "#9E2A1F",
    },
    warm: {
      paper: "#FFFFFF",
      sun: "#FFB84D",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      waitingInk: "#1B1712",
      okDot: "#3BA56E",
      mintBg: "#E9F7F0",
      mintLine: "rgba(31, 122, 77, 0.18)",
      mintInk: "#17603C",
      circle: 44,
    },
  }),
}));

vi.mock("@/ui", () => ({
  GlassPill: box("div"),
  GlassCircle: ({ testID, label }: Props & { label: string }) => <div data-testid={testID} aria-label={label} />,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  LightSwitch: ({ testID }: Props) => <div data-testid={testID} data-light-switch />,
  TeammateAvatar: ({ role, size }: { role: string; size: number }) => <b data-role={role} data-size={size} />,
  Text: box("span"),
  EditorialHeading: ({ lead, serif }: { lead: string; serif: string }) => (
    <h1>
      {lead} <em>{serif}</em>
    </h1>
  ),
  FloatingTopBar: ({ left, right }: { left?: ReactNode; right?: ReactNode }) => (
    <nav>
      {left}
      {right}
    </nav>
  ),
  WarmGlow: () => <div data-glow />,
  floatingTopInset: (top: number) => top + 60,
}));

const { CAST_SPOTS, CastCluster, ChoiceRow, FootNote, InkPill, OutlinePill, SandField } = await import("./WarmParts");
const { PushPrimer } = await import("@/push/PushPrimer");

describe("the welcome's cast", () => {
  it("draws all five, the lead last (in front) and largest", () => {
    const html = renderToStaticMarkup(<CastCluster testID="cast" />);
    const roles = [...html.matchAll(/data-role="(\w+)"/g)].map((m) => m[1]);
    expect(roles).toEqual(["scout", "coder", "guard", "everyday", "lead"]);
    const lead = CAST_SPOTS.find((s) => s.role === "lead")!;
    expect(Math.max(...CAST_SPOTS.map((s) => s.size))).toBe(lead.size);
    expect(html).toContain('aria-label="Your five teammates"');
  });
});

describe("the setup pages' pills", () => {
  it("draws the ink pill in the brand ink, round and 54pt tall, and dims it while it can't be used", () => {
    const html = renderToStaticMarkup(<InkPill testID="go" label="Turn on notifications" onPress={() => {}} disabled />);
    expect(html).toContain("Turn on notifications");
    expect(html).toContain('"backgroundColor":"#1B1712"');
    expect(html).toContain('"height":54');
    expect(html).toContain('"borderRadius":999');
    expect(html).toContain('aria-disabled="true"');
  });

  it("shows a spinner in place of the words while busy", () => {
    const html = renderToStaticMarkup(<InkPill label="Pair" onPress={() => {}} loading />);
    expect(html).toContain("data-spinner");
    expect(html).not.toContain(">Pair<");
  });

  it("draws the outline pill on the card's fill with a hairline edge", () => {
    const html = renderToStaticMarkup(<OutlinePill label="Open" height={36} onPress={() => {}} />);
    expect(html).toContain('"height":36');
    expect(html).toContain('"borderWidth":1');
    expect(html).toContain('"backgroundColor":"#FFFFFF"');
  });
});

describe("a choice row", () => {
  it("has no hairline above the first row, one above the others, and its action word before the chevron", () => {
    const first = renderToStaticMarkup(<ChoiceRow first icon="cloud-outline" title="Ember Lite" action="Start" onPress={() => {}} />);
    const next = renderToStaticMarkup(
      <ChoiceRow icon="download-outline" title="Another computer" subtitle="Mac, Windows, or Linux" onPress={() => {}} />,
    );
    expect(first).toContain('"borderTopWidth":0');
    expect(next).toContain('"borderTopWidth":1');
    expect(first.indexOf("Start")).toBeLessThan(first.indexOf('data-icon="chevron-forward"'));
    expect(next).toContain('aria-label="Another computer, Mac, Windows, or Linux"');
  });
});

describe("the sand field and the foot note", () => {
  it("puts the field's icon before its input on a sand fill", () => {
    const html = renderToStaticMarkup(<SandField testID="addr" icon="server-outline" mono value="studio.local:18990" />);
    expect(html.indexOf('data-icon="server-outline"')).toBeLessThan(html.indexOf('data-testid="addr"'));
    expect(html).toContain('"backgroundColor":"#F8F6F2"');
  });

  it("sets the note after a lock", () => {
    const html = renderToStaticMarkup(<FootNote>Only your own devices can pair</FootNote>);
    expect(html.indexOf('data-icon="lock-closed-outline"')).toBeLessThan(html.indexOf("Only your own devices can pair"));
  });
});

describe("the notification ask after pairing", () => {
  it("shows the paired chip, the lead with a bell, the heading, two samples, and the two choices", () => {
    const html = renderToStaticMarkup(<PushPrimer pairedWith="Studio Mac" onTurnOn={() => {}} onNotNow={() => {}} onBack={() => {}} />);
    expect(html).toContain("Paired with Studio Mac");
    expect(html).toContain('data-icon="notifications-outline"');
    expect(html).toContain("Let me tap you when it’s <em>your turn.</em>");
    expect(html).toContain("What it looks like");
    expect([...html.matchAll(/data-role="(\w+)"/g)].map((m) => m[1])).toEqual(["lead", "lead", "coder"]);
    expect(html).toContain('data-testid="push-primer-turn-on"');
    expect(html).toContain('data-testid="push-primer-not-now"');
    expect(html).toContain('data-testid="push-primer-back"');
  });

  it("has no chip without a computer's name", () => {
    const html = renderToStaticMarkup(<PushPrimer onTurnOn={() => {}} onNotNow={() => {}} />);
    expect(html).not.toContain("push-primer-paired");
    expect(html).not.toContain("push-primer-back");
  });
});
