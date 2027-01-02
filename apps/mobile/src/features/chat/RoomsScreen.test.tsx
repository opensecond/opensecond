import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RoomRow } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; onPress?: () => void } & Record<string, unknown>;

const mockState = vi.hoisted(() => ({
  flashProps: null as Record<string, unknown> | null,
  pressables: new Map<string, () => void>(),
  stateData: undefined as unknown,
}));

vi.mock("@shopify/flash-list", () => ({
  FlashList: <T,>(
    props: Props & {
      data: readonly T[];
      renderItem: (info: { item: T; index: number }) => ReactNode;
      keyExtractor?: (item: T, index: number) => string;
      getItemType?: (item: T, index: number) => string;
      ListHeaderComponent?: ReactNode;
      ListFooterComponent?: ReactNode;
    },
  ) => {
    mockState.flashProps = props as Record<string, unknown>;
    return (
      <div data-testid="rooms-flash-list">
        {props.ListHeaderComponent}
        {props.data.map((item, index) => (
          <div
            key={props.keyExtractor ? props.keyExtractor(item, index) : index}
            data-item-type={props.getItemType ? props.getItemType(item, index) : undefined}
          >
            {props.renderItem({ item, index })}
          </div>
        ))}
        {props.ListFooterComponent}
      </div>
    );
  },
}));

vi.mock("@tanstack/react-query", () => ({
  useMutation: () => ({ mutate: vi.fn(), isPending: false }),
  useQueryClient: () => ({
    invalidateQueries: vi.fn(async () => undefined),
    getQueriesData: vi.fn(() => []),
    setQueryData: vi.fn(),
    setQueriesData: vi.fn(),
  }),
}));
vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("react-native-reanimated", () => ({ useReducedMotion: () => true }));
vi.mock("react-native", () => ({
  Alert: { alert: vi.fn() },
  Pressable: ({ children, testID, accessibilityLabel, onPress }: Props) => {
    if (accessibilityLabel && onPress) mockState.pressables.set(accessibilityLabel, onPress);
    return (
      <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </button>
    );
  },
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
}));
vi.mock("@/plugins/agents/mentionsBridge", () => ({
  LazyAgentsConfigSheet: () => null,
}));
vi.mock("@/features/ember/useEmberTint", () => ({ useEmberTint: () => "#FFB84D" }));
vi.mock("@/features/notifications/model", () => ({ isRoomMuted: () => false }));
vi.mock("@/features/notifications/RoomIconBadge", () => ({ RoomIconBadge: () => null }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/openChat", () => ({ openChat: vi.fn() }));
vi.mock("@/services", () => ({
  api: { settings: { apply: vi.fn() }, scopes: { star: vi.fn(), unstar: vi.fn() } },
  prefsStore: { getState: () => ({ setRoom: vi.fn() }) },
}));
vi.mock("@/state/drafts", () => ({ formatDraftPreview: () => null, selectServerDrafts: () => () => ({}) }));
vi.mock("@/state/hooks", () => ({
  useActions: (pick: (s: { gone: ReadonlySet<number> }) => unknown) => pick({ gone: new Set<number>() }),
  useDraftStore: (pick: (s: Record<string, unknown>) => unknown) => pick({}),
  usePrefs: (pick: (s: { room: number; showAgents: boolean; agentsPlace: "bottom" }) => unknown) =>
    pick({ room: 1, showAgents: true, agentsPlace: "bottom" }),
  useRoomNotificationsStore: (pick: (s: { byRoom: Record<number, never> }) => unknown) => pick({ byRoom: {} }),
  useServerKey: () => "server-1",
}));
vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: mockState.stateData }),
  useDeleteRoom: () => ({ mutate: vi.fn() }),
  usePrioritizeVisibleRooms: vi.fn(),
}));
vi.mock("@/state/query", () => ({ queryKeys: { allStates: ["state"] } }));
vi.mock("@/state/roomNotifications", () => ({
  selectRoomNotificationPrefs: () => ({ mode: "all", mutedUntil: null, icon: null }),
}));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    colors: {
      text: "#111111",
      textSecondary: "#555555",
      textTertiary: "#777777",
      controlFill: "#EEEEEE",
      surfaceRaised: "#F5F5F5",
      selectedBg: "#E6E6E6",
      background: "#FFFFFF",
      accent: "#FFB84D",
      working: "#3F8FDB",
      statusSuccess: "#22AA66",
      needsYou: "#CC6600",
    },
    radius: { md: 10 },
    spacing: { sm: 8, md: 12, lg: 16, xl: 24 },
  }),
}));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Face: () => <span data-face="true" />,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: ({ label }: { label: string }) => <div data-loading="true">{label}</div>,
  Screen: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextField: ({ placeholder }: { placeholder?: string }) => <input placeholder={placeholder} />,
}));
vi.mock("./turnMarks", () => ({ ActivityRing: () => null }));
vi.mock("./ChannelSheets", () => ({
  AddExternalSheet: () => null,
  CreateChannelSheet: () => null,
  RosterSheet: () => null,
  ScopeMark: () => <span data-scope="true" />,
  confirmDeleteChannel: vi.fn(),
}));

const { RoomsScreen, flattenRoomsSections, getRoomsListItemType, roomsListItemKey } = await import("./RoomsScreen");

function makeRoom(id: number, extra: Partial<RoomRow> = {}): RoomRow {
  return {
    id,
    name: `room-${id}`,
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    visibility: "public",
    ...extra,
  };
}

describe("RoomsScreen FlashList migration", () => {
  beforeEach(() => {
    mockState.flashProps = null;
    mockState.pressables.clear();
    mockState.stateData = {
      rooms: [makeRoom(1, { name: "Main", kind: "main" }), makeRoom(2, { name: "engineering", visibility: "public" })],
      agents: [{ id: "main", name: "Nova", role: "lead", enabled: true, room: 1, dmRoomId: 1 }],
      starred: [],
      externalConnections: [],
    };
  });

  it("flattens all section item types with stable keys and isolated Channels header pool", () => {
    const sections = [
      { key: "starred" as const, title: "Starred", icon: "star-outline" as const, data: [{ kind: "note" as const, text: "Empty" }] },
      {
        key: "external" as const,
        title: "External connections",
        icon: "business-outline" as const,
        data: [
          {
            kind: "person" as const,
            person: { key: "ext-1", name: "Alex", scopes: [{ connection: { room: 2 }, room: makeRoom(2) }] },
          },
          { kind: "addExternal" as const },
        ],
      },
      { key: "channels" as const, title: "Channels", data: [{ kind: "room" as const, room: makeRoom(2) }] },
      { key: "paused" as const, title: "Paused · 1", data: [] },
      { key: "agents" as const, title: "Agents", data: [{ kind: "room" as const, room: makeRoom(1), main: true }] },
    ];

    const flat = flattenRoomsSections(sections as unknown as Parameters<typeof flattenRoomsSections>[0]);
    expect(flat.map((item) => roomsListItemKey(item))).toEqual([
      "header:starred",
      "note:starred:note:0",
      "header:external",
      "pext-1",
      "addExternal",
      "header:channels",
      "r2",
      "header:paused",
      "header:agents",
      "r1",
    ]);
    expect(flat.map((item) => getRoomsListItemType(item))).toEqual([
      "header",
      "note",
      "header",
      "person",
      "addExternal",
      "header-channels",
      "room",
      "header",
      "header",
      "room",
    ]);
  });

  it("renders headers, channels, external connections, and agents through FlashList", () => {
    const navigation = { navigate: vi.fn(), replace: vi.fn() };
    const html = renderToStaticMarkup(
      <RoomsScreen navigation={navigation as unknown as Parameters<typeof RoomsScreen>[0]["navigation"]} route={{} as never} />,
    );
    expect(html).toContain('data-testid="rooms-flash-list"');
    expect(html).toContain('data-item-type="header-channels"');
    expect(html).toContain('data-item-type="room"');
    expect(html).toContain('data-item-type="addExternal"');
    expect(html).toContain("engineering");
    expect(html).toContain("Starred");
    expect(mockState.flashProps?.getItemType).toBe(getRoomsListItemType);
    expect(mockState.flashProps?.extraData).toBeDefined();
  });
});
