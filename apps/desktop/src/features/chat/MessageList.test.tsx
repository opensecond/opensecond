import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ToastProvider, ThemeProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import type { ChatMsg, Live } from "@/api/types.ts";
import { MessageList } from "./MessageList.tsx";
import type { AttributedLive } from "./agent/workingGroup.ts";

// jsdom has no layout: the scroller gets a fake geometry, and frames and resize callbacks run only when a test says so.
let frames = new Map<number, FrameRequestCallback>();
let nextFrame = 1;
let resizeCallbacks: ResizeObserverCallback[] = [];

function flushFrames() {
  const pending = [...frames.values()];
  frames = new Map();
  act(() => pending.forEach((cb) => cb(performance.now())));
}

function fireResize() {
  act(() => resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)));
}

beforeEach(() => {
  frames = new Map();
  resizeCallbacks = [];
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    const id = nextFrame++;
    frames.set(id, cb);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(cb: ResizeObserverCallback) {
        resizeCallbacks.push(cb);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const baseMessages: ChatMsg[] = [
  { id: 1, mine: true, time: "09:00", at: "2026-12-09T09:00:00Z", text: "Summarise the release notes" },
  { id: 2, mine: false, time: "09:01", at: "2026-12-09T09:01:00Z", text: "Here is the summary." },
];

function live(text: string): Live {
  return { turn: 7, doing: "Writing…", text };
}

function list(props: {
  roomId?: number;
  unreadCount?: number;
  isDirectDm?: boolean;
  messages?: ChatMsg[];
  liveTurn?: Live | null;
  liveTurns?: AttributedLive[];
}) {
  return (
    <ThemeProvider initialReducedMotion>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageList
            roomId={props.roomId ?? 1}
            roomName="OpenSecond"
            unreadCount={props.unreadCount}
            authorLabel="Ember"
            isDirectDm={props.isDirectDm}
            messages={props.messages ?? baseMessages}
            pinnedIds={new Set()}
            liveTurn={props.liveTurn === undefined ? live("Thinking") : props.liveTurn}
            liveTurns={props.liveTurns}
            failedSends={[]}
            hasEarlier={false}
            loadingEarlier={false}
            jumpRequest={null}
            onClearJumpRequest={vi.fn()}
            onLoadEarlier={vi.fn().mockResolvedValue(undefined)}
            onReply={vi.fn()}
            onJumpToMessage={vi.fn()}
            onPinToggle={vi.fn().mockResolvedValue(undefined)}
            onRetryFailed={vi.fn()}
            onDismissFailed={vi.fn()}
            onOpenReport={vi.fn()}
            onOpenTrace={vi.fn()}
            onNavigate={vi.fn()}
            onOpenExternal={vi.fn()}
            onConnectHut={vi.fn()}
            isMac
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>
  );
}

let store = createWorkspaceStore({ demoMode: null });

it("offers the Gmail guide on an assistant sign-in warning without treating ordinary mail as an error", () => {
  const { stream } = setup();
  stream("Gmail is connected.");
  expect(screen.queryByRole("button", { name: "Gmail setup guide" })).toBeNull();
  stream("Gmail appears to still need sign-in. OpenSecond has an active **Sign in to gmail:main-2 again** task.");
  fireEvent.click(screen.getByRole("button", { name: "Gmail setup guide" }));
  expect(screen.getByTestId("gmail-setup-guide")).toHaveTextContent("Enable the Gmail API");
  fireEvent.click(screen.getByRole("button", { name: "Skip to verification" }));
  expect(screen.getByTestId("gmail-setup-guide")).toHaveTextContent("Verify the connection");
});

/** Renders the list over a 500 px viewport and lets the first frame pin it to the bottom. */
function setup() {
  store = createWorkspaceStore({ demoMode: null });
  const view = render(list({}));
  const el = screen.getByTestId("chat-message-list");
  const geo = { scrollHeight: 2000, clientHeight: 500, scrollTop: 0 };
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => geo.scrollHeight });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => geo.clientHeight });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => geo.scrollTop,
    set: (v: number) => {
      geo.scrollTop = Math.max(0, Math.min(v, geo.scrollHeight - geo.clientHeight));
    },
  });
  const bottom = () => geo.scrollHeight - geo.clientHeight;
  /** The user moves the scroller (scrollbar, keys, touch, or the wheel's own scroll). */
  const userScrollTo = (top: number) => {
    geo.scrollTop = top;
    fireEvent.scroll(el);
  };
  /** A new complete message lands and the content grows. */
  let seq = 100;
  const landed: ChatMsg[] = [...baseMessages];
  const stream = (text: string, grow = 400) => {
    seq += 1;
    geo.scrollHeight += grow;
    landed.push({ id: seq, mine: false, text, at: "2026-12-23T12:00:00Z", time: "12:00" });
    view.rerender(
      list({
        messages: [...landed],
        liveTurn: null,
      }),
    );
  };
  flushFrames();
  // The snap's own scroll event must not read as the user.
  fireEvent.scroll(el);
  return { view, el, geo, bottom, userScrollTo, stream };
}

const latestButton = () => screen.queryByRole("button", { name: /Latest/ });

describe("MessageList stick-to-bottom", () => {
  it("starts pinned and follows a streaming reply", () => {
    const { geo, bottom, stream } = setup();
    expect(geo.scrollTop).toBe(1500);
    expect(latestButton()).not.toBeInTheDocument();

    stream("Thinking about the notes");
    flushFrames();
    expect(geo.scrollTop).toBe(bottom());
    geo.scrollHeight += 120;
    fireResize();
    expect(geo.scrollTop).toBe(bottom());
  });

  it("a -4 px trackpad delta unpins at once and streaming never snaps back", () => {
    const { el, geo, userScrollTo, stream } = setup();
    // A frame is already queued from the stream when the trackpad starts moving up.
    stream("Thinking about the first section");
    fireEvent.wheel(el, { deltaY: -4 });
    flushFrames();
    expect(geo.scrollTop).toBe(1500);
    expect(latestButton()).toBeInTheDocument();

    userScrollTo(1496);
    stream("Thinking about the second section");
    flushFrames();
    geo.scrollHeight += 300;
    fireResize();
    expect(geo.scrollTop).toBe(1496);

    // Smooth deltas keep landing while the reply grows: none of them is pulled back.
    for (let top = 1492; top >= 1460; top -= 4) {
      fireEvent.wheel(el, { deltaY: -4 });
      userScrollTo(top);
      stream(`Thinking ${top}`, 40);
      flushFrames();
      fireResize();
      expect(geo.scrollTop).toBe(top);
    }
    expect(latestButton()).toBeInTheDocument();
  });

  it("an upward scroll without a wheel (scrollbar, keys, touch) unpins even next to the bottom", () => {
    const { geo, userScrollTo, stream } = setup();
    userScrollTo(1490);
    expect(latestButton()).toBeInTheDocument();
    stream("Thinking further");
    flushFrames();
    fireResize();
    expect(geo.scrollTop).toBe(1490);
  });

  it("content shrinking under a pinned list is not read as the user scrolling up", () => {
    const { geo, bottom, userScrollTo, stream } = setup();
    geo.scrollHeight = 1800;
    userScrollTo(Math.min(geo.scrollTop, bottom()));
    expect(latestButton()).not.toBeInTheDocument();
    stream("Thinking again");
    flushFrames();
    expect(geo.scrollTop).toBe(bottom());
  });

  it("an upward wheel over a list with nothing above does not unpin", () => {
    const { el, geo } = setup();
    geo.scrollHeight = 400;
    geo.scrollTop = 0;
    fireEvent.wheel(el, { deltaY: -4 });
    expect(latestButton()).not.toBeInTheDocument();
  });

  it("re-pins only once the user comes back within 28 px of the bottom", () => {
    const { el, geo, bottom, userScrollTo, stream } = setup();
    fireEvent.wheel(el, { deltaY: -4 });
    userScrollTo(1200);
    stream("More thinking");
    flushFrames();
    expect(geo.scrollTop).toBe(1200);

    // 40 px short of the bottom is still reading.
    userScrollTo(bottom() - 40);
    expect(latestButton()).toBeInTheDocument();
    stream("Even more thinking");
    flushFrames();
    expect(geo.scrollTop).toBe(1860);

    userScrollTo(bottom() - 20);
    expect(latestButton()).not.toBeInTheDocument();
    stream("Following again");
    flushFrames();
    expect(geo.scrollTop).toBe(bottom());
    geo.scrollHeight += 200;
    fireResize();
    expect(geo.scrollTop).toBe(bottom());
  });

  it("the Latest button re-pins and the list follows the stream again", () => {
    const { el, geo, bottom, userScrollTo, stream } = setup();
    fireEvent.wheel(el, { deltaY: -12 });
    userScrollTo(900);
    fireEvent.click(latestButton()!);
    expect(geo.scrollTop).toBe(bottom());
    expect(latestButton()).not.toBeInTheDocument();

    stream("After the jump");
    flushFrames();
    expect(geo.scrollTop).toBe(bottom());
  });

  it("switching rooms re-pins to the new room's bottom", () => {
    const { view, el, geo, bottom, userScrollTo } = setup();
    fireEvent.wheel(el, { deltaY: -4 });
    userScrollTo(600);
    expect(latestButton()).toBeInTheDocument();

    geo.scrollHeight = 3000;
    view.rerender(
      list({
        roomId: 2,
        liveTurn: null,
        messages: [{ id: 50, mine: false, time: "10:00", at: "2026-12-09T10:00:00Z", text: "Another room" }],
      }),
    );
    expect(geo.scrollTop).toBe(bottom());
    expect(latestButton()).not.toBeInTheDocument();
    flushFrames();
    expect(geo.scrollTop).toBe(bottom());
  });

  it("the user's own new message re-pins; someone else's does not", () => {
    const { view, el, geo, bottom, userScrollTo } = setup();
    fireEvent.wheel(el, { deltaY: -4 });
    userScrollTo(700);

    const reply: ChatMsg = { id: 3, mine: false, time: "09:02", at: "2026-12-09T09:02:00Z", text: "A note arrives" };
    geo.scrollHeight += 200;
    view.rerender(list({ messages: [...baseMessages, reply], liveTurn: null }));
    flushFrames();
    expect(geo.scrollTop).toBe(700);
    expect(latestButton()).toBeInTheDocument();

    const mine: ChatMsg = { id: 4, mine: true, time: "09:03", at: "2026-12-09T09:03:00Z", text: "Thanks, now the risks" };
    geo.scrollHeight += 200;
    view.rerender(list({ messages: [...baseMessages, reply, mine], liveTurn: null }));
    expect(geo.scrollTop).toBe(bottom());
    expect(latestButton()).not.toBeInTheDocument();
  });

  it("restores saved scroll offset when returning to a previously scrolled-up room", () => {
    const { view, el, geo, bottom, userScrollTo } = setup();
    fireEvent.wheel(el, { deltaY: -4 });
    userScrollTo(600);
    expect(latestButton()).toBeInTheDocument();

    geo.scrollHeight = 3000;
    view.rerender(
      list({
        roomId: 2,
        liveTurn: null,
        messages: [{ id: 50, mine: false, time: "10:00", at: "2026-12-09T10:00:00Z", text: "Another room" }],
      }),
    );
    expect(geo.scrollTop).toBe(bottom());
    expect(latestButton()).not.toBeInTheDocument();

    geo.scrollHeight = 2000;
    view.rerender(
      list({
        roomId: 1,
        liveTurn: null,
        messages: [...baseMessages, { id: 9, mine: true, time: "09:05", at: "2026-12-09T09:05:00Z", text: "Tail mine" }],
      }),
    );
    flushFrames();
    expect(geo.scrollTop).toBe(600);
    expect(latestButton()).toBeInTheDocument();
  });

  it("shows unread messages divider on room entry and clears on sending or switching away", () => {
    const { view } = setup();
    const room2Messages: ChatMsg[] = [
      { id: 10, mine: true, time: "10:00", at: "2026-12-09T10:00:00Z", text: "Morning" },
      { id: 11, mine: false, time: "10:01", at: "2026-12-09T10:01:00Z", text: "First unread" },
      { id: 12, mine: false, time: "10:02", at: "2026-12-09T10:02:00Z", text: "Second unread" },
    ];
    view.rerender(list({ roomId: 2, unreadCount: 2, messages: room2Messages, liveTurn: null }));
    const divider = screen.getByTestId("unread-messages-divider");
    expect(divider).toHaveTextContent("2 unread messages");
    const msg11 = screen.getByTestId("chat-message-11");
    expect(divider.compareDocumentPosition(msg11) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // Sending a message clears the divider.
    view.rerender(
      list({
        roomId: 2,
        unreadCount: 0,
        messages: [...room2Messages, { id: 13, mine: true, time: "10:03", at: "2026-12-09T10:03:00Z", text: "Got it" }],
        liveTurn: null,
      }),
    );
    expect(screen.queryByTestId("unread-messages-divider")).not.toBeInTheDocument();

    // Single unread uses singular label and clears when switching away and back.
    view.rerender(list({ roomId: 3, unreadCount: 1, messages: room2Messages, liveTurn: null }));
    expect(screen.getByTestId("unread-messages-divider")).toHaveTextContent("1 unread message");
    view.rerender(list({ roomId: 1, unreadCount: 0, messages: baseMessages, liveTurn: null }));
    view.rerender(list({ roomId: 3, unreadCount: 0, messages: room2Messages, liveTurn: null }));
    expect(screen.queryByTestId("unread-messages-divider")).not.toBeInTheDocument();
  });
});

const assistant = { id: "main", name: "Your assistant" };
const analyst = { id: "analyst", name: "Research Analyst" };
const releaseOps = { id: "release-ops", name: "Release Ops" };
const designer = { id: "designer", name: "Design Lead" };
const writer = { id: "writer", name: "Writer" };

describe("MessageList W12.6 Hair Bot waiting row", () => {
  beforeEach(async () => {
    await enableAgentsPluginForTest();
  });

  afterEach(() => {
    resetDesktopKernelForTests();
  });

  it("shows one Hair Bot without legacy shimmer pill or noise", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(list({ liveTurn: null, liveTurns: [{ live: { turn: 3, doing: null, text: "" }, agent: assistant }] }));
    const group = screen.getByTestId("working-group");
    expect(group).toHaveAttribute("data-count", "1");
    expect(group.className).toContain("self-start");
    expect(screen.getByTestId("waiting-char-trigger")).toBeInTheDocument();
    expect(screen.queryByTestId("waiting-shimmer-pill")).not.toBeInTheDocument();
    expect(screen.getByTestId("waiting-bot-main")).toHaveAttribute("data-phase", "thinking");
    expect(screen.getByTestId("waiting-bot-main").querySelector("svg")).toHaveAttribute("viewBox", "-52 -61 104 104");
    expect(screen.queryByTestId("working-group-steps")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-label")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-drawer")).not.toBeInTheDocument();
  });

  it("groups two Agents and opens the Liquid Glass Thinking sheet showing ONLY plain thinkingSteps", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(
      list({
        liveTurn: null,
        liveTurns: [
          {
            live: {
              turn: 4,
              doing: "reading fact_set.json",
              text: "",
              thinking: "Comparing launch notes with fact_set.json",
              steps: [
                { id: "s1", kind: "tool", label: "Read launch-plan.md", status: "done" },
                { id: "s2", kind: "tool", label: "Read pricing.md", status: "running" },
              ],
              thinkingSteps: [
                { id: "ts1", label: "Reviewed launch plan", state: "done" },
                { id: "ts2", label: "Comparing options", state: "doing" },
              ],
            },
            agent: analyst,
          },
          {
            live: {
              turn: 5,
              doing: "Verifying build",
              text: "",
              steps: [{ id: "s3", kind: "tool", label: "Run checks", status: "running" }],
              thinkingSteps: [{ id: "ts3", label: "Checking launch checklist", state: "todo" }],
            },
            agent: releaseOps,
          },
        ],
      }),
    );
    expect(screen.getByTestId("waiting-bot-analyst")).toHaveAttribute("data-role", "scout");
    expect(screen.getByTestId("waiting-bot-analyst").querySelector("svg path[data-part='hair']")).not.toBeNull();
    expect(screen.getByTestId("waiting-bot-release-ops").querySelector("svg path[data-part='hair']")).not.toBeNull();
    expect(screen.queryByTestId("thinking-sheet")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("waiting-char-trigger"));
    const sheet = within(screen.getByTestId("thinking-sheet"));
    expect(sheet.getByText("Research Analyst · Reviewed launch plan")).toBeInTheDocument();
    expect(sheet.getByText("Research Analyst · Comparing options")).toBeInTheDocument();
    expect(sheet.getByText("Release Ops · Checking launch checklist")).toBeInTheDocument();
    expect(screen.getByTestId("thinking-sheet")).not.toHaveTextContent("fact_set.json");
    expect(screen.getByTestId("thinking-sheet")).not.toHaveTextContent("launch-plan.md");
    fireEvent.click(sheet.getByTestId("thinking-sheet-close"));
    expect(screen.queryByTestId("thinking-sheet")).not.toBeInTheDocument();
  });

  it("caps Hair Bots at three and shows a +N overflow badge past three", () => {
    store = createWorkspaceStore({ demoMode: null });
    const turns: AttributedLive[] = [analyst, releaseOps, designer, writer].map((agent, i) => ({
      live: { turn: 10 + i, doing: null, text: "" },
      agent,
    }));
    render(list({ liveTurn: null, liveTurns: turns }));
    expect(screen.getByTestId("waiting-char-trigger").querySelectorAll('[data-testid^="waiting-bot-"]')).toHaveLength(3);
    expect(screen.getByTestId("waiting-overflow-badge").textContent).toBe("+1");
    expect(screen.queryByTestId("waiting-bot-writer")).not.toBeInTheDocument();
  });

  it("keeps buffered replies quiet inside the waiting row (no mid-word streaming)", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(
      list({
        liveTurn: null,
        liveTurns: [
          { live: { turn: 3, doing: "Writing", text: "Here is the launch summary" }, agent: assistant },
          { live: { turn: 4, doing: "Reading files", text: "" }, agent: analyst },
          { live: { turn: 5, doing: "Verifying build", text: " " }, agent: releaseOps },
        ],
      }),
    );
    expect(screen.queryByTestId("streaming-bubble")).not.toBeInTheDocument();
    expect(screen.getByTestId("working-group")).toHaveAttribute("data-count", "3");
    expect(screen.getByTestId("working-group")).not.toHaveTextContent("Here is the launch summary");
  });

  it("renders an unattributed live turn via the W12.6 Hair Bot waiting row", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(list({ liveTurn: live("Half") }));
    expect(screen.queryByTestId("streaming-bubble")).not.toBeInTheDocument();
    expect(screen.getByTestId("working-group")).toHaveAttribute("data-count", "1");
    expect(screen.queryByTestId("waiting-shimmer-pill")).not.toBeInTheDocument();
    expect(screen.getByTestId("waiting-bot-main")).toHaveAttribute("data-phase", "typing");
  });

  it("streams tokens live in 1:1 direct chats once text arrives while keeping the waiting row before text arrives", () => {
    store = createWorkspaceStore({ demoMode: null });
    const { rerender } = render(
      list({
        isDirectDm: true,
        liveTurn: null,
        liveTurns: [{ live: { turn: 9, doing: "Thinking", text: "" }, agent: assistant }],
      }),
    );
    expect(screen.getByTestId("working-group")).toBeInTheDocument();
    expect(screen.queryByTestId("streaming-bubble")).not.toBeInTheDocument();

    rerender(
      list({
        isDirectDm: true,
        liveTurn: null,
        liveTurns: [{ live: { turn: 9, doing: "Writing", text: "Here is the live answer." }, agent: assistant }],
      }),
    );
    expect(screen.queryByTestId("working-group")).not.toBeInTheDocument();
    expect(screen.getByTestId("live-turn-spine")).toBeInTheDocument();
    expect(screen.getByTestId("streaming-bubble")).toHaveTextContent("Here is the live answer.");
  });
});
