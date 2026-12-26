import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, ChatMsg, Issue, RoomRow } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const state = vi.hoisted(() => ({
  scheme: "dark" as "dark" | "light",
  pressables: new Map<string, () => void>(),
  styles: new Map<string, unknown>(),
  navigate: vi.fn(),
}));

vi.mock("@react-navigation/native", () => ({
  useNavigation: () => ({ navigate: state.navigate }),
}));

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/theme", () => ({
  useTheme: () => {
    const dark = state.scheme === "dark";
    return {
      scheme: state.scheme,
      chatStyle: "bubbles" as const,
      borderWidth: 1,
      colors: {
        background: dark ? "#0D0D0D" : "#F8F6F2",
        surface: dark ? "#141414" : "#FFFFFF",
        surfaceL2: dark ? "#191919" : "#FFFFFF",
        surfaceL3: dark ? "#212121" : "#F4F0E9",
        surfaceRaised: dark ? "#212121" : "#F4F0E9",
        text: dark ? "#F5F2EC" : "#1B1712",
        textSecondary: dark ? "#B0ACA6" : "#645B50",
        textTertiary: dark ? "#94908A" : "#706659",
        danger: dark ? "#F47F6E" : "#C4382A",
        border: dark ? "#2A2A2A" : "#E7E1D7",
        bubbleTheirs: dark ? "#141414" : "#FFFFFF",
        bubbleTheirsEdge: dark ? "#2A2A2A" : "#E7E1D7",
      },
      spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
      radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
      warm: { sun: "#FFB84D", sunInk: "#1B1712", userBubble: "#EEE8DD" },
    };
  },
}));

vi.mock("react-native", () => ({
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: ({
    children,
    testID,
    style,
    accessibilityLabel,
  }: {
    children?: ReactNode;
    testID?: string;
    style?: unknown;
    accessibilityLabel?: string;
  }) => {
    if (testID) state.styles.set(testID, style);
    return (
      <div data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </div>
    );
  },
  Pressable: ({
    children,
    testID,
    onPress,
    accessibilityLabel,
    accessibilityState,
    style,
  }: {
    children?: ReactNode;
    testID?: string;
    onPress?: () => void;
    accessibilityLabel?: string;
    accessibilityState?: { expanded?: boolean };
    style?: unknown;
  }) => {
    if (testID && onPress) state.pressables.set(testID, onPress);
    if (testID) state.styles.set(testID, typeof style === "function" ? style({ pressed: false }) : style);
    return (
      <button type="button" data-testid={testID} aria-label={accessibilityLabel} aria-expanded={accessibilityState?.expanded}>
        {children}
      </button>
    );
  },
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));

vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
}));

vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#EEEEEE" }));
vi.mock("./warmChat", () => ({ useWarmChat: () => true }));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Markdown: ({ text }: { text: string }) => <div data-testid="markdown-body">{text}</div>,
  TeammateAvatar: ({ name, role }: { name: string; role: string }) => <span data-testid={`face-${role}`} data-name={name} />,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));

const { ThreadUpdateFold, ThreadUpdateRow } = await import("./ThreadUpdateRow");
const { resolveThreadUpdate } = await import("./threadUpdates");

const agents: AgentRow[] = [
  { id: "main", name: "Maya", enabled: true, principal: "owner", dmRoomId: 1 },
  { id: "theo", name: "Theo", enabled: true, principal: "owner", dmRoomId: 2 },
  { id: "elena", name: "Elena", enabled: true, principal: "owner", dmRoomId: 3 },
  { id: "sam", name: "Sam", enabled: true, principal: "owner", dmRoomId: 4 },
];

const rooms: RoomRow[] = [
  { id: 1, name: "Maya", active: true, busy: false, needs: 0, unread: 0, kind: "direct" },
  { id: 42, name: "Fix saved cards at checkout", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "theo" },
  { id: 43, name: "Pick a search vendor", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "elena" },
  { id: 44, name: "Test prices", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "sam" },
];

const makeRollupMsg = (id: number, overrides: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine: false,
  event: true,
  time: "12:58",
  at: "2026-12-26T12:58:00Z",
  text: 'Thread "Fix saved cards at checkout" finished: Done',
  rollup: { room: 42, task: 12, key: "Fix saved cards at checkout", title: "Fix saved cards at checkout", trigger: "done" },
  refs: [
    {
      kind: "thread",
      label: "Fix saved cards at checkout",
      task: 12,
      title: "Fix saved cards at checkout",
      room: 42,
      trigger: "done",
    },
  ],
  ...overrides,
});

const makeIssue = (overrides: Partial<Issue> = {}): Issue => ({
  id: 13,
  key: "K-13",
  title: "Pick a search vendor",
  owner: "owner",
  priority: 2,
  status: "waiting",
  today: false,
  updated: "2026-12-26T13:09:00Z",
  threadRoom: 43,
  assigneeAgentId: "elena",
  decision: {
    question: "Which search vendor should we use?",
    context: "I recommend Typesense. It was faster in the Toronto test.",
    options: ["Typesense", "Algolia"],
    notes: ["$90 a month", "$240 a month"],
    recommend: 0,
  },
  ...overrides,
});

describe("mobile ThreadUpdateRow", () => {
  beforeEach(() => {
    state.scheme = "dark";
    state.pressables.clear();
    state.styles.clear();
    state.navigate.mockReset();
  });

  it("renders a finished thread once as a single calm row in Evening Dark and Morning Light and taps through to the thread", () => {
    for (const scheme of ["dark", "light"] as const) {
      state.scheme = scheme;
      state.pressables.clear();
      const onOpenThread = vi.fn();
      const html = renderToStaticMarkup(
        <ThreadUpdateRow
          message={makeRollupMsg(10)}
          agents={agents}
          rooms={rooms}
          issues={[]}
          onLink={vi.fn()}
          onOpenThread={onOpenThread}
        />,
      );

      expect(html).toContain('data-testid="thread-update-row-10"');
      expect(html).toContain("Theo finished");
      expect(html).toContain("Fix saved cards at checkout");
      expect(html).not.toContain("Roll-up");
      expect(html).not.toContain("finished: Done");
      expect(html).not.toContain("Maya");
      const titleHits = html.match(/Fix saved cards at checkout/g) ?? [];
      expect(titleHits.length).toBeLessThanOrEqual(2); // visible title + aria-label only

      state.pressables.get("thread-update-row-10")?.();
      expect(onOpenThread).toHaveBeenCalledWith(42);
    }
  });

  it("renders a question thread once as an amber card with only the recommended option filled, or none when unset", async () => {
    const onOpenThread = vi.fn();
    const onPickDecision = vi.fn(() => Promise.resolve());
    const askMsg = makeRollupMsg(11, {
      text: 'Thread "Pick a search vendor" needs your decision: Which search vendor should we use?',
      rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
      refs: [{ kind: "thread", label: "Pick a search vendor", task: 13, title: "Pick a search vendor", room: 43, trigger: "ask" }],
    });

    const html = renderToStaticMarkup(
      <ThreadUpdateRow
        message={askMsg}
        agents={agents}
        rooms={rooms}
        issues={[makeIssue()]}
        onLink={vi.fn()}
        onOpenThread={onOpenThread}
        onPickDecision={onPickDecision}
      />,
    );

    expect(html).toContain('data-testid="thread-update-card-11"');
    expect(html).toContain("Elena asks");
    expect(html).toContain("Which search vendor should we use?");
    expect(html).toContain("I recommend Typesense. It was faster in the Toronto test.");
    expect(html).toContain("Typesense");
    expect(html).toContain("Algolia");
    expect(html).not.toContain("Roll-up");
    expect(html).not.toContain("needs your decision:");

    const opt0Style = state.styles.get("thread-update-option-11-0") as { backgroundColor?: string }[];
    const opt1Style = state.styles.get("thread-update-option-11-1") as { backgroundColor?: string }[];
    expect(opt0Style.some((s) => s?.backgroundColor === "#FFB84D")).toBe(true);
    expect(opt1Style.some((s) => s?.backgroundColor === "transparent")).toBe(true);

    state.pressables.get("thread-update-card-header-11")?.();
    expect(onOpenThread).toHaveBeenCalledWith(43);

    state.pressables.get("thread-update-option-11-0")?.();
    await Promise.resolve();
    expect(onPickDecision).toHaveBeenCalledWith(expect.objectContaining({ taskId: 13, threadId: 43 }), "Typesense");

    state.styles.clear();
    renderToStaticMarkup(
      <ThreadUpdateRow
        message={askMsg}
        agents={agents}
        rooms={rooms}
        issues={[makeIssue({ decision: { question: "Pick one?", options: ["Option A", "Option B"], recommend: null } })]}
        onLink={vi.fn()}
      />,
    );
    const flat0 = state.styles.get("thread-update-option-11-0") as { backgroundColor?: string }[];
    const flat1 = state.styles.get("thread-update-option-11-1") as { backgroundColor?: string }[];
    expect(flat0.some((s) => s?.backgroundColor === "#FFB84D")).toBe(false);
    expect(flat1.some((s) => s?.backgroundColor === "#FFB84D")).toBe(false);
  });

  it("never falls back to the lead for unknown agents and hides face/name in a direct chat with the same agent", () => {
    const unknownHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(12, {
          rollup: { room: 99, task: 99, key: "Older thread", title: "Older thread", trigger: "done" },
          refs: [{ kind: "thread", label: "Older thread", task: 99, title: "Older thread", room: 99, trigger: "done" }],
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(unknownHtml).toContain("Finished ");
    expect(unknownHtml).not.toContain("Maya");
    expect(unknownHtml).not.toContain('data-testid="face-');

    const dmHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(13)}
        agents={agents}
        rooms={rooms}
        issues={[]}
        isDirectDm
        dmAgentId="theo"
        onLink={vi.fn()}
      />,
    );
    expect(dmHtml).toContain("Finished ");
    expect(dmHtml).not.toContain("Theo");
    expect(dmHtml).not.toContain('data-testid="face-');
  });

  it("renders resolved asks calmly without buttons, stuck with reason, stopped without reason, real results, and files", () => {
    const askMsg = makeRollupMsg(20, {
      text: 'Thread "Pick a search vendor" needs your decision: Which vendor?',
      rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
      refs: [{ kind: "thread", label: "Pick a search vendor", task: 13, title: "Pick a search vendor", room: 43, trigger: "ask" }],
    });
    const unmatchedHtml = renderToStaticMarkup(
      <ThreadUpdateRow message={askMsg} agents={agents} rooms={rooms} issues={[]} onLink={vi.fn()} />,
    );
    expect(unmatchedHtml).toContain('data-testid="thread-update-row-20"');
    expect(unmatchedHtml).not.toContain("thread-update-option-");

    const answeredHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(21, {
          blocks: [
            {
              kind: "decision",
              payload: { question: "Which vendor?", state: "answered", answeredChoice: "Typesense" },
            },
          ],
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(answeredHtml).toContain("You chose");
    expect(answeredHtml).toContain("Typesense");

    const stuckHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(22, {
          text: 'Thread "Export orders" is blocked: The sign-in expired.',
          rollup: { room: 42, task: 12, key: "Export orders", title: "Export orders", trigger: "blocked" },
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(stuckHtml).toContain("Theo is stuck");
    expect(stuckHtml).toContain("The sign-in expired.");

    const stoppedHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(23, {
          text: 'Thread "Print labels" was stopped: Should not show',
          rollup: { room: 42, task: 12, key: "Print labels", title: "Print labels", trigger: "stopped" },
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(stoppedHtml).toContain("Theo was stopped");
    expect(stoppedHtml).not.toContain("Should not show");

    const resultHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(24, {
          text: 'Thread "Test prices" finished: All 48 prices match.',
          rollup: { room: 44, task: 14, key: "Test prices", title: "Test prices", trigger: "done" },
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(resultHtml).toContain('data-testid="thread-update-result-24"');
    expect(resultHtml).toContain("All 48 prices match.");

    const fileHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(25, {
          files: [{ name: "Vendor comparison.pdf", url: "/u/vendor.pdf", kind: "file" }],
        })}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onLink={vi.fn()}
      />,
    );
    expect(fileHtml).toContain("Vendor comparison.pdf");
    expect(fileHtml).not.toContain("thread-update-result-25");
  });

  it("renders folded 3+ finished rows collapsed with count and face stack", () => {
    const foldHtml = renderToStaticMarkup(
      <ThreadUpdateFold
        id="100"
        msgs={[
          makeRollupMsg(100),
          makeRollupMsg(101, {
            rollup: { room: 43, task: 13, key: "Pick vendor", title: "Pick vendor", trigger: "done" },
          }),
          makeRollupMsg(102, {
            rollup: { room: 44, task: 14, key: "Test prices", title: "Test prices", trigger: "done" },
          }),
        ]}
        agents={agents}
        rooms={rooms}
        issues={[]}
        onOpenThread={vi.fn()}
      />,
    );
    expect(foldHtml).toContain("3 finished");
    expect(foldHtml).toContain('aria-expanded="false"');
    expect(resolveThreadUpdate({ message: makeRollupMsg(100), agents, rooms, issues: [] }).lead).toBe("Theo finished");
  });

  it("routes uploaded files and artifacts to the in-app File screen while keeping external and opensecond links on onLink", () => {
    const onLink = vi.fn();
    renderToStaticMarkup(
      <ThreadUpdateRow
        message={makeRollupMsg(26, {
          files: [{ name: "Vendor comparison.pdf", url: "/u/vendor.pdf", kind: "file" }],
          refs: [
            {
              kind: "thread",
              label: "Fix saved cards at checkout",
              task: 12,
              title: "Fix saved cards at checkout",
              room: 42,
              trigger: "done",
            },
            { kind: "pr", label: "PR #99", url: "https://example.com/pr/99" },
            { kind: "task", label: "Task link", url: "opensecond://task/12" },
          ],
        })}
        agents={agents}
        rooms={rooms}
        issues={[
          makeIssue({
            id: 12,
            threadRoom: 42,
            status: "done",
            artifacts: [
              { id: 1, kind: "video", name: "Demo.mp4", url: "/api/artifacts/1", at: "2026-12-26T12:58:00Z" },
              { id: 2, kind: "image", name: "Shot.png", url: "/api/artifacts/2", at: "2026-12-26T12:58:00Z" },
            ],
          }),
        ]}
        onLink={onLink}
      />,
    );

    state.pressables.get("thread-update-att-26-0")?.();
    expect(state.navigate).toHaveBeenCalledWith("File", { path: "/u/vendor.pdf", name: "Vendor comparison.pdf", kind: "file" });
    expect(onLink).not.toHaveBeenCalled();

    state.pressables.get("thread-update-att-26-1")?.();
    expect(onLink).toHaveBeenCalledWith("https://example.com/pr/99");

    state.pressables.get("thread-update-att-26-2")?.();
    expect(onLink).toHaveBeenCalledWith("opensecond://task/12");
    expect(state.navigate).toHaveBeenCalledTimes(1);

    state.pressables.get("thread-update-att-26-3")?.();
    expect(state.navigate).toHaveBeenCalledWith("File", { path: "/api/artifacts/1", name: "Demo.mp4", kind: "video" });

    state.pressables.get("thread-update-att-26-4")?.();
    expect(state.navigate).toHaveBeenCalledWith("File", { path: "/api/artifacts/2", name: "Shot.png", kind: "image" });
  });

  it("never falls through resolved or answered decisionBlocks to a live waiting issue and demotes superseded asks", () => {
    const waitingIssue = makeIssue();
    const askMsg = (id: number, overrides: Partial<ChatMsg> = {}) =>
      makeRollupMsg(id, {
        text: 'Thread "Pick a search vendor" needs your decision: Which search vendor should we use?',
        rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
        refs: [{ kind: "thread", label: "Pick a search vendor", task: 13, title: "Pick a search vendor", room: 43, trigger: "ask" }],
        ...overrides,
      });

    const resolvedHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={askMsg(30, {
          blocks: [{ kind: "decision", payload: { question: "Which vendor?", state: "resolved" } }],
        })}
        agents={agents}
        rooms={rooms}
        issues={[waitingIssue]}
        onLink={vi.fn()}
      />,
    );
    expect(resolvedHtml).toContain('data-testid="thread-update-row-30"');
    expect(resolvedHtml).not.toContain("thread-update-card-30");
    expect(resolvedHtml).not.toContain("thread-update-option-30");

    const answeredWithoutChoiceHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={askMsg(31, {
          blocks: [{ kind: "decision", payload: { question: "Which vendor?", state: "answered" } }],
        })}
        agents={agents}
        rooms={rooms}
        issues={[waitingIssue]}
        onLink={vi.fn()}
      />,
    );
    expect(answeredWithoutChoiceHtml).toContain('data-testid="thread-update-row-31"');
    expect(answeredWithoutChoiceHtml).not.toContain("thread-update-card-31");

    const supersededHtml = renderToStaticMarkup(
      <ThreadUpdateRow
        message={askMsg(32)}
        agents={agents}
        rooms={rooms}
        issues={[waitingIssue]}
        isLatestAskForThread={false}
        onLink={vi.fn()}
      />,
    );
    expect(supersededHtml).toContain('data-testid="thread-update-row-32"');
    expect(supersededHtml).not.toContain("thread-update-card-32");

    const latestHtml = renderToStaticMarkup(
      <ThreadUpdateRow message={askMsg(33)} agents={agents} rooms={rooms} issues={[waitingIssue]} isLatestAskForThread onLink={vi.fn()} />,
    );
    expect(latestHtml).toContain('data-testid="thread-update-card-33"');
    expect(latestHtml).toContain("thread-update-option-33-0");
  });
});
