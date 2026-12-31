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
  Text: box("span"),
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
      work: "#2F7FCB",
      okDot: "#3BA56E",
      ringNeeds: "#FFB84D",
      ringMoving: "#3BA56E",
      ringUpNext: "rgba(40, 28, 12, 0.20)",
      ringTrack: "#E7E1D7",
      chipBg: "#F4F0E9",
      chipSelectedBg: "#FFE9C2",
      chipSelectedInk: "#8A5200",
      pillRadius: 999,
      dockHeight: 54,
    },
  }),
}));

vi.mock("@/ui/Text", () => ({
  Text: box("span"),
}));

vi.mock("@/ui/TeammateAvatar", () => ({
  TeammateAvatar: ({ role, state, name, frame }: { role: string; state: string; name?: string; frame?: string }) => (
    <b data-role={role} data-state={state} data-name={name} data-frame={frame} />
  ),
}));

vi.mock("@/ui", async () => {
  const actual = await vi.importActual<typeof import("@/ui/groupAvatarModel")>("@/ui/groupAvatarModel");
  const { GroupAvatar } = await vi.importActual<typeof import("@/ui/GroupAvatar")>("@/ui/GroupAvatar");
  return {
    ...actual,
    GroupAvatar,
    Icon: ({ name }: { name: string }) => <i data-icon={name} />,
    TeammateAvatar: ({ role, state, name, frame }: { role: string; state: string; name?: string; frame?: string }) => (
      <b data-role={role} data-state={state} data-name={name} data-frame={frame} />
    ),
    Text: box("span"),
  };
});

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
  Path: ({ d, fill }: { d?: string; fill?: string }) => <path d={d} fill={fill} />,
}));

const { ChatsSearchBar, FinishedFold, HomeRowView, QuietBotsFold, SpaceChipsRow } = await import("./HomeParts");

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

  it("draws a group row with GroupRing, agent faces, issue ring segments, and # fallback for 0 agents", () => {
    const channel = row({
      kind: "channel",
      room: 7,
      name: "product-launch",
      role: null,
      groupFaces: [
        { id: "theo", name: "Theo", role: "coder", lookKey: "coder:A2", isLead: true },
        { id: "elena", name: "Elena", role: "scout", lookKey: "scout:C5", isLead: false },
        { id: "sam", name: "Sam", role: "everyday", lookKey: "everyday:B3", isLead: false },
      ],
      groupMemberNames: ["Theo", "Elena", "Sam"],
    });
    const groupRing = {
      room: 7,
      name: "product-launch",
      isIssues: false,
      needsCount: 1,
      movingCount: 1,
      pausedCount: 0,
      waitingCount: 1,
      signature: "1:needs|2:moving|3:waiting",
      spokenLabel: "product-launch, 1 needs you, 1 working, 1 up next",
      issues: [
        {
          taskId: 1,
          key: "OS-1",
          title: "One",
          body: "",
          state: "needs" as const,
          teammateId: "theo",
          teammateName: "Theo",
          role: "coder" as const,
          threadRoom: null,
          chatRoom: 7,
          decision: null,
          options: [],
        },
        {
          taskId: 2,
          key: "OS-2",
          title: "Two",
          body: "",
          state: "moving" as const,
          teammateId: "elena",
          teammateName: "Elena",
          role: "scout" as const,
          threadRoom: null,
          chatRoom: 7,
          decision: null,
          options: [],
        },
        {
          taskId: 3,
          key: "OS-3",
          title: "Three",
          body: "",
          state: "waiting" as const,
          teammateId: "sam",
          teammateName: "Sam",
          role: "everyday" as const,
          threadRoom: null,
          chatRoom: 7,
          decision: null,
          options: [],
        },
      ],
    };
    const html = renderToStaticMarkup(
      <HomeRowView row={channel} groupRing={groupRing} query="launch" matchedSnippet="Ready for launch" onPress={() => undefined} />,
    );
    expect(html).toContain('data-testid="home-row-ring-7"');
    expect(html).toContain('data-testid="group-avatar-7"');
    expect((html.match(/data-frame="native"/g) ?? []).length).toBe(3);
    expect(html).toContain('stroke="#FFB84D"');
    expect(html).toContain('stroke="#3BA56E"');
    expect(html).toContain('stroke="rgba(40, 28, 12, 0.20)"');
    expect(html).toContain('aria-label="product-launch, group with Theo, Elena and Sam, 1 needs you, 1 working, 1 up next"');

    const empty = renderToStaticMarkup(
      <HomeRowView
        row={row({ kind: "channel", room: 8, name: "book-club", role: null, groupFaces: [], groupMemberNames: [] })}
        onPress={() => undefined}
      />,
    );
    expect(empty).toContain('data-testid="group-avatar-8-hash"');
    expect(empty).toContain(">#<");
    expect(empty).toContain('stroke="#E7E1D7"');
  });

  it("shares identical row container and body padding across agent and group rows (no 4 pt discrepancy)", () => {
    const extractStyle = (html: string, testID: string): Record<string, unknown> => {
      const escaped = testID.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      const match = new RegExp(`data-testid="${escaped}"[^>]*data-style="([^"]+)"`).exec(html);
      expect(match, `style for ${testID}`).not.toBeNull();
      const parsed = JSON.parse(match![1]!.replace(/&quot;/g, '"')) as Record<string, unknown> | Record<string, unknown>[];
      return Array.isArray(parsed) ? Object.assign({}, ...parsed) : parsed;
    };

    const agentHtml = renderToStaticMarkup(
      <HomeRowView row={row({ room: 1, kind: "teammate", role: "coder" })} onPress={() => undefined} />,
    );
    const groupHtml = renderToStaticMarkup(
      <HomeRowView row={row({ room: 2, kind: "channel", role: null, groupFaces: [] })} onPress={() => undefined} />,
    );

    expect(extractStyle(agentHtml, "home-row-container-1")).toEqual(extractStyle(groupHtml, "home-row-container-2"));
    expect(extractStyle(agentHtml, "home-row-1")).toEqual(extractStyle(groupHtml, "home-row-2"));
    expect(extractStyle(agentHtml, "home-row-1").paddingHorizontal).toBe(4);
    expect(extractStyle(groupHtml, "home-row-2").paddingHorizontal).toBe(4);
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

  it("renders unified 3-line model rows with provider mark, inline status, location metadata, and PR pill", () => {
    const needsThread = renderToStaticMarkup(
      <HomeRowView
        row={row({
          room: 20,
          name: "Fix Stripe webhook retry",
          kind: "channel",
          role: null,
          circleOwner: "model",
          circleProvider: "claude",
          unifiedKind: "direct_thread",
          unifiedStatus: "needs_you",
          waiting: 1,
          waitingPreview: "Should retries back off exponentially?",
          projectName: "calico-billing",
          deviceName: "Office PC",
          prNumber: 412,
          prState: "open",
        })}
        query="office"
        onPress={() => undefined}
      />,
    );
    expect(needsThread).toContain('data-testid="home-row-provider-20"');
    expect(needsThread).toContain('fill="#D97757"');
    expect(needsThread).toContain('data-testid="home-row-status-needs-20"');
    expect(needsThread).toContain("Needs you");
    expect(needsThread).toContain("Should retries back off exponentially?");
    expect(needsThread).toContain('data-testid="home-row-meta-20"');
    expect(needsThread).toContain("calico-billing");
    expect(needsThread).toContain("Office PC");
    expect(needsThread).toContain('data-icon="laptop-outline"');
    expect(needsThread).toContain('data-testid="home-row-pr-20"');
    expect(needsThread).toContain("412");
    expect(needsThread).not.toContain("# Fix Stripe webhook retry");

    const workingCloud = renderToStaticMarkup(
      <HomeRowView
        row={row({
          room: 21,
          name: "Refactor sync parser",
          kind: "channel",
          role: null,
          circleOwner: "model",
          circleProvider: "openai",
          unifiedKind: "direct_thread",
          unifiedStatus: "working",
          state: "working",
          preview: "Running vitest suite",
          deviceIsCloud: true,
          prNumber: 96,
          prState: "merged",
        })}
        onPress={() => undefined}
      />,
    );
    expect(workingCloud).toContain('data-testid="home-row-provider-21"');
    expect(workingCloud).toContain('data-testid="home-row-status-working-21"');
    expect(workingCloud).toContain("Working");
    expect(workingCloud).toContain("Cloud");
    expect(workingCloud).toContain('data-icon="cloud-outline"');
    expect(workingCloud).toContain("96");

    for (const provider of ["gemini", "openrouter", "ollama", "generic"] as const) {
      const html = renderToStaticMarkup(
        <HomeRowView
          row={row({ room: 30, name: `Test ${provider}`, kind: "channel", role: null, circleOwner: "model", circleProvider: provider })}
          onPress={() => undefined}
        />,
      );
      expect(html).toContain('data-testid="home-row-provider-30"');
    }
  });

  it("shares identical row container and body padding across bot, model, and group rows", () => {
    const extractStyle = (html: string, testID: string): Record<string, unknown> => {
      const escaped = testID.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      const match = new RegExp(`data-testid="${escaped}"[^>]*data-style="([^"]+)"`).exec(html);
      expect(match, `style for ${testID}`).not.toBeNull();
      const parsed = JSON.parse(match![1]!.replace(/&quot;/g, '"')) as Record<string, unknown> | Record<string, unknown>[];
      return Array.isArray(parsed) ? Object.assign({}, ...parsed) : parsed;
    };

    const botHtml = renderToStaticMarkup(
      <HomeRowView row={row({ room: 1, circleOwner: "bot", role: "coder" })} onPress={() => undefined} />,
    );
    const modelHtml = renderToStaticMarkup(
      <HomeRowView
        row={row({ room: 2, kind: "channel", role: null, circleOwner: "model", circleProvider: "claude" })}
        onPress={() => undefined}
      />,
    );
    const groupHtml = renderToStaticMarkup(
      <HomeRowView row={row({ room: 3, kind: "channel", role: null, circleOwner: "group", groupFaces: [] })} onPress={() => undefined} />,
    );

    expect(extractStyle(modelHtml, "home-row-container-2")).toEqual(extractStyle(botHtml, "home-row-container-1"));
    expect(extractStyle(groupHtml, "home-row-container-3")).toEqual(extractStyle(botHtml, "home-row-container-1"));
    expect(extractStyle(modelHtml, "home-row-2")).toEqual(extractStyle(botHtml, "home-row-1"));
  });

  it("renders collapsible QuietBotsFold and FinishedFold inline", () => {
    const quietBots = [
      row({ room: 40, name: "Scout", role: "scout", circleOwner: "bot" }),
      row({ room: 41, name: "Guard", role: "guard", circleOwner: "bot" }),
    ];
    const quietClosed = renderToStaticMarkup(
      <QuietBotsFold rows={quietBots} open={false} onToggle={() => undefined} renderRow={(r) => <div>{`BOT:${r.name}`}</div>} />,
    );
    expect(quietClosed).toContain('data-testid="home-fold-quiet-bots"');
    expect(quietClosed).toContain("2 more bots");
    expect(quietClosed).toContain('data-icon="chevron-down"');
    expect(quietClosed).not.toContain("BOT:Scout");

    const quietOpen = renderToStaticMarkup(
      <QuietBotsFold rows={quietBots} open onToggle={() => undefined} renderRow={(r) => <div key={r.key}>{`BOT:${r.name}`}</div>} />,
    );
    expect(quietOpen).toContain('data-icon="chevron-up"');
    expect(quietOpen).toContain("BOT:Scout");
    expect(quietOpen).toContain("BOT:Guard");

    const finished = [
      row({ room: 50, name: "Old PR", kind: "channel", role: null, circleOwner: "model", circleProvider: "gemini", settled: true }),
    ];
    const finClosed = renderToStaticMarkup(
      <FinishedFold rows={finished} open={false} onToggle={() => undefined} renderRow={(r) => <div>{`FIN:${r.name}`}</div>} />,
    );
    expect(finClosed).toContain('data-testid="home-fold-finished"');
    expect(finClosed).toContain("Finished (1)");
    expect(finClosed).not.toContain("FIN:Old PR");

    const finOpen = renderToStaticMarkup(
      <FinishedFold rows={finished} open onToggle={() => undefined} renderRow={(r) => <div key={r.key}>{`FIN:${r.name}`}</div>} />,
    );
    expect(finOpen).toContain('data-icon="chevron-up"');
    expect(finOpen).toContain("FIN:Old PR");
  });
});
