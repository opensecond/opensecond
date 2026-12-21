import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { ASSISTANT, OWNER, taskKey, type OpenSecondState, type Issue } from "@/api";
import { IslandRestoreRing, RoomIsland } from "@/features/chat/RoomIsland";
import type { RoomThread } from "@/features/chat/roomThreads";
import { liveWork } from "@/features/liveWork/liveWork";
import { LiveWorkRing } from "@/features/liveWork/LiveRing";
import { PersonalTaskRow } from "./PersonalTaskRow";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

type Props = {
  children?: ReactNode | ((state: { pressed: boolean }) => ReactNode);
  testID?: string;
  accessibilityLabel?: string;
  style?: unknown;
};

vi.mock("react-native", () => ({
  StyleSheet: { create: <T extends Record<string, unknown>>(styles: T) => styles, hairlineWidth: 1, absoluteFill: {} },
  LayoutAnimation: { configureNext: () => undefined, Presets: { easeInEaseOut: {} } },
  Alert: { alert: vi.fn() },
  View: ({ children, testID, accessibilityLabel, style }: Props) => (
    <div data-testid={testID} aria-label={accessibilityLabel} data-style={JSON.stringify(style ?? null)}>
      {children as ReactNode}
    </div>
  ),
  Pressable: ({ children, testID, accessibilityLabel }: Props) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {typeof children === "function" ? children({ pressed: false }) : children}
    </button>
  ),
  ScrollView: ({ children }: Props) => <div>{children as ReactNode}</div>,
  Animated: {
    Value: class {},
    loop: () => ({ start: () => undefined, stop: () => undefined }),
    sequence: () => ({}),
    timing: () => ({}),
    View: ({ accessibilityLabel }: Props) => <span data-dot="live" aria-label={accessibilityLabel} />,
  },
  AccessibilityInfo: { isReduceMotionEnabled: async () => true },
}));

vi.mock("react-native-svg", () => {
  const pass = (props: Record<string, unknown>) =>
    Object.fromEntries(Object.entries(props).filter(([k]) => k.startsWith("data-") || k === "stroke" || k === "strokeDashoffset"));
  return {
    default: ({ children, testID, ...rest }: { children?: ReactNode; testID?: string } & Record<string, unknown>) => (
      <svg data-testid={testID} {...pass(rest)}>
        {children}
      </svg>
    ),
    Circle: ({ testID, ...rest }: { testID?: string } & Record<string, unknown>) => <circle data-testid={testID} {...pass(rest)} />,
    Path: ({ testID }: { testID?: string }) => <path data-testid={testID} />,
  };
});

vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: {
      background: "#000000",
      surface: "#111111",
      surfaceRaised: "#222222",
      border: "#333333",
      borderDefault: "#333333",
      text: "#FFFFFF",
      textSecondary: "#AAAAAA",
      textTertiary: "#777777",
      accent: "#6E6CF0",
      focal: "#6E6CF0",
      statusSuccess: "#7FD3A3",
      statusWarning: "#F5C46B",
      track: "#222222",
      surfaceL1: "#111111",
      surfaceL2: "#191919",
      shadow: "#000000",
      controlFill: "#222222",
      controlActive: "#292929",
      controlEdge: "#353535",
      borderLight: "#222222",
      borderHeavy: "#3C3C3C",
      statusWarningBg: "#3A2A10",
      statusWarningText: "#F5C46B",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
  }),
}));

vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Sheet: ({ children, visible }: { children?: ReactNode; visible: boolean }) => (visible ? <section>{children}</section> : null),
}));

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return { id, key: taskKey(id), title: `Task ${id}`, owner: OWNER, status: "todo", priority: 2, today: false, updated: "", ...fields };
}

const noop = () => undefined;

describe("a personal task row", () => {
  it("shows the checkbox, title, project, a warm pill when due today, the effort, and no owner badge", () => {
    const html = renderToStaticMarkup(
      <PersonalTaskRow
        task={issue(4, { title: "Renew passport", deadline: "2026-12-09", size: "M" })}
        project={{ name: "Home", color: "#30D158" }}
        onOpen={noop}
        onToggle={noop}
        onMenu={noop}
        now={new Date(2026, 11, 9, 9)}
      />,
    );
    expect(html).toContain('data-icon="ellipse-outline"');
    expect(html).toContain("Renew passport");
    expect(html).toContain("Home");
    expect(html).toContain('aria-label="Due Today"');
    expect(html).toContain("#3A2A10");
    expect(html).toContain('aria-label="Effort M"');
    expect(html).toContain('aria-label="More for Renew passport"');
    expect(html).not.toContain(">You<");
  });

  it("keeps a future day's pill quiet and a done task ticked", () => {
    const later = renderToStaticMarkup(
      <PersonalTaskRow
        task={issue(5, { deadline: "2026-12-12" })}
        onOpen={noop}
        onToggle={noop}
        onMenu={noop}
        now={new Date(2026, 11, 9, 9)}
      />,
    );
    expect(later).not.toContain("#3A2A10");
    const done = renderToStaticMarkup(<PersonalTaskRow task={issue(6, { status: "done" })} onOpen={noop} onToggle={noop} onMenu={noop} />);
    expect(done).toContain('data-icon="checkmark-circle"');
    expect(done).toContain('aria-label="Reopen Task 6"');
  });
});

describe("the header's live ring", () => {
  it("draws nothing when nothing runs", () => {
    expect(renderToStaticMarkup(<LiveWorkRing items={[]} onPress={noop} />)).toBe("");
  });

  it("breathes and counts the running work, its words only read out", () => {
    const state = {
      rooms: [{ id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true }],
      issues: [
        issue(1, { owner: ASSISTANT, status: "working", live: { state: "running", alarm: false } }),
        issue(2, { owner: ASSISTANT, status: "working", section: "running" }),
      ],
    } as OpenSecondState;
    const html = renderToStaticMarkup(<LiveWorkRing items={liveWork(state)} onPress={noop} />);
    expect(html).toContain('data-testid="live-work-ring"');
    expect(html).toContain('data-dot="live"');
    expect(html).toContain('aria-label="2 working. Shows what is running"');
    expect(html).not.toContain(">2 working");
  });
});

describe("the room's Dynamic Island", () => {
  const thread = (task: number, fields: Partial<RoomThread> = {}): RoomThread => ({
    id: `task:${task}`,
    task,
    session: null,
    policy: "guarded",
    place: null,
    key: taskKey(task),
    title: `Thread ${task}`,
    status: "working",
    running: false,
    waiting: false,
    finished: false,
    step: null,
    planDone: null,
    planTotal: null,
    threadRoom: null,
    lastAt: null,
    ...fields,
  });
  const threads = [
    thread(9, { title: "Draft the launch post", running: true, planDone: 2, planTotal: 5, step: "Write the intro" }),
    thread(10, { title: "Pick a hero image", status: "waiting", waiting: true, planDone: 1, planTotal: 3 }),
  ];

  it("draws nothing for a room with no threads", () => {
    expect(renderToStaticMarkup(<RoomIsland threads={[]} roomName="Launch" onOpen={noop} onHide={noop} onStop={noop} />)).toBe("");
  });

  it("shows a compact pill: the lead thread, its n/m and +N", () => {
    const html = renderToStaticMarkup(<RoomIsland threads={threads} roomName="Launch" onOpen={noop} onHide={noop} onStop={noop} />).replace(
      /<!-- -->/g,
      "",
    );
    expect(html).toContain('data-testid="room-island-pill"');
    expect(html).toContain("Draft the launch post");
    expect(html).toContain("2/5");
    expect(html).toContain("+1");
    expect(html).not.toContain("Pick a hero image");
    // A small × on the pill hides the island out of the chat.
    expect(html).toContain('data-testid="room-island-pill-hide"');
  });

  it("opens into a card listing every thread with its step", () => {
    const html = renderToStaticMarkup(
      <RoomIsland threads={threads} roomName="Launch" onOpen={noop} onHide={noop} onStop={noop} initiallyOpen />,
    ).replace(/<!-- -->/g, "");
    expect(html).toContain('data-testid="room-island-backdrop"');
    expect(html).toContain('data-testid="room-island-card"');
    expect(html).toContain('data-testid="room-island-divider"');
    expect(html).toContain('data-testid="room-island-collapse"');
    expect(html).toContain('data-testid="room-thread-badge"');
    expect(html).toContain('data-icon="git-branch-outline"');
    expect(html).toContain("Active in Launch");
    expect(html).toContain("Write the intro · 2/5");
    expect(html).toContain("Waiting for your reply · 1/3");
    expect(html).not.toContain('data-testid="room-island-pill"');
    // Each live row has its own control: Stop while it runs, Reply while it waits on you; the header can hide it all.
    expect(html).toContain('data-testid="room-thread-stop-9"');
    expect(html).toContain('data-testid="room-thread-review-10"');
    expect(html).toContain(">Reply<");
    expect(html).toContain('data-testid="room-island-hide"');
    expect(html).toContain(">Hide<");
    expect(html).not.toContain("Not started");
  });

  it("shows a just-finished thread with its check and no control", () => {
    const done = thread(11, { title: "Tidy the press kit", status: "working", finished: true, planDone: 4, planTotal: 4 });
    const html = renderToStaticMarkup(
      <RoomIsland threads={[threads[0]!, done]} roomName="Launch" onOpen={noop} onHide={noop} onStop={noop} initiallyOpen />,
    ).replace(/<!-- -->/g, "");
    expect(html).toContain("Ready for review · 4/4");
    expect(html).not.toContain('data-testid="room-thread-stop-11"');
    expect(html).not.toContain('data-testid="room-thread-review-11"');
  });

  it("waits in the header as a ring while hidden, only when something is still live", () => {
    expect(renderToStaticMarkup(<IslandRestoreRing threads={[thread(12, { finished: true })]} onPress={noop} />)).toBe("");
    const html = renderToStaticMarkup(<IslandRestoreRing threads={threads} onPress={noop} />).replace(/<!-- -->/g, "");
    expect(html).toContain('data-testid="room-island-restore"');
    expect(html).toContain(">2<");
  });
});
