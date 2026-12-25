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
      chipBg: "#F4F0E9",
      chipSelectedBg: "#FFE9C2",
      chipSelectedInk: "#8A5200",
      pillRadius: 999,
      dockHeight: 54,
    },
  }),
}));

vi.mock("@/ui", () => ({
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

const { ChatsSearchBar, HomeRowView, SpaceChipsRow } = await import("./HomeParts");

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

describe("Chats UI parts", () => {
  it("renders waiting dot, unread badge, draft preview, Space tag, and search highlight properly", () => {
    const waiting = renderToStaticMarkup(
      <HomeRowView row={row({ waiting: 1, waitingPreview: "Approve the invoice", state: "waiting" })} onPress={() => undefined} />,
    );
    expect(waiting).toContain('data-testid="home-row-dot-1"');
    expect(waiting).toContain('data-testid="home-row-ring-1"');
    expect(waiting).toContain("Approve the invoice");
    expect(waiting).toContain('data-state="idle"');

    const unread = renderToStaticMarkup(<HomeRowView row={row({ room: 9, unread: 3 })} onPress={() => undefined} />);
    expect(unread).toContain('data-testid="home-row-unread-9"');
    expect(unread).toContain(">3<");

    const muted = renderToStaticMarkup(<HomeRowView row={row({ room: 9, unread: 3 })} muted onPress={() => undefined} />);
    expect(muted).not.toContain("home-row-unread-9");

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

    const disambiguated = renderToStaticMarkup(
      <HomeRowView
        row={row({ kind: "channel", room: 7, name: "issues", role: null, isIssues: true, waiting: 2 })}
        spaceTag="Product Studio"
        onPress={() => undefined}
      />,
    );
    expect(disambiguated).toContain("# ");
    expect(disambiguated).toContain("issues");
    expect(disambiguated).toContain("Product Studio");
    expect(disambiguated).not.toContain("home-row-dot-7");

    const searched = renderToStaticMarkup(
      <HomeRowView
        row={row({ room: 5, name: "Launch" })}
        query="typesense"
        matchedSnippet="Pick Typesense today"
        onPress={() => undefined}
      />,
    );
    expect(searched).toContain("Typesense");
    expect(searched).toContain("#8A5200");
  });

  it("draws a channel with its own icon, never a bot's face", () => {
    const icon = { kind: "badge" as const, glyph: "🚀", color: "#E0501E" };
    const channel = row({ kind: "channel", room: 7, name: "Team Updates", role: null, icon, state: "working" });
    const html = renderToStaticMarkup(<HomeRowView row={channel} onPress={() => undefined} />);
    expect(html).toContain('data-channel="7"');
    expect(html).toContain('data-icon-kind="badge"');
    expect(html).toContain('data-working="true"');
    expect(html).not.toContain("data-role=");
  });

  it("renders Space filter chips with counts and trailing + New Space chip", () => {
    const html = renderToStaticMarkup(
      <SpaceChipsRow
        spaces={[
          { id: 1, name: "Product Studio", kind: "shared", personal: false, createdAt: "2026-12-01T00:00:00Z" },
          { id: 2, name: "Home", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
        ]}
        counts={
          new Map([
            [1, 3],
            [2, 0],
          ])
        }
        value={null}
        onChange={() => undefined}
        onAddSpace={() => undefined}
      />,
    );
    expect(html).toContain('data-testid="space-chip-all"');
    expect(html).toContain('data-testid="space-chip-1"');
    expect(html).toContain('data-testid="space-chip-count-1"');
    expect(html).toContain('data-testid="space-chip-2"');
    expect(html).not.toContain('data-testid="space-chip-count-2"');
    expect(html).toContain('data-testid="space-chip-add"');
    expect(html).toContain('aria-label="New Space"');
  });

  it("renders search bar with Cancel only while searching", () => {
    const idle = renderToStaticMarkup(
      <ChatsSearchBar
        value=""
        placeholder="Search"
        accessibilityLabel="Search chats"
        searching={false}
        onFocus={() => undefined}
        onChangeText={() => undefined}
        onCancel={() => undefined}
        onClear={() => undefined}
      />,
    );
    expect(idle).not.toContain('data-testid="chats-search-cancel"');

    const active = renderToStaticMarkup(
      <ChatsSearchBar
        value="jun"
        placeholder="Search Home"
        accessibilityLabel="Search chats in Home"
        searching
        onFocus={() => undefined}
        onChangeText={() => undefined}
        onCancel={() => undefined}
        onClear={() => undefined}
      />,
    );
    expect(active).toContain('data-testid="chats-search-cancel"');
    expect(active).toContain('data-testid="chats-search-clear"');
  });
});
