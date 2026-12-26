import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, ChatMsg, Issue, RoomRow } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const harness = vi.hoisted(() => ({
  slots: [] as unknown[],
  cursor: 0,
  pressables: new Map<string, () => void>(),
  resetSlots() {
    this.slots.length = 0;
    this.cursor = 0;
  },
}));

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => {
      const idx = harness.cursor;
      harness.cursor += 1;
      if (!(idx in harness.slots)) {
        harness.slots[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      }
      const setState = (action: T | ((prev: T) => T)) => {
        const prev = harness.slots[idx] as T;
        harness.slots[idx] = typeof action === "function" ? (action as (p: T) => T)(prev) : action;
      };
      return [harness.slots[idx] as T, setState] as const;
    },
  };
});

vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ navigate: vi.fn() }) }));
vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(() => Promise.resolve()),
  ImpactFeedbackStyle: { Light: "Light" },
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "dark" as const,
    chatStyle: "bubbles" as const,
    borderWidth: 1,
    colors: {
      background: "#0D0D0D",
      surface: "#141414",
      surfaceL2: "#191919",
      surfaceL3: "#212121",
      surfaceRaised: "#212121",
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
      danger: "#F47F6E",
      border: "#2A2A2A",
      bubbleTheirs: "#141414",
      bubbleTheirsEdge: "#2A2A2A",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    warm: { sun: "#FFB84D", sunInk: "#1B1712", userBubble: "#EEE8DD" },
  }),
}));
vi.mock("react-native", () => ({
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({
    children,
    testID,
    onPress,
    disabled,
    accessibilityState,
  }: {
    children?: ReactNode;
    testID?: string;
    onPress?: () => void;
    disabled?: boolean;
    accessibilityState?: { expanded?: boolean };
  }) => {
    if (testID && onPress) harness.pressables.set(testID, onPress);
    return (
      <button type="button" data-testid={testID} disabled={disabled} aria-expanded={accessibilityState?.expanded}>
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
  Markdown: ({ text }: { text: string }) => <div>{text}</div>,
  TeammateAvatar: ({ name }: { name: string }) => <span>{name}</span>,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));

const { ThreadUpdateFold, ThreadUpdateRow } = await import("./ThreadUpdateRow");

const agents: AgentRow[] = [
  { id: "theo", name: "Theo", enabled: true, principal: "owner", dmRoomId: 2 },
  { id: "elena", name: "Elena", enabled: true, principal: "owner", dmRoomId: 3 },
];

const rooms: RoomRow[] = [
  { id: 42, name: "Search", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "elena" },
  { id: 43, name: "Cache", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "theo" },
];

const issues: Issue[] = [
  {
    id: 12,
    key: "K-12",
    title: "Search",
    owner: "owner",
    priority: 2,
    status: "waiting",
    today: false,
    updated: "2026-12-26T12:58:00Z",
    threadRoom: 42,
    assigneeAgentId: "elena",
    decision: { question: "Pick search?", options: ["Typesense", "Algolia"], recommend: 0 },
  },
  {
    id: 13,
    key: "K-13",
    title: "Cache",
    owner: "owner",
    priority: 2,
    status: "waiting",
    today: false,
    updated: "2026-12-26T12:59:00Z",
    threadRoom: 43,
    assigneeAgentId: "theo",
    decision: { question: "Pick cache?", options: ["Redis", "Memory"], recommend: 0 },
  },
];

const askMsg = (id: number, task: number, room: number, title: string): ChatMsg => ({
  id,
  mine: false,
  event: true,
  time: "12:58",
  at: "2026-12-26T12:58:00Z",
  text: `Thread "${title}" needs your decision`,
  rollup: { room, task, key: title, title, trigger: "ask" },
  refs: [{ kind: "thread", label: title, task, title, room, trigger: "ask" }],
});

const doneMsg = (id: number, room: number, title: string): ChatMsg => ({
  id,
  mine: false,
  event: true,
  time: "12:58",
  at: "2026-12-26T12:58:00Z",
  text: `Thread "${title}" finished: Done`,
  rollup: { room, task: id, key: title, title, trigger: "done" },
});

function renderCell(element: ReactElement): string {
  harness.cursor = 0;
  harness.pressables.clear();
  return renderToStaticMarkup(element);
}

async function flushAsync() {
  for (let i = 0; i < 6; i += 1) await Promise.resolve();
}

describe("mobile ThreadUpdate FlashList cell recycling", () => {
  beforeEach(() => {
    harness.resetSlots();
    harness.pressables.clear();
  });

  it("isolates optimisticChoice, submitting, and sendError by message.id and ignores stale rejections", async () => {
    let rejectFirst!: (err: Error) => void;
    let resolveSecond!: () => void;
    const onPickDecision = vi.fn((block: { taskId?: number | null }) => {
      if (block.taskId === 12) {
        return new Promise<void>((_, reject) => {
          rejectFirst = reject;
        });
      }
      return new Promise<void>((resolve) => {
        resolveSecond = resolve;
      });
    });

    const msg1 = askMsg(11, 12, 42, "Search");
    const msg2 = askMsg(12, 13, 43, "Cache");

    const initial1 = renderCell(
      <ThreadUpdateRow message={msg1} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickDecision} />,
    );
    expect(initial1).toContain('data-testid="thread-update-card-11"');

    harness.pressables.get("thread-update-option-11-0")?.();
    await flushAsync();
    const pending1 = renderCell(
      <ThreadUpdateRow message={msg1} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickDecision} />,
    );
    expect(pending1).toContain("You chose ");
    expect(pending1).toContain("Typesense");

    // Recycle the same cell instance to message 12 while message 11 is still submitting.
    const recycled2 = renderCell(
      <ThreadUpdateRow message={msg2} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickDecision} />,
    );
    expect(recycled2).toContain('data-testid="thread-update-card-12"');
    expect(recycled2).not.toContain("You chose");
    expect(recycled2).not.toContain('disabled=""');
    expect(recycled2).not.toContain("Could not send. Try again");

    // Reject message 11 after recycling: must not corrupt message 12.
    rejectFirst(new Error("offline"));
    await flushAsync();
    const afterStaleReject = renderCell(
      <ThreadUpdateRow message={msg2} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickDecision} />,
    );
    expect(afterStaleReject).toContain('data-testid="thread-update-card-12"');
    expect(afterStaleReject).not.toContain("Could not send. Try again");

    // Also guard active message 12 submission against a late rejection from message 11.
    const onPickAgain = vi.fn((block: { taskId?: number | null }) => {
      if (block.taskId === 12) {
        return new Promise<void>((_, reject) => {
          rejectFirst = reject;
        });
      }
      return new Promise<void>((resolve) => {
        resolveSecond = resolve;
      });
    });
    harness.resetSlots();
    renderCell(
      <ThreadUpdateRow message={msg1} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickAgain} />,
    );
    harness.pressables.get("thread-update-option-11-0")?.();
    await flushAsync();
    renderCell(
      <ThreadUpdateRow message={msg2} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickAgain} />,
    );
    harness.pressables.get("thread-update-option-12-0")?.();
    await flushAsync();
    rejectFirst(new Error("stale failure"));
    await flushAsync();
    const active2 = renderCell(
      <ThreadUpdateRow message={msg2} agents={agents} rooms={rooms} issues={issues} onLink={vi.fn()} onPickDecision={onPickAgain} />,
    );
    expect(active2).toContain("You chose ");
    expect(active2).toContain("Redis");
    expect(active2).not.toContain("Could not send. Try again");
    resolveSecond();
    await flushAsync();
  });

  it("isolates ThreadUpdateFold expanded state by fold id across cell recycling", () => {
    const msgsA = [doneMsg(100, 42, "One"), doneMsg(101, 42, "Two"), doneMsg(102, 42, "Three")];
    const msgsB = [doneMsg(200, 43, "Four"), doneMsg(201, 43, "Five"), doneMsg(202, 43, "Six")];

    const collapsedA = renderCell(<ThreadUpdateFold id="100" msgs={msgsA} agents={agents} rooms={rooms} issues={[]} />);
    expect(collapsedA).toContain('aria-expanded="false"');

    harness.pressables.get("thread-update-fold-toggle-100")?.();
    const expandedA = renderCell(<ThreadUpdateFold id="100" msgs={msgsA} agents={agents} rooms={rooms} issues={[]} />);
    expect(expandedA).toContain('aria-expanded="true"');
    expect(expandedA).toContain('data-testid="thread-update-fold-list-100"');

    // Recycle the same cell instance to fold "200".
    const recycledB = renderCell(<ThreadUpdateFold id="200" msgs={msgsB} agents={agents} rooms={rooms} issues={[]} />);
    expect(recycledB).toContain('aria-expanded="false"');
    expect(recycledB).not.toContain('data-testid="thread-update-fold-list-200"');
  });
});
