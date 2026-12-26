import { createRequire } from "node:module";
import type { ComponentProps, ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ListedThread } from "./roomThreads";
import type { AnchorThread, LivePlanItem, TaskProposal } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
const seen = vi.hoisted(() => ({ props: new Map<string, Record<string, unknown>>() }));
const press = (testID: string) => (seen.props.get(testID)!.onPress as () => void)();
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, style, ...rest }: Props) {
    if (testID) seen.props.set(testID, rest);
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

interface FlatListProps {
  data: { kind: string; section?: { key: string }; thread?: { id: string } }[];
  renderItem: (row: { item: FlatListProps["data"][number]; index: number }) => ReactNode;
  keyExtractor?: (item: FlatListProps["data"][number], index: number) => string;
  getItemType?: (item: FlatListProps["data"][number], index: number) => string;
  ListHeaderComponent?: ReactNode;
  ListEmptyComponent?: ReactNode;
  testID?: string;
}

vi.mock("@shopify/flash-list", () => ({
  FlashList: ({ data, renderItem, keyExtractor, getItemType, ListHeaderComponent, ListEmptyComponent, testID }: FlatListProps) => (
    <div data-testid={testID} data-flash-list="true">
      {ListHeaderComponent}
      {data.length === 0 ? ListEmptyComponent : null}
      {data.map((item, index) => (
        <div key={keyExtractor ? keyExtractor(item, index) : index} data-item-type={getItemType ? getItemType(item, index) : undefined}>
          {renderItem({ item, index })}
        </div>
      ))}
    </div>
  ),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
  View: box("div"),
  Pressable: box("div"),
  ScrollView: box("div"),
  TextInput: ({ testID, value }: { testID?: string; value?: string }) => <input data-testid={testID} defaultValue={value} />,
  ActivityIndicator: () => <i data-spinner="true" />,
  Modal: ({ children, visible }: { children?: ReactNode; visible: boolean }) => (visible ? <section>{children}</section> : null),
  useWindowDimensions: () => ({ width: 390, height: 844 }),
}));

vi.mock("react-native-reanimated", () => {
  const AnimatedView = box("div");
  return {
    default: { View: AnimatedView },
    FadeIn: { duration: () => undefined },
    SlideInRight: { duration: () => undefined },
    LinearTransition: { duration: () => undefined },
    Easing: { linear: "linear" },
    cancelAnimation: () => undefined,
    useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
    useReducedMotion: () => true,
    useSharedValue: (v: number) => ({ value: v }),
    withRepeat: (v: unknown) => v,
    withTiming: (v: number) => v,
  };
});

vi.mock("@/features/tasks/CircularProgressRing", () => ({ CircularProgressRing: () => <i data-ring="true" /> }));
vi.mock("react-native-svg", () => {
  const mark = (props: { testID?: string; fill?: string; stroke?: string; children?: ReactNode }) => (
    <i data-testid={props.testID} data-fill={props.fill} data-stroke={props.stroke}>
      {props.children}
    </i>
  );
  return { default: mark, Circle: mark, Path: mark, Rect: mark };
});
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 47, bottom: 34, left: 0, right: 0 }) }));
vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ navigate: vi.fn(), push: vi.fn(), popTo: vi.fn() }) }));
vi.mock("@tanstack/react-query", () => ({ useQueryClient: () => ({ invalidateQueries: vi.fn() }) }));
vi.mock("@/services", () => ({
  api: { chat: { settleProposal: vi.fn() } },
  prefsStore: { getState: () => ({ room: 1, setRoom: vi.fn() }) },
}));
vi.mock("@/state/queries", () => ({ useOpenSecondState: () => ({ data: undefined }) }));
vi.mock("@/state/query", () => ({ queryKeys: { allStates: ["states"] } }));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#F8F6F2",
      surface: "#FFFFFF",
      surfaceL2: "#FFFFFF",
      surfaceL3: "#F4F0E9",
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      primary: "#1B1712",
      onPrimary: "#FFFFFF",
      controlFill: "#F3EEE5",
      borderDefault: "#E7E1D7",
      borderHeavy: "#D6CEC1",
      statusWarning: "#B86A0A",
      statusSuccess: "#1F7A4D",
      statusErrorBg: "#FBE7E3",
      danger: "#C4382A",
      done: "#1F7A4D",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      waitingInk: "#1B1712",
      work: "#2F7FCB",
      okDot: "#3BA56E",
      track: "rgba(40, 28, 12, 0.10)",
      glassShadow: "#3C280A",
      circle: 44,
      capsule: 44,
    },
  }),
}));

vi.mock("@/ui", () => ({
  ActionSheet: ({ visible, actions }: { visible: boolean; actions: { label: string }[] }) =>
    visible ? (
      <ul>
        {actions.map((a) => (
          <li key={a.label}>{a.label}</li>
        ))}
      </ul>
    ) : null,
  FloatingTopBar: ({ left, center, right, testID }: { left?: ReactNode; center?: ReactNode; right?: ReactNode; testID?: string }) => (
    <header data-testid={testID}>
      {left}
      {center}
      {right}
    </header>
  ),
  GlassCircle: ({ testID, label, dot, onPress, children }: Props & { label: string; dot?: boolean }) => {
    seen.props.set(testID!, { onPress });
    return (
      <div data-testid={testID} aria-label={label} data-dot={dot ? "sun" : undefined}>
        {children}
      </div>
    );
  },
  floatingTopInset: (top: number) => top + 64,
  GlassPill: box("div"),
  GroupAvatar: ({ testID, faces, showRing }: { testID?: string; faces: readonly { id: string }[]; showRing?: boolean }) => (
    <b data-testid={testID} data-group-faces={faces.map((f) => f.id).join(",")} data-show-ring={String(showRing)} />
  ),
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, state, name }: { role: string; state?: string; name: string }) => (
    <b data-role={role} data-state={state} data-name={name} />
  ),
  Text: box("span"),
  castRoleFor: ({ name }: { name?: string | null }) => (/coder|billing/i.test(name ?? "") ? "coder" : "scout"),
}));

const { ChatTopBar } = await import("./ChatTopBar");

const { ChatTitle } = await import("./ChatTitle");
const { LivePlanDock } = await import("./LivePlanDock");
const { AnchorThreadLine } = await import("./AnchorThreadLine");
const { ProposalCards } = await import("./ProposalCards");
const { ThreadsView, flattenThreadSections, getThreadListItemType, threadListItemKey } = await import("./ThreadsView");
const { ThreadGlyph } = await import("./ThreadGlyphs");
const { chatMenuItems } = await import("./chatHeader");
const { openRoomThread } = await import("@/navigation/openTask");

const noop = () => undefined;

describe("the room's floating top bar", () => {
  const menu = chatMenuItems({ agent: { name: "Coder" }, agents: null, approvals: null, muted: false, links: 0 });
  const onTitle = vi.fn();
  const onThreads = vi.fn();
  const onMenuOpen = vi.fn();
  const bar = (extra: Partial<ComponentProps<typeof ChatTopBar>> = {}) =>
    renderToStaticMarkup(
      <ChatTopBar
        left={{ kind: "rooms", label: "Team", unreadCount: 3, accessibilityLabel: "Back to your team, 3 unread" }}
        onBack={noop}
        title={
          <ChatTitle
            name="Coder"
            status={{ text: "Ready", tone: "secondary" }}
            face={{ kind: "one", role: "coder", lead: false }}
            onPress={onTitle}
          />
        }
        right={{ kind: "threads", tone: "idle", onPress: onThreads }}
        menu={menu}
        menuOpen={false}
        onMenuOpen={onMenuOpen}
        onMenu={noop}
        {...extra}
      />,
    );

  it("holds three controls and nothing else: back with its count, the title capsule, and the room's Threads", () => {
    const html = bar();
    expect(html).toContain('data-testid="chat-top-bar"');
    expect(html).toContain('aria-label="Back to your team, 3 unread"');
    expect(html).toContain('data-testid="chat-back-unread"');
    expect(html).toContain('aria-label="Coder, Ready"');
    expect(html).toContain('data-testid="chat-threads"');
    // No live-work ring, no floating island and no ••• beside them; the only words are the room's name and the count.
    expect(html).not.toMatch(/live-work-ring|room-island|chat-menu/);
    expect(html.replace(/<[^>]*>/g, "")).toBe("3Coder");
    press("chat-threads");
    expect(onThreads).toHaveBeenCalledOnce();
  });

  it("dots the Threads button amber while one waits on you, blue while one works, and not at all at rest", () => {
    const threads = (tone: "waiting" | "working" | "idle") => bar({ right: { kind: "threads", tone, onPress: noop } });
    expect(threads("waiting")).toContain('data-testid="threads-dot-waiting" data-fill="#B86A0A"');
    expect(threads("waiting")).toContain('aria-label="Threads, one waits on you"');
    expect(threads("working")).toContain('data-testid="threads-dot-working" data-fill="#2F7FCB"');
    expect(threads("idle")).not.toContain("threads-dot");
  });

  it("opens the agent's configuration and the conversation's settings from the title", () => {
    expect(bar()).not.toContain("<ul>");
    press("chat-title");
    expect(onTitle).toHaveBeenCalledOnce();
    expect(seen.props.get("chat-title")!.accessibilityHint).toBe("Opens this conversation's settings");
    const open = bar({ menuOpen: true });
    for (const label of ["Agent configuration (Coder)", "Notifications", "Node card and links"])
      expect(open).toContain(`<li>${label}</li>`);
  });

  it("keeps a thread's own menu at the right inside a thread", () => {
    const html = bar({
      left: { kind: "threadBack", label: "Launch", accessibilityLabel: "Back to Launch" },
      right: { kind: "menu", waiting: true },
    });
    expect(html).toContain('aria-label="Back to Launch"');
    expect(html).toContain('data-testid="chat-menu"');
    expect(html).toContain('data-dot="sun"');
    expect(html).not.toContain("chat-threads");
    press("chat-menu");
    expect(onMenuOpen).toHaveBeenCalledWith(true);
  });

  it("keeps a working room's title capsule calm with no working dot, and draws a channel with unringed GroupAvatar", () => {
    const working = renderToStaticMarkup(
      <ChatTitle
        name="Billing PR"
        status={{ text: "Working", tone: "secondary" }}
        face={{ kind: "one", role: "coder", lead: false }}
        working
        onPress={noop}
      />,
    );
    expect(working).toContain('data-state="idle"');
    const channel = renderToStaticMarkup(
      <ChatTitle
        name="Northstar"
        status={{ text: "Ready", tone: "secondary" }}
        face={{
          kind: "channel",
          room: 7,
          faces: [
            { id: "theo", name: "Theo", role: "coder", lookKey: "coder:A2", isLead: true },
            { id: "elena", name: "Elena", role: "scout", lookKey: "scout:C5", isLead: false },
          ],
          icon: null,
        }}
        onPress={noop}
      />,
    );
    expect(channel).toContain('data-testid="chat-header-group-avatar-7"');
    expect(channel).toContain('data-group-faces="theo,elena"');
    expect(channel).toContain('data-show-ring="false"');

    const emptyChannel = renderToStaticMarkup(
      <ChatTitle
        name="book-club"
        status={{ text: "Ready", tone: "secondary" }}
        face={{ kind: "channel", room: 8, faces: [], icon: null }}
        onPress={noop}
      />,
    );
    expect(emptyChannel).toContain('data-group-faces=""');
    expect(emptyChannel).toContain('data-show-ring="false"');
  });
});

describe("the plan card", () => {
  const items: LivePlanItem[] = [
    { id: "1", title: "Add the yearly plan", status: "done" },
    { id: "2", title: "Prorate upgrades", status: "in_progress", activeLabel: "Prorating upgrades" },
    { id: "3", title: "Open the PR for Maya", status: "pending" },
  ];

  it("heads with how far the plan is, Stop while it runs, a live-blue bar, and the step on now", () => {
    const html = renderToStaticMarkup(<LivePlanDock items={items} onStop={noop} />);
    expect(html).toContain("Plan · 1 of 3 steps");
    expect(html).toContain('data-testid="live-plan-stop"');
    expect(html).toContain("&quot;width&quot;:&quot;33%&quot;");
    expect(html).toContain("#2F7FCB");
    expect(html).toContain("Prorating upgrades");
    // Folded: only the step on now shows under the bar.
    expect(html).not.toContain("Add the yearly plan");
  });

  it("has no Stop once nothing runs it", () => {
    expect(renderToStaticMarkup(<LivePlanDock items={items} />)).not.toContain("live-plan-stop");
  });
});

describe("a thread's whisper line", () => {
  it("says where the thread stands with its face and ticks, centred and quiet", () => {
    const thread: AnchorThread = {
      room: 40,
      task: 12,
      key: "T-12",
      title: "Billing PR",
      status: "working",
      live: "running",
      planDone: 4,
      planTotal: 5,
      replies: 2,
    };
    const html = renderToStaticMarkup(<AnchorThreadLine thread={thread} onOpen={noop} />);
    expect(html).toContain("Working on");
    expect(html).toContain('data-role="coder"');
    expect(html).toContain("Billing PR (4/5)");
    expect(html).toContain("&quot;fontSize&quot;:13.5");
    expect(html).toContain("&quot;alignSelf&quot;:&quot;center&quot;");
  });
});

describe("the in-chat choice card", () => {
  it("draws a proposal with its Waiting pill, its scope quoted, an outlined Not now and a sun Start", () => {
    const proposal: TaskProposal = {
      id: 5,
      kind: "task",
      title: "Email Maya Patel at Northstar",
      summary: "Ask to move the Toronto kickoff to Tuesday at 2 PM.",
      state: "proposed",
    };
    const html = renderToStaticMarkup(<ProposalCards room={1} proposals={[proposal]} />);
    expect(html).toContain('data-testid="proposal-waiting-5"');
    expect(html).toContain("Waiting");
    expect(html).toContain("Proposed thread");
    expect(html).toContain("Ask to move the Toronto kickoff");
    expect(html).toContain('data-testid="proposal-dismiss-5"');
    expect(html).toContain('data-testid="proposal-start-5"');
    expect(html).toContain("#FFB84D");
  });
});

describe("the Threads page", () => {
  const now = new Date("2026-12-09T12:00:00Z");
  const thread = (task: number, extra: Partial<ListedThread>): ListedThread => ({
    id: `task:${task}`,
    task,
    session: null,
    key: String(task),
    title: `Thread ${task}`,
    status: "working",
    policy: "guarded",
    running: false,
    waiting: false,
    finished: false,
    step: null,
    planDone: null,
    planTotal: null,
    place: null,
    threadRoom: 30 + task,
    lastAt: new Date("2026-12-07T12:00:00Z"),
    group: "idle",
    line: "",
    artifacts: 0,
    ...extra,
  });
  const threads = [
    thread(1, { title: "Launch page", group: "working", line: "Write the intro · 2/5", lastAt: new Date("2026-12-09T11:58:00Z") }),
    thread(2, { title: "Pick a venue", group: "waiting", line: "Pick one of two venues in Toronto", artifacts: 62 }),
    thread(3, { title: "Vendor shortlist", line: "Three vendors left", artifacts: 1 }),
    thread(4, { title: "Kickoff notes", group: "resolved", line: "Sent to the team" }),
  ];
  const view = (extra: Partial<ComponentProps<typeof ThreadsView>> = {}) =>
    renderToStaticMarkup(<ThreadsView visible onClose={noop} threads={threads} usage={null} onOpenThread={noop} now={now} {...extra} />);

  it("heads each section with its count, in order, and keeps Resolved folded", () => {
    const html = view();
    expect([...html.matchAll(/data-testid="threads-section-(\w+)"/g)].map((m) => m[1])).toEqual(["working", "waiting", "idle", "resolved"]);
    expect(html).toContain("Waiting on you · 1");
    expect(html).toContain("Resolved · 1");
    expect(html).not.toContain("Kickoff notes");
    expect(seen.props.get("threads-section-idle")!.accessibilityState).toEqual({ expanded: true });
    expect(seen.props.get("threads-section-resolved")!.accessibilityState).toEqual({ expanded: false });
  });

  it("draws each thread's mark, name, age and line", () => {
    const html = view();
    for (const group of ["working", "waiting", "idle"]) expect(html).toContain(`data-testid="thread-glyph-${group}"`);
    expect(html).toContain('aria-label="Launch page, Write the intro · 2/5, 2m"');
    expect(html).toContain('aria-label="Pick a venue, Pick one of two venues in Toronto, 2d, 62 artifacts"');
  });

  it("hangs a pill counting the artifacts from the mark, only where there are any", () => {
    const html = view();
    expect(html).toContain("62 artifacts");
    expect(html).toContain("1 artifact<");
    expect(html).toContain('data-testid="thread-connector-task:2"');
    expect(html).not.toContain('data-testid="thread-connector-task:1"');
    expect(html).not.toContain('data-testid="thread-artifacts-task:1"');
  });

  it("keeps a resolved thread to one line: its mark, name and age, whatever it produced", () => {
    const row = (group: ListedThread["group"]) =>
      view({
        threads: [thread(5, { title: "Work on canvas layout", group, line: "Layout approved", artifacts: 62 })],
        initialQuery: "canvas",
      });
    const html = row("resolved");
    expect(html).toContain('data-testid="thread-glyph-resolved"');
    expect(html).toContain('aria-label="Work on canvas layout, 2d"');
    expect(html).not.toContain("Layout approved");
    for (const part of ["line", "connector", "artifacts"]) expect(html).not.toContain(`data-testid="thread-${part}-task:5"`);
    for (const group of ["working", "waiting", "idle"] as const) {
      const full = row(group);
      expect(full).toContain('aria-label="Work on canvas layout, Layout approved, 2d, 62 artifacts"');
      for (const part of ["line", "connector", "artifacts"]) expect(full).toContain(`data-testid="thread-${part}-task:5"`);
    }
  });

  it("marks a resolved thread with a filled disc, its tick cut out in the page's ground", () => {
    expect(renderToStaticMarkup(<ThreadGlyph group="resolved" />)).toBe(
      '<i data-testid="thread-glyph-resolved"><i data-fill="#706659"></i><i data-fill="none" data-stroke="#F8F6F2"></i></i>',
    );
  });

  it("carries the title in the top bar once the large one has scrolled under it, still switching sides", () => {
    for (const initialScrollY of [0, 28]) expect(view({ initialScrollY })).not.toContain("threads-bar-title");
    const html = view({ initialScrollY: 29 });
    expect(html).toContain('data-testid="threads-bar-title" aria-label="Threads"');
    expect(html).toContain('data-testid="threads-large-title" data-style="{&quot;opacity&quot;:0}"');
    expect(view()).toContain('data-testid="threads-large-title"><');
    const bar = html.slice(html.indexOf("<header"), html.indexOf("</header>"));
    expect(bar).toContain(">Threads</span>");
    expect(bar).toContain('data-icon="chevron-expand"');
    expect(seen.props.get("threads-bar-title")).toMatchObject({ accessibilityHint: "Switches to Context", disabled: false });
    expect(view({ initialScrollY: 29, initialTab: "context" })).toContain('data-testid="threads-bar-title" aria-label="Context"');
    // Inside a thread it is only a title: nothing to switch to.
    const alone = view({ initialScrollY: 29, threads: null });
    expect(alone.slice(alone.indexOf("<header"))).not.toContain("chevron-expand");
    expect(seen.props.get("threads-bar-title")!.disabled).toBe(true);
  });

  it("searches titles and lines, opening Resolved for its matches, and says when nothing matches", () => {
    const html = view({ initialQuery: "kickoff" });
    expect(html).toContain('data-testid="threads-search-input"');
    expect(html).toContain("Kickoff notes");
    expect(html).not.toContain("Launch page");
    expect(view({ initialQuery: "TORONTO" })).toContain("Pick a venue");
    expect(view({ initialQuery: "zebra" })).toContain("No threads match “zebra”.");
    expect(view()).not.toContain("threads-search-input");
    expect(view({ threads: [] })).toContain("No threads here yet");
  });

  it("opens a thread's conversation right from its row, and closes back to the chat", () => {
    const onOpenThread = vi.fn();
    const onClose = vi.fn();
    view({ onOpenThread, onClose });
    press("thread-row-task:2");
    expect(onOpenThread).toHaveBeenCalledWith(threads[1]);
    press("threads-back");
    expect(onClose).toHaveBeenCalledOnce();
    // The row's thread leads to its own room, never the task's page.
    const navigation = { navigate: vi.fn(), popTo: vi.fn() };
    const setRoom = vi.fn();
    openRoomThread(navigation, setRoom, threads[1]!, undefined);
    expect(setRoom).toHaveBeenCalledWith(32);
    expect(navigation.popTo).toHaveBeenCalledWith("Chat", { room: 32 });
    expect(navigation.navigate).not.toHaveBeenCalled();
  });

  it("switches to the Context side from its title: the pinned chips, the files and the Agents discussing", () => {
    expect(view()).toContain('aria-label="Threads"');
    expect(seen.props.get("threads-title")!.accessibilityHint).toBe("Switches to Context");
    const html = view({
      initialTab: "context",
      roomName: "Northstar launch",
      pinned: [{ id: 1, label: "Budget cap $14k" }],
      files: [
        {
          key: "/uploads/a.pdf",
          file: { name: "northstar-quote.pdf", url: "/uploads/a.pdf", kind: "file" },
          line: "File · from you",
        },
      ],
      discussing: [
        { id: "scout", name: "Scout", line: "Northwind is $3k cheaper." },
        { id: "guard", name: "Guard", line: "Northstar is covered." },
      ],
    });
    expect(html).toContain('data-testid="threads-context"');
    expect(html).toContain('aria-label="Context"');
    expect(html).toContain("Pinned for Northstar launch");
    expect(html).toContain("Budget cap $14k");
    expect(html).toContain("Files in this chat");
    expect(html).toContain("northstar-quote.pdf");
    expect(html).toContain("Agents discussing");
    expect(html).toContain("Northwind is $3k cheaper.");
    expect(html).not.toContain("threads-search");
  });

  it("is the Context side alone inside a thread, which has no threads to switch to", () => {
    const html = view({ threads: null });
    expect(html).toContain('data-testid="threads-context"');
    expect(seen.props.get("threads-title")!.disabled).toBe(true);
  });

  it("flattens sections into typed FlashList rows while preserving folded headers and empty lists", () => {
    const html = view();
    expect(html).toContain('data-flash-list="true"');
    expect(html).toContain('data-item-type="header"');
    expect(html).toContain('data-item-type="thread"');

    const sections = [
      { key: "working" as const, label: "Working", collapsed: false, threads: [threads[0]!] },
      { key: "resolved" as const, label: "Resolved", collapsed: true, threads: [threads[3]!] },
    ];
    expect(flattenThreadSections([], () => true)).toEqual([]);
    const flat = flattenThreadSections(sections, (s) => !s.collapsed);
    expect(flat.map((item) => threadListItemKey(item))).toEqual(["header:working", "thread:task:1", "header:resolved"]);
    expect(flat.map((item) => getThreadListItemType(item))).toEqual(["header", "thread", "header"]);
  });
});
