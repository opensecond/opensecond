import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string } & Record<string, unknown>;

const world = vi.hoisted(() => ({
  state: undefined as unknown,
  session: { status: "signedIn", serverUrl: "https://home.example.com" as string | null },
  offline: null as string | null,
  diagnosis: "online" as "online" | "offline_no_internet" | "slow_connecting" | "server_unreachable",
  refetch: vi.fn(async () => undefined),
  spacesRefetch: vi.fn(async () => undefined),
  probeInternetConnectivity: vi.fn(async () => false),
  pullRefetch: null as (() => Promise<unknown>) | null,
  /** Each button and circle drawn, by its label, so a test can press it. */
  press: new Map<string, () => void>(),
}));

vi.mock("react-native", () => {
  const View = ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>;
  return {
    StyleSheet: { create: <T,>(s: T) => s },
    View,
    ScrollView: View,
    FlatList: ({ testID, data, ListEmptyComponent }: Props & { data: unknown[]; ListEmptyComponent: ReactNode }) => (
      <div data-testid={testID}>{data.length === 0 ? ListEmptyComponent : data.length}</div>
    ),
  };
});
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 62, bottom: 34, left: 0, right: 0 }) }));
vi.mock("@/theme", () => ({
  useTheme: () => ({ spacing: { sm: 8, md: 12, xl: 24 }, warm: { circle: 44, dockHeight: 54, paper: "#FFFFFF" } }),
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/services", () => ({
  api: undefined,
  prefsStore: { getState: () => ({ setSpace: vi.fn() }) },
  probeInternetConnectivity: world.probeInternetConnectivity,
  roomSyncStore: { getState: () => ({ bumpRevealNewest: vi.fn() }) },
}));
vi.mock("@/state/actions", () => ({ selectActionGone: () => new Set<number>() }));
vi.mock("@/state/connection", () => ({
  offlineReason: () => world.offline,
  connectionDiagnosis: () => world.diagnosis,
}));
vi.mock("@/state/hooks", () => ({
  useActions: (pick: () => unknown) => pick(),
  useConnection: (pick: () => unknown) => pick(),
  useDraftStore: (pick: (s: unknown) => unknown) => pick({ byServer: {} }),
  usePrefs: (pick: (s: unknown) => unknown) => pick({ space: null, homeDeviceName: "Studio" }),
  useServerKey: () => "server https://home.example.com 1",
  useSession: (pick: (s: unknown) => unknown) => pick(world.session),
}));
vi.mock("@/state/queries", () => ({ useOpenSecondState: () => ({ data: world.state, refetch: world.refetch }) }));
vi.mock("@/state/spaces", () => ({ useSpaces: () => ({ data: undefined, refetch: world.spacesRefetch }) }));
vi.mock("@/ui", () => {
  const pressable = ({ label, testID, onPress }: { label: string; testID?: string; onPress: () => void }) => {
    world.press.set(label, onPress);
    return (
      <button data-testid={testID} aria-label={label}>
        {label}
      </button>
    );
  };
  return {
    ActionSheet: () => null,
    Button: pressable,
    GlassCircle: pressable,
    EditorialHeading: () => null,
    EmptyState: ({ title, message, action }: { title: string; message: string; action?: ReactNode }) => (
      <section>
        <h2>{title}</h2>
        <p>{message}</p>
        {action}
      </section>
    ),
    FloatingTopBar: ({ left, center, right, testID }: Props & Record<"left" | "center" | "right", ReactNode>) => (
      <header data-testid={testID}>
        {left}
        {center}
        {right}
      </header>
    ),
    ListRow: () => null,
    Loading: ({ label }: { label: string }) => <i role="progressbar">{label}</i>,
    Text: ({ children }: Props) => <span>{children}</span>,
    TitleCapsule: ({ title, testID }: { title: string; testID?: string }) => <b data-testid={testID}>{title}</b>,
    WarmGlow: () => null,
    floatingTopInset: (top: number, circle: number) => top + circle,
    usePullRefresh: (refetch: () => Promise<unknown>) => {
      world.pullRefetch = refetch;
      return { refreshing: false, onRefresh: vi.fn() };
    },
  };
});
vi.mock("@/features/connection/UpdateNotice", () => ({ UpdateNotice: () => null }));
vi.mock("./HomeParts", () => ({
  HomeDock: ({ onApps }: { onApps: () => void }) => {
    world.press.set("Apps", onApps);
    return <nav data-testid="home-dock" />;
  },
  HomeRowView: () => null,
  TeamDrawerPill: () => null,
  WaitingPill: () => null,
}));
vi.mock("./IssueStoryModal", () => ({ IssueStoryModal: () => null }));

const { HomeScreen } = await import("./HomeScreen");
const { homeStage } = await import("./model");

const navigate = vi.fn();
function draw(): string {
  world.press.clear();
  const props = { navigation: { navigate, setOptions: vi.fn() }, route: { key: "Home", name: "Home" } };
  return renderToStaticMarkup(<HomeScreen {...(props as unknown as Parameters<typeof HomeScreen>[0])} />);
}
function press(label: string) {
  const onPress = world.press.get(label);
  expect(onPress, `a "${label}" button`).toBeDefined();
  onPress!();
}

/** The ways off Home that are there whatever it shows. */
function expectChrome(html: string) {
  for (const id of ["home-top-bar", "home-more", "home-space", "home-new-chat", "home-dock"]) expect(html).toContain(`data-testid="${id}"`);
  press("Profile and Settings");
  expect(navigate).toHaveBeenLastCalledWith("More");
  press("New chat");
  expect(navigate).toHaveBeenLastCalledWith("Chat", {});
  press("Apps");
  expect(navigate).toHaveBeenLastCalledWith("Apps");
}

beforeEach(() => {
  navigate.mockClear();
  world.refetch.mockClear();
  world.spacesRefetch.mockClear();
  world.probeInternetConnectivity.mockClear();
  world.diagnosis = "online";
  world.pullRefetch = null;
  world.state = undefined;
  world.session = { status: "signedIn", serverUrl: "https://home.example.com" };
  world.offline = null;
});

describe("Home before your team is here", () => {
  it("keeps its chrome over the spinner while OpenSecond is being reached", () => {
    const html = draw();
    expect(html).toContain("Reaching OpenSecond");
    expectChrome(html);
  });

  it("with no computer linked, never spins: it offers Ember Lite and linking one, under the same chrome", () => {
    world.session = { status: "signedOut", serverUrl: null };
    const html = draw();
    expect(html).not.toContain("progressbar");
    expect(html).toContain('data-testid="home-noServer"');
    expectChrome(html);
    press("Open Ember Lite");
    expect(navigate).toHaveBeenLastCalledWith("Chat", {});
    press("Link a computer");
    expect(navigate).toHaveBeenLastCalledWith("AddServer", { role: "server" });
  });

  it("with your computer out of reach, says it is asleep, with a retry and the ways on", () => {
    world.offline = "Can't reach OpenSecond";
    world.diagnosis = "server_unreachable";
    const html = draw();
    expect(html).not.toContain("progressbar");
    expect(html).toContain("Studio is asleep");
    expectChrome(html);
    press("Try again");
    expect(world.refetch).toHaveBeenCalledOnce();
    expect(world.spacesRefetch).toHaveBeenCalledOnce();
    press("Open Ember Lite");
    expect(navigate).toHaveBeenLastCalledWith("Chat", {});
    press("Devices");
    expect(navigate).toHaveBeenLastCalledWith("Machines");
  });

  it("with a slow connection, shows calm slow-connection state without blaming Home or offering Ember Lite", () => {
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

  it("with no internet, says No internet connection without blaming Home or offering Ember Lite", () => {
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
  });

  it("refetches both state and spaces in parallel on pull-to-refresh", async () => {
    world.state = {};
    draw();
    expect(world.pullRefetch).not.toBeNull();
    await world.pullRefetch!();
    expect(world.refetch).toHaveBeenCalledOnce();
    expect(world.spacesRefetch).toHaveBeenCalledOnce();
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
