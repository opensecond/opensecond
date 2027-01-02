import { createClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; onPress?: () => void } & Record<string, unknown>;

const world = vi.hoisted(() => ({
  state: undefined as unknown,
  spaces: { spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" }] } as unknown,
  session: { status: "signedIn", serverUrl: "https://home.example.com" as string | null },
  offline: null as string | null,
  diagnosis: "online" as "online" | "offline_no_internet" | "slow_connecting" | "server_unreachable",
  refetch: vi.fn(async () => undefined),
  spacesRefetch: vi.fn(async () => undefined),
  probeInternetConnectivity: vi.fn(async () => false),
  prioritizeVisibleRooms: vi.fn(),
  pullRefetch: null as (() => Promise<unknown>) | null,
  flashListProps: null as Record<string, unknown> | null,
  press: new Map<string, () => void>(),
}));

vi.mock("@shopify/flash-list", () => ({
  FlashList: (props: Props & { data: unknown[]; ListEmptyComponent: ReactNode }) => {
    world.flashListProps = props;
    return (
      <div data-testid={props.testID} data-flash-list="true">
        {props.data.length === 0 ? props.ListEmptyComponent : props.data.length}
      </div>
    );
  },
}));

vi.mock("react-native", () => {
  const View = ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>;
  return {
    StyleSheet: { create: <T,>(s: T) => s },
    View,
    Alert: { alert: vi.fn() },
    Keyboard: { dismiss: vi.fn() },
    Pressable: ({ children, testID, accessibilityLabel, onPress }: Props) => {
      if (accessibilityLabel && onPress) world.press.set(accessibilityLabel, onPress);
      return (
        <button data-testid={testID} aria-label={accessibilityLabel}>
          {children}
        </button>
      );
    },
    ScrollView: View,
    TextInput: ({ testID, placeholder }: Props) => <input data-testid={testID} placeholder={placeholder as string} />,
  };
});
vi.mock("react-native-reanimated", () => ({ useReducedMotion: () => false }));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 62, bottom: 34, left: 0, right: 0 }) }));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    colors: {
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      surfaceL3: "#F4F0E9",
    },
    spacing: { sm: 8, md: 12, xl: 24 },
    warm: {
      circle: 44,
      dockHeight: 54,
      paper: "#FFFFFF",
      chipBg: "#F4F0E9",
      chipSelectedBg: "#FFE9C2",
      chipSelectedInk: "#8A5200",
    },
  }),
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/services", () => ({
  api: undefined,
  prefsStore: { getState: () => ({ setSpace: vi.fn(), setRoom: vi.fn() }) },
  probeInternetConnectivity: world.probeInternetConnectivity,
  roomSyncStore: { getState: () => ({ bumpRevealNewest: vi.fn(), requestJumpToMessage: vi.fn() }) },
  syncEngine: undefined,
}));
vi.mock("@/state/actions", () => ({ selectActionGone: () => new Set<number>() }));
vi.mock("@/state/connection", () => ({
  offlineReason: () => world.offline,
  connectionDiagnosis: () => world.diagnosis,
}));
vi.mock("@/state/hooks", () => ({
  useActions: (pick: () => unknown) => pick(),
  useChat: (pick: (s: unknown) => unknown) => pick({ chats: {} }),
  useConnection: (pick: () => unknown) => pick(),
  useDraftStore: (pick: (s: unknown) => unknown) => pick({ byServer: {} }),
  useMirror: (pick: (s: unknown) => unknown) => pick({ revision: 0 }),
  usePrefs: (pick: (s: unknown) => unknown) => pick({ space: null, homeDeviceName: "Studio" }),
  useRoomNotificationsStore: (pick: (s: unknown) => unknown) => pick({ byRoom: {} }),
  useServerKey: () => "server https://home.example.com 1",
  useSession: (pick: (s: unknown) => unknown) => pick(world.session),
}));
vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: world.state, refetch: world.refetch }),
  usePrioritizeVisibleRooms: world.prioritizeVisibleRooms,
}));
vi.mock("@/state/spaces", () => ({
  useSpaces: () => ({ data: world.spaces, refetch: world.spacesRefetch }),
  useCreateSpace: () => ({ isPending: false, mutateAsync: vi.fn() }),
}));
vi.mock("@/features/chat/ChannelSheets", () => ({ CreateChannelSheet: () => null }));
vi.mock("@/ui", () => {
  const pressable = ({ label, testID, onPress }: { label: string; testID?: string; onPress?: () => void }) => {
    if (onPress) world.press.set(label, onPress);
    return (
      <button data-testid={testID} aria-label={label}>
        {label}
      </button>
    );
  };
  return {
    Button: pressable,
    EmptyState: ({ title, message, action }: { title: string; message: string; action?: ReactNode }) => (
      <section>
        <h2>{title}</h2>
        <p>{message}</p>
        {action}
      </section>
    ),
    GlassCircle: pressable,
    Icon: ({ name }: { name: string }) => <i data-icon={name} />,
    ListRow: () => null,
    Loading: ({ label }: { label: string }) => <i role="progressbar">{label}</i>,
    Sheet: () => null,
    TeammateAvatar: () => null,
    Text: ({ children, testID }: Props) => <span data-testid={testID}>{children}</span>,
    TextField: () => null,
    WarmGlow: () => null,
    usePullRefresh: (refetch: () => Promise<unknown>) => {
      world.pullRefetch = refetch;
      return { refreshing: false, onRefresh: vi.fn() };
    },
  };
});
vi.mock("@/features/connection/UpdateNotice", () => ({ UpdateNotice: () => null }));
vi.mock("@/navigation/BottomBar", () => ({ bottomBarSpace: () => 96 }));
vi.mock("./HomeParts", () => ({
  ChatsSearchBar: ({ placeholder }: { placeholder: string }) => <div data-testid="chats-search-row">{placeholder}</div>,
  SpaceChipsRow: () => <div data-testid="chats-space-chips" />,
  HomeRowView: () => null,
  QuietBotsFold: ({ rows }: { rows: unknown[] }) => (rows.length > 0 ? <div data-testid="home-fold-quiet-bots">{rows.length}</div> : null),
  FinishedFold: ({ rows }: { rows: unknown[] }) => (rows.length > 0 ? <div data-testid="home-fold-finished">{rows.length}</div> : null),
}));
vi.mock("./IssueStoryModal", () => ({ IssueStoryModal: () => null }));

const { HomeScreen, getHomeListItemType, searchHomeCachedMessages } = await import("./HomeScreen");
const { homeStage } = await import("./model");

const navigate = vi.fn();
function draw(): string {
  world.press.clear();
  const props = { navigation: { navigate }, route: { key: "Home", name: "Home" } };
  return renderToStaticMarkup(<HomeScreen {...(props as unknown as Parameters<typeof HomeScreen>[0])} />);
}
function press(label: string) {
  const onPress = world.press.get(label);
  expect(onPress, `a "${label}" button`).toBeDefined();
  onPress!();
}

function expectChrome(html: string) {
  for (const id of ["chats-title", "chats-new-chat", "chats-search-row", "chats-space-chips"]) {
    expect(html).toContain(`data-testid="${id}"`);
  }
  expect(html).not.toContain("home-greeting");
  expect(html).not.toContain("home-space");
  expect(html).not.toContain("home-dock");
}

beforeEach(() => {
  navigate.mockClear();
  world.refetch.mockClear();
  world.spacesRefetch.mockClear();
  world.probeInternetConnectivity.mockClear();
  world.prioritizeVisibleRooms.mockClear();
  world.diagnosis = "online";
  world.pullRefetch = null;
  world.flashListProps = null;
  world.state = undefined;
  world.session = { status: "signedIn", serverUrl: "https://home.example.com" };
  world.offline = null;
});

describe("Chats screen before data arrives", () => {
  it("keeps Chats header, search, and Space chips over the spinner while OpenSecond is being reached", () => {
    const html = draw();
    expect(html).toContain("Reaching OpenSecond");
    expectChrome(html);
  });

  it("with no computer linked, offers Ember Lite and linking one under the same chrome", () => {
    world.session = { status: "signedOut", serverUrl: null };
    const html = draw();
    expect(html).not.toContain("progressbar");
    expect(html).toContain('data-testid="home-noServer"');
    expectChrome(html);
    press("Open Ember Lite");
    expect(navigate).toHaveBeenLastCalledWith("Chat", { room: 1, autoFocus: true });
    press("Link a computer");
    expect(navigate).toHaveBeenLastCalledWith("AddServer", { role: "server" });
  });

  it("with your computer out of reach, says it is asleep with retry and actions", () => {
    world.offline = "Can't reach OpenSecond";
    world.diagnosis = "server_unreachable";
    const html = draw();
    expect(html).not.toContain("progressbar");
    expect(html).toContain("Studio is asleep");
    expectChrome(html);
    press("Try again");
    expect(world.refetch).toHaveBeenCalledOnce();
    expect(world.spacesRefetch).toHaveBeenCalledOnce();
    press("Devices");
    expect(navigate).toHaveBeenLastCalledWith("Machines");
  });

  it("with a slow connection, shows calm slow-connection state", () => {
    world.diagnosis = "slow_connecting";
    const html = draw();
    expect(html).toContain('data-testid="home-slowConnecting"');
    expect(html).toContain("Slow connection");
    expect(html).not.toContain("asleep");
    expect(html).not.toContain("Ember Lite");
    press("Try again");
    expect(world.probeInternetConnectivity).toHaveBeenCalledWith(true);
    expect(world.refetch).toHaveBeenCalledOnce();
    expect(world.spacesRefetch).toHaveBeenCalledOnce();
  });

  it("with no internet, says No internet connection", () => {
    world.offline = "No internet connection";
    world.diagnosis = "offline_no_internet";
    const html = draw();
    expect(html).toContain('data-testid="home-noInternet"');
    expect(html).toContain("No internet connection");
    expect(html).not.toContain("asleep");
    expect(html).not.toContain("Ember Lite");
    press("Try again");
    expect(world.probeInternetConnectivity).toHaveBeenCalledWith(true);
  });

  it("keeps the list it has read when your computer falls asleep later", () => {
    world.state = {};
    world.offline = "Can't reach OpenSecond";
    world.diagnosis = "server_unreachable";
    const html = draw();
    expect(html).toContain('data-testid="home-list"');
    expect(html).not.toContain("asleep");
    expectChrome(html);
    expect(world.prioritizeVisibleRooms).toHaveBeenCalledWith(expect.any(Array), false);
  });

  it("prioritizes visible rooms when ready and online", () => {
    world.state = {
      rooms: [
        { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 },
        { id: 12, name: "Design", active: true, busy: false, needs: 0, project: 12, unread: 0, space: 1 },
      ],
      agents: [],
    };
    draw();
    expect(world.prioritizeVisibleRooms).toHaveBeenCalledWith(expect.arrayContaining([12]), true);
  });

  it("refetches both state and spaces in parallel on pull-to-refresh", async () => {
    world.state = {};
    draw();
    expect(world.pullRefetch).not.toBeNull();
    await world.pullRefetch!();
    expect(world.refetch).toHaveBeenCalledOnce();
    expect(world.spacesRefetch).toHaveBeenCalledOnce();
  });

  it("renders chats in FlashList with bottom bar clearance, scroll indicator insets, and typed recycling pools", () => {
    world.state = {};
    const html = draw();
    expect(html).toContain('data-flash-list="true"');
    expect(world.flashListProps).not.toBeNull();
    expect(world.flashListProps?.contentContainerStyle).toEqual({
      paddingHorizontal: 18,
      paddingTop: 2,
      paddingBottom: 96,
    });
    expect(world.flashListProps?.scrollIndicatorInsets).toEqual({ bottom: 96 });
    expect(world.flashListProps?.getItemType).toBe(getHomeListItemType);
    expect(world.flashListProps?.extraData).toBeDefined();
    expect(getHomeListItemType({ row: { kind: "teammate" }, matchedSnippet: null })).toBe("teammate:plain");
    expect(getHomeListItemType({ row: { kind: "channel" }, matchedSnippet: "match" })).toBe("channel:match");
    expect(getHomeListItemType({ row: { kind: "channel", circleOwner: "model" }, matchedSnippet: null })).toBe("model:plain");
    expect(getHomeListItemType({ row: { kind: "teammate", circleOwner: "bot" }, matchedSnippet: "match" })).toBe("bot:match");
  });

  it("renders bottom folds in ListFooterComponent when quiet bots or finished threads exist", () => {
    world.state = {
      rooms: [
        { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 },
        { id: 12, name: "Fix billing", active: true, busy: false, needs: 0, kind: "bounded", task: 5, unread: 0, space: 1 },
        {
          id: 13,
          name: "Old PR",
          active: true,
          busy: false,
          needs: 0,
          kind: "bounded",
          task: 6,
          settled: true,
          unread: 0,
          space: 1,
        },
        {
          id: 14,
          name: "Scout",
          active: true,
          busy: false,
          needs: 0,
          unread: 0,
          space: 1,
          lastAt: "2026-10-01T00:00:00Z",
        },
      ],
      agents: [
        {
          id: "scout",
          name: "Scout",
          principal: "You",
          room: 14,
          enabled: true,
          pendingApprovals: 0,
          lastActiveAt: "2026-10-01T00:00:00Z",
        },
      ],
    };
    draw();
    expect(world.flashListProps?.data).toHaveLength(1);
    expect(world.flashListProps?.ListFooterComponent).toBeDefined();
    const footerHtml = renderToStaticMarkup(world.flashListProps?.ListFooterComponent as ReactElement);
    // Quiet bots fold is hidden on Minimal Core installs when `agents` plugin is disabled by default.
    expect(footerHtml).not.toContain('data-testid="home-fold-quiet-bots"');
    expect(footerHtml).toContain('data-testid="home-fold-finished"');
  });
  it("records passive fts_search spans for cached message searches and skips empty or missing searches", () => {
    const perf = createClientPerfBuffer({ capacity: 16 });
    const hits = new Map<number, { messageId: number }>([[12, { messageId: 99 }]]);
    const search = vi.fn(() => hits);

    expect(searchHomeCachedMessages(undefined, "hello", [12], perf)).toBeUndefined();
    expect(searchHomeCachedMessages(search, "", [12], perf)).toBeUndefined();
    expect(search).not.toHaveBeenCalled();
    expect(perf.snapshot().totalRecorded).toBe(0);

    expect(searchHomeCachedMessages(search, "hello", [12], perf)).toBe(hits);
    expect(search).toHaveBeenCalledWith("hello", [12]);
    const snap = perf.snapshot();
    expect(snap.spans).toHaveLength(1);
    expect(snap.spans[0]).toMatchObject({
      kind: "fts_search",
      meta: { queryLength: 5, hitCount: 1 },
    });
  });
});

describe("homeStage", () => {
  const base = { hasState: false, starting: false, hasServer: true, offline: false };
  it("waits for the saved sign-in before it says there is no computer", () => {
    expect(homeStage({ ...base, starting: true, hasServer: false })).toBe("loading");
    expect(homeStage({ ...base, hasServer: false })).toBe("noServer");
  });
  it("is offline only with a computer linked and nothing read from it", () => {
    expect(homeStage({ ...base, offline: true })).toBe("offline");
    expect(homeStage({ ...base, hasServer: false, offline: true })).toBe("noServer");
    expect(homeStage({ ...base, hasState: true, offline: true })).toBe("ready");
  });
  it("reports noInternet ahead of noServer and slowConnecting ahead of offline when nothing is read yet", () => {
    expect(homeStage({ ...base, noInternet: true })).toBe("noInternet");
    expect(homeStage({ ...base, hasServer: false, noInternet: true })).toBe("noInternet");
    expect(homeStage({ ...base, slowConnecting: true })).toBe("slowConnecting");
    expect(homeStage({ ...base, slowConnecting: true, offline: true })).toBe("slowConnecting");
    expect(homeStage({ ...base, hasState: true, slowConnecting: true })).toBe("ready");
    expect(homeStage({ ...base, hasState: true, noInternet: true })).toBe("ready");
  });
});
