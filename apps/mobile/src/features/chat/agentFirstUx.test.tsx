import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import {
  ApiError,
  errorCodeOf,
  type Agent,
  type AgentRow,
  type DelegationGroupBlock,
  type RoomRow,
  type SpaceView,
  type ThreadDetail,
  type ThreadMeta,
} from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const captured = vi.hoisted(() => ({
  presses: new Map<string, (e?: { stopPropagation?: () => void }) => void>(),
}));

type Props = {
  children?: ReactNode;
  testID?: string;
  accessibilityLabel?: string;
  onPress?: (e?: { stopPropagation?: () => void }) => void;
} & Record<string, unknown>;
function box(tag: "div" | "span") {
  return function Box({ children, testID, accessibilityLabel, onPress }: Props) {
    if (testID && onPress) captured.presses.set(testID, onPress);
    const El = tag;
    return (
      <El data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </El>
    );
  };
}

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  ScrollView: box("div"),
  Pressable: box("div"),
  Modal: ({ visible, children }: { visible: boolean; children?: ReactNode }) => (visible ? <div>{children}</div> : null),
  KeyboardAvoidingView: box("div"),
  TextInput: () => null,
  Alert: { alert: vi.fn() },
  useWindowDimensions: () => ({ width: 390, height: 844 }),
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 44, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("react-native-reanimated", () => ({
  default: { View: box("div") },
  View: box("div"),
  FadeIn: { duration: () => undefined },
  FadeOut: { duration: () => undefined },
  LinearTransition: { duration: () => undefined },
  useReducedMotion: () => false,
}));

vi.mock("react-native-svg", () => ({
  default: function MockSvg({ children }: { children?: ReactNode }) {
    return <svg>{children}</svg>;
  },
  Svg: function MockSvgNamed({ children }: { children?: ReactNode }) {
    return <svg>{children}</svg>;
  },
  Circle: function MockCircle() {
    return <circle />;
  },
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  MOTION: { fast: 140, base: 180 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#FAF8F4",
      surface: "#FFFFFF",
      surfaceL1: "#FFFFFF",
      surfaceL2: "#F4F1EA",
      surfaceL3: "#EAE6DD",
      text: "#181715",
      textSecondary: "#615D57",
      textTertiary: "#8B867E",
      border: "#E2DDD4",
      borderDefault: "#D8D2C8",
      controlFill: "#EFECE5",
      working: "#1E7F4F",
      done: "#1E7F4F",
      needsYou: "#9A5B00",
      statusWarning: "#C27803",
      danger: "#B42318",
      accent: "#181715",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { pill: 999, md: 12, lg: 20 },
    warm: { glassEdge: "#E5E0D7", sun: "#E59A1A", waitingInk: "#9A5B00" },
  }),
}));

vi.mock("@/ui", () => ({
  EditorialHeading: ({ lead, serif }: { lead: string; serif: string }) => <h1>{`${lead} ${serif}`}</h1>,
  EmptyState: ({ title }: { title: string }) => <div>{title}</div>,
  ErrorState: ({ message }: { message: string }) => <div>{message}</div>,
  GlassCircle: () => null,
  GlassPill: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Loading: () => null,
  WarmGlow: () => null,
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
  Icon: ({ name }: { name: string }) => <span data-icon={name} />,
  MentionAvatar: ({ name }: { name: string }) => <span data-mention-avatar={name} />,
  TeammateAvatar: ({ role }: { role: string }) => <span data-avatar={role} />,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
  Button: ({ label, testID }: { label: string; testID?: string }) => (
    <button type="button" data-testid={testID}>
      {label}
    </button>
  ),
  Sheet: ({ visible, title, children }: { visible: boolean; title: string; children?: ReactNode }) =>
    visible ? (
      <div data-testid="sheet" aria-label={title}>
        {children}
      </div>
    ) : null,
  TextField: ({ testID, placeholder }: { testID?: string; placeholder?: string }) => (
    <input data-testid={testID} placeholder={placeholder} />
  ),
  castRoleFor: ({ id }: { id: string | number }) => (id === "main" ? "lead" : id === "coder" ? "coder" : "scout"),
}));

vi.mock("@/features/settings/FloatingPage", () => ({
  FloatingPage: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  useFloatingChrome: vi.fn(),
}));
vi.mock("@/state/queries", () => ({
  useAgents: () => ({ data: [], isPending: false, isError: false, refetch: vi.fn() }),
  useOpenSecondState: () => ({ data: undefined, refetch: vi.fn() }),
  useOpenAgentDm: () => ({ mutateAsync: vi.fn(), isPending: false }),
}));
vi.mock("@/state/spaces", () => ({
  useSpaces: () => ({ data: { spaces: [] }, refetch: vi.fn() }),
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/openChat", () => ({ openChat: vi.fn() }));
vi.mock("@/features/tasks/CircularProgressRing", () => ({
  CircularProgressRing: ({ done, total }: { done: number; total: number }) => <span data-ring={`${done}/${total}`} />,
}));
vi.mock("@/features/agents/NewTeammateSheet", () => ({
  NewTeammateSheet: () => null,
}));

const { SpaceTeammatesContent } = await import("@/features/agents/SpaceTeammatesView");
const { DelegationGroupCard } = await import("./DelegationGroupCard");
const { resolveMobileMessageAuthor } = await import("./messageAttribution");
const { ThreadAssigneeSheet } = await import("./ThreadAssigneeSheet");
const { ThreadPillBar } = await import("./ThreadPillBar");
const { buildThreadPillSummary } = await import("./threadSecondScreen");

const AGENTS: AgentRow[] = [
  { id: "main", name: "Ember", principal: "owner", room: 1, dmRoomId: 1, homeSpace: 1, enabled: true, pendingApprovals: 0 },
  {
    id: "coder",
    name: "Coder",
    principal: "owner",
    room: 10,
    dmRoomId: 10,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    maxConcurrentThreads: 4,
  },
  {
    id: "scout",
    name: "Scout",
    principal: "owner",
    room: null,
    dmRoomId: null,
    homeSpace: 2,
    enabled: true,
    pendingApprovals: 0,
    maxConcurrentThreads: 4,
  },
];

describe("Mobile Agent-First W11 UX", () => {
  it("extracts machine-readable error codes cleanly for 409 stale_fence handling", () => {
    const stale = new ApiError(409, "Fence token is stale", { error: "Fence token is stale", code: "stale_fence" });
    expect(errorCodeOf(stale)).toBe("stale_fence");
    expect(errorCodeOf(new Error("boom"))).toBeUndefined();
  });

  it("shows author attribution in multi-agent Channels and stays quiet in 1:1 DMs", () => {
    const channel: RoomRow = {
      id: 2,
      name: "engineering",
      kind: "ongoing",
      unread: 0,
      needs: 0,
      busy: false,
      active: true,
      agents: [
        { agent: "main", name: "Ember", mode: "active", lanePolicy: "per_channel", role: "member" },
        { agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" },
      ],
    };
    const dm: RoomRow = {
      id: 10,
      name: "Coder",
      kind: "direct",
      unread: 0,
      needs: 0,
      busy: false,
      active: true,
      agents: [{ agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" }],
    };

    const inChannel = resolveMobileMessageAuthor({
      message: { authorAgentId: "coder" },
      agents: AGENTS,
      room: channel,
      fallbackAuthor: "Ember",
      isDirectDm: false,
      warmLook: true,
    });
    expect(inChannel.isMultiAgentChannel).toBe(true);
    expect(inChannel.showAuthorHeader).toBe(true);
    expect(inChannel.authorName).toBe("Coder");

    const inDm = resolveMobileMessageAuthor({
      message: { authorAgentId: "coder" },
      agents: AGENTS,
      room: dm,
      fallbackAuthor: "Coder",
      isDirectDm: true,
      warmLook: true,
    });
    expect(inDm.isMultiAgentChannel).toBe(false);
    expect(inDm.showAuthorHeader).toBe(false);
  });

  it("renders DelegationGroupCard with running/completed/failed states and wires child & cancel presses", () => {
    captured.presses.clear();
    const onOpenThread = vi.fn();
    const onCancelGroup = vi.fn();
    const block: DelegationGroupBlock = {
      groupId: "dlg-mobile-1",
      parentThreadId: 50,
      summaryTitle: "Parallel audit",
      rollupPolicy: "on_all_siblings_terminal",
      completed: 1,
      failed: 1,
      canceled: 0,
      total: 3,
      children: [
        { threadId: 51, title: "Fix retry", assigneeAgentId: "coder", state: "running", depth: 1, fenceToken: 1, budgetSpentCents: 0 },
        { threadId: 52, title: "Check docs", assigneeAgentId: "scout", state: "completed", depth: 1, fenceToken: 1, budgetSpentCents: 0 },
        { threadId: 53, title: "Smoke test", assigneeAgentId: "main", state: "failed", depth: 1, fenceToken: 1, budgetSpentCents: 0 },
      ],
    };

    const html = renderToStaticMarkup(
      <DelegationGroupCard block={block} agents={AGENTS} onOpenThread={onOpenThread} onCancelGroup={onCancelGroup} />,
    );
    expect(html).toContain("Parallel audit");
    expect(html).toContain("1 running · 1/3 done · 1 failed");
    expect(html).toContain('data-testid="delegation-child-51"');
    expect(html).toContain('data-testid="delegation-group-cancel"');

    captured.presses.get("delegation-child-51")?.();
    captured.presses.get("delegation-group-cancel")?.();
    expect(onOpenThread).toHaveBeenCalledWith(51);
    expect(onCancelGroup).toHaveBeenCalledWith(50);
  });

  it("wires headless agent Chat press (dmRoomId: null) to lazy onMessageAgent", () => {
    captured.presses.clear();
    const headless: Agent = {
      id: "scout",
      name: "Scout",
      principal: "owner",
      room: null,
      dmRoomId: null,
      homeSpace: 1,
      enabled: true,
      pendingApprovals: 0,
    };
    const spaces: SpaceView[] = [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-01-01T00:00:00Z" }];
    const onMessageAgent = vi.fn();
    renderToStaticMarkup(
      <SpaceTeammatesContent
        groups={[{ spaceId: 1, spaceName: "Personal", personal: true, teammates: [headless] }]}
        spaces={spaces}
        selectedSpaceId={null}
        chief={{ id: "main", name: "Ember", room: 1 }}
        onSelectSpace={vi.fn()}
        onOpenTeammate={vi.fn()}
        onOpenChat={vi.fn()}
        onMessageAgent={onMessageAgent}
      />,
    );
    const stopPropagation = vi.fn();
    captured.presses.get("teammate-chat-scout")?.({ stopPropagation });
    expect(stopPropagation).toHaveBeenCalledOnce();
    expect(onMessageAgent).toHaveBeenCalledWith(headless);
  });

  it("keeps ThreadPillBar calm when uncapped and renders inline assignee pill + guest section in picker sheet", async () => {
    const thread: ThreadMeta = { room: 80, parent: 2, parentName: "engineering", task: 12, running: false };
    const detail: ThreadDetail = {
      id: 80,
      handle: "thread-80",
      title: "Fix retry",
      spaceId: 1,
      channelId: 2,
      status: "active",
      activity: "idle",
      threadGroup: "idle",
      threadState: "ready",
      surface: "home_direct",
      statusLabel: "Ready",
      statusSummary: "",
      assigneeKind: "agent",
      assigneeAgentId: "coder",
      fenceToken: 7,
      unread: 0,
      replies: 0,
      createdAt: "2026-12-23T00:00:00Z",
      updatedAt: "2026-12-23T00:00:00Z",
      messages: [],
      earlier: false,
    };

    const summary = buildThreadPillSummary({ thread, detail, handoff: null, data: { agents: AGENTS } as never });
    const barHtml = renderToStaticMarkup(
      <ThreadPillBar summary={summary} onOpenPlan={vi.fn()} onOpenOutputs={vi.fn()} onOpenLiveScreen={vi.fn()} onOpenAssignee={vi.fn()} />,
    );
    expect(barHtml).toContain('data-testid="thread-assignee-pill"');
    expect(barHtml).toContain("Coder");
    expect(barHtml).not.toContain('data-testid="thread-budget-pill"');
    expect(barHtml).not.toContain("fence");

    captured.presses.clear();
    const onAssign = vi.fn(() =>
      Promise.reject(new ApiError(409, "Fence token is stale", { error: "Fence token is stale", code: "stale_fence" })),
    );
    const sheetHtml = renderToStaticMarkup(
      <ThreadAssigneeSheet
        visible
        spaceId={1}
        assigneeKind="agent"
        assigneeAgentId="coder"
        agents={AGENTS}
        onAssign={onAssign}
        onRefreshThread={vi.fn(() => Promise.resolve(undefined))}
        onClose={vi.fn()}
      />,
    );
    expect(sheetHtml).toContain('data-testid="assignee-option-human"');
    expect(sheetHtml).toContain('data-testid="assignee-option-coder"');
    expect(sheetHtml).toContain("Guest · this thread only");

    captured.presses.get("assignee-option-scout")?.();
    await Promise.resolve();
    expect(onAssign).toHaveBeenCalledWith({
      assigneeKind: "agent",
      assigneeAgentId: "scout",
      guest: true,
    });
  });
});
