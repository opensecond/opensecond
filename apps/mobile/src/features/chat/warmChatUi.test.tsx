import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { AnchorThread, LivePlanItem, TaskProposal } from "@/api";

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
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
  View: box("div"),
  Pressable: box("div"),
  ScrollView: box("div"),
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
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 47, bottom: 34, left: 0, right: 0 }) }));
vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@tanstack/react-query", () => ({ useQueryClient: () => ({ invalidateQueries: vi.fn() }) }));
vi.mock("@/services", () => ({ api: { chat: { settleProposal: vi.fn() } } }));
vi.mock("@/state/query", () => ({ queryKeys: { allStates: ["states"] } }));

vi.mock("@/theme", () => ({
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
  GlassCircle: ({ testID, label, dot }: { testID?: string; label: string; dot?: boolean }) => (
    <div data-testid={testID} aria-label={label} data-dot={dot ? "sun" : undefined} />
  ),
  GlassPill: box("div"),
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, state, name }: { role: string; state?: string; name: string }) => (
    <b data-role={role} data-state={state} data-name={name} />
  ),
  Text: box("span"),
  castRoleFor: ({ name }: { name?: string | null }) => (/coder|billing/i.test(name ?? "") ? "coder" : "scout"),
}));

const { ChatTopBar } = await import("./ChatTopBar");
vi.mock("@/features/notifications/ChannelIcon", () => ({ ChannelIcon: ({ room }: { room: number }) => <b data-channel={room} /> }));

const { ChatTitle } = await import("./ChatTitle");
const { LiveWorkRing, LIVE_RING_MAX } = await import("@/features/liveWork/LiveRing");
const { LivePlanDock } = await import("./LivePlanDock");
const { AnchorThreadLine } = await import("./AnchorThreadLine");
const { ProposalCards } = await import("./ProposalCards");
const { ThreadsContextSheet } = await import("./ThreadsContextSheet");
const { chatMenuItems } = await import("./chatHeader");

const noop = () => undefined;

describe("the room's floating top bar", () => {
  it("floats a back circle, the title capsule with the teammate's face and name, and the menu circle with its sun dot", () => {
    const html = renderToStaticMarkup(
      <ChatTopBar
        left={{ kind: "rooms", label: "Team", unreadCount: 3, accessibilityLabel: "Back to your team, 3 unread" }}
        onBack={noop}
        title={
          <ChatTitle
            name="OpenSecond"
            status={{ text: "Ready", tone: "secondary" }}
            face={{ kind: "one", role: "lead", lead: true }}
            onPress={noop}
          />
        }
        menu={chatMenuItems({ agents: null, approvals: null, threads: true, muted: false, links: 0 })}
        onMenu={noop}
        waiting
      />,
    );
    expect(html).toContain('data-testid="chat-top-bar"');
    expect(html).toContain('aria-label="Back to your team, 3 unread"');
    expect(html).toContain('data-testid="chat-back-unread"');
    expect(html).toContain('data-testid="chat-title"');
    expect(html).toContain('aria-label="OpenSecond, Ready"');
    expect(html).toContain('data-role="lead"');
    expect(html).toContain("OpenSecond");
    expect(html).toContain('data-testid="chat-menu"');
    expect(html).toContain('data-dot="sun"');
  });

  it("keeps live work beside the menu to one small ring, no words to push the room's name out", () => {
    const work = (n: number) =>
      Array.from({ length: n }, (_, i) => ({
        key: `task:${i}`,
        kind: "task" as const,
        task: i,
        session: null,
        title: "Clean up branches",
        room: 1,
        roomName: "Main",
        threadRoom: null,
        planDone: null,
        planTotal: null,
        step: "Checking every branch by hand",
        since: null,
      }));
    const bar = (n: number) =>
      renderToStaticMarkup(
        <ChatTopBar
          left={{ kind: "rooms", label: "Team", unreadCount: 0, accessibilityLabel: "Back to your team" }}
          onBack={noop}
          title={
            <ChatTitle
              name="Maya Run"
              status={{ text: "Working", tone: "secondary" }}
              face={{ kind: "one", role: "lead", lead: true }}
              onPress={noop}
            />
          }
          live={<LiveWorkRing items={work(n)} onPress={noop} />}
          menu={[]}
          onMenu={noop}
          waiting={false}
        />,
      );
    expect(LIVE_RING_MAX).toBeLessThanOrEqual(44);
    const one = bar(1);
    expect(one).toContain('data-testid="live-work-ring"');
    expect(one).toContain(`&quot;maxWidth&quot;:${LIVE_RING_MAX}`);
    // What it is on is read out, never drawn.
    expect(one).toMatch(/aria-label="1 working · Checking/);
    expect(one.replace(/<[^>]*>/g, "")).toBe("Maya Run");
    expect(bar(3).replace(/<[^>]*>/g, "")).toBe("Maya Run3");
    expect(bar(14).replace(/<[^>]*>/g, "")).toBe("Maya Run9+");
    expect(bar(0)).not.toContain("live-work-ring");
  });

  it("puts a working room's face in its working state, and draws a channel with its own icon", () => {
    const working = renderToStaticMarkup(
      <ChatTitle
        name="Billing PR"
        status={{ text: "Working", tone: "secondary" }}
        face={{ kind: "one", role: "coder", lead: false }}
        working
        onPress={noop}
      />,
    );
    expect(working).toContain('data-state="working"');
    const channel = renderToStaticMarkup(
      <ChatTitle
        name="Northstar"
        status={{ text: "Ready", tone: "secondary" }}
        face={{ kind: "channel", room: 7, icon: null }}
        onPress={noop}
      />,
    );
    expect(channel).toContain('data-channel="7"');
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
    expect(html).toContain("Proposed task");
    expect(html).toContain("Ask to move the Toronto kickoff");
    expect(html).toContain('data-testid="proposal-dismiss-5"');
    expect(html).toContain('data-testid="proposal-start-5"');
    expect(html).toContain("#FFB84D");
  });
});

describe("the room's right sheet", () => {
  it("opens on Context with the pinned chips, the files and the Agents discussing", () => {
    const html = renderToStaticMarkup(
      <ThreadsContextSheet
        visible
        onClose={noop}
        threads={[]}
        plan={null}
        usage={null}
        onOpenThread={noop}
        initialTab="context"
        roomName="Northstar launch"
        pinned={[{ id: 1, label: "Budget cap $14k" }]}
        files={[
          {
            key: "/uploads/a.pdf",
            file: { name: "northstar-quote.pdf", url: "/uploads/a.pdf", kind: "file" },
            line: "File · from you",
          },
        ]}
        discussing={[
          { id: "scout", name: "Scout", line: "Northwind is $3k cheaper." },
          { id: "guard", name: "Guard", line: "Northstar is covered." },
        ]}
      />,
    );
    expect(html).toContain('data-testid="threads-context-context"');
    expect(html).toContain("Pinned for Northstar launch");
    expect(html).toContain("Budget cap $14k");
    expect(html).toContain("Files in this chat");
    expect(html).toContain("northstar-quote.pdf");
    expect(html).toContain('data-testid="context-discussing"');
    expect(html).toContain("Agents discussing");
    expect(html).toContain("Northwind is $3k cheaper.");
    expect(html).toContain('data-testid="threads-context-close"');
  });
});
