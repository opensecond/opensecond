import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { HomeRow } from "./model";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, style }: Props) {
    const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    const Tag = tag;
    return (
      <Tag data-testid={testID} aria-label={accessibilityLabel} data-style={flat ? JSON.stringify(flat) : undefined}>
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
  TextInput: ({ testID, placeholder }: Props) => <input data-testid={testID} placeholder={placeholder as string} />,
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "light",
    colors: { text: "#1B1712", textSecondary: "#5F564B", textTertiary: "#756B5F", surfaceL3: "#F5F0E7", borderLight: "#F0EBE3" },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { pill: 999 },
    type: { body: { fontSize: 17 } },
    borderWidth: 0.5,
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      sunSoft: "#FFEFD6",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      waitingInk: "#1B1712",
      pillRadius: 999,
      dockHeight: 54,
    },
  }),
}));

vi.mock("@/ui", () => ({
  GlassPill: box("div"),
  GlassCircle: ({ testID, label }: Props & { label: string }) => <div data-testid={testID} aria-label={label} />,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, state }: { role: string; state: string }) => <b data-role={role} data-state={state} />,
  Text: box("span"),
}));

vi.mock("react-native-reanimated", () => ({
  default: { View: box("div") },
  useAnimatedStyle: (fn: () => unknown) => fn(),
  useReducedMotion: () => false,
  useSharedValue: (v: number) => ({ value: v }),
  withSequence: (a: number) => a,
  withTiming: (v: number) => v,
}));

vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: Props) => <svg data-testid={testID}>{children}</svg>,
  Circle: ({ cx, cy, r, stroke }: { cx?: number; cy?: number; r?: number; stroke?: string }) => (
    <circle cx={cx} cy={cy} r={r} stroke={stroke} />
  ),
}));

vi.mock("@/features/notifications/ChannelIcon", () => ({
  ChannelIcon: ({ room, icon, working }: { room: number; icon: { kind: string } | null; working: boolean }) => (
    <b data-channel={room} data-icon-kind={icon?.kind} data-working={working} />
  ),
}));

const { HomeDock, HomeRowView, WaitingPill } = await import("./HomeParts");

const row = (extra: Partial<HomeRow> = {}): HomeRow => ({
  key: "teammate:1",
  room: 1,
  name: "Juniper",
  kind: "teammate",
  role: "lead",
  icon: null,
  state: "idle",
  preview: "Done with the draft",
  waiting: 0,
  waitingPreview: null,
  unread: 0,
  lastAt: null,
  space: null,
  ...extra,
});

describe("Home", () => {
  it("draws no Waiting pill while nothing waits", () => {
    expect(renderToStaticMarkup(<WaitingPill count={0} onPress={() => undefined} />)).toBe("");
  });

  it("draws Waiting (N) edged in the sun, a sun dot, and who waits, while something waits", () => {
    const html = renderToStaticMarkup(<WaitingPill count={3} summary="Coder, Calendar" onPress={() => undefined} />);
    expect(html).toContain('data-testid="home-waiting-pill"');
    expect(html).toContain("Waiting (3)");
    expect(html).toContain(" · Coder, Calendar");
    expect(html).toContain("#FFF6E4");
    expect(html).toContain("rgba(224, 148, 30, 0.42)");
    expect(html).toContain("#FFB84D");
  });

  it("puts a sun dot and the waiting line on a waiting teammate's row, and the last line on a quiet one", () => {
    const waiting = renderToStaticMarkup(
      <HomeRowView row={row({ waiting: 1, waitingPreview: "Approve the invoice", state: "waiting" })} onPress={() => undefined} />,
    );
    expect(waiting).toContain('data-testid="home-row-dot-1"');
    expect(waiting).toContain('data-testid="home-row-ring-1"');
    expect(waiting).toContain("Approve the invoice");
    // The sun dot sits at the row's right, not on the face.
    expect(waiting).toContain('data-state="idle"');
    expect(waiting).not.toContain("Done with the draft");

    const quiet = renderToStaticMarkup(<HomeRowView row={row()} onPress={() => undefined} />);
    expect(quiet).not.toContain("home-row-dot-1");
    expect(quiet).toContain("Done with the draft");

    const drafted = renderToStaticMarkup(
      <HomeRowView
        row={row({ waiting: 1, waitingPreview: "Approve the invoice", state: "waiting" })}
        draftPreview="Half typed"
        onPress={() => undefined}
      />,
    );
    expect(drafted).toContain('data-testid="home-row-draft-1"');
    expect(drafted).toContain("Draft: ");
    expect(drafted).toContain("Half typed");
    expect(drafted).toContain('data-testid="home-row-dot-1"');
  });

  it("draws a channel with its own icon, never a bot's face", () => {
    const icon = { kind: "badge" as const, glyph: "🚀", color: "#E0501E" };
    const channel = row({ kind: "channel", room: 7, name: "Team Updates", role: null, icon, state: "working" });
    const html = renderToStaticMarkup(<HomeRowView row={channel} onPress={() => undefined} />);
    expect(html).toContain('data-channel="7"');
    expect(html).toContain('data-icon-kind="badge"');
    expect(html).toContain('data-working="true"');
    expect(html).not.toContain("data-role=");
    expect(html).toContain("# Team Updates");
  });

  it("floats a dock of Apps and Search, and nothing else", () => {
    const html = renderToStaticMarkup(<HomeDock query="" onQuery={() => undefined} onApps={() => undefined} bottom={20} />);
    expect(html).toContain('data-testid="home-dock-apps"');
    expect(html).toContain('placeholder="Search"');
    expect(html).not.toMatch(/Needs you|Tasks/);
  });
});
