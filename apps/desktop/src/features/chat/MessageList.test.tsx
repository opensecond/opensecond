import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ToastProvider, ThemeProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import type { ChatMsg, Live } from "@/api/types.ts";
import { MessageList, type AttributedLive } from "./MessageList.tsx";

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

function list(props: { roomId?: number; messages?: ChatMsg[]; liveTurn?: Live | null; liveTurns?: AttributedLive[] }) {
  return (
    <ThemeProvider initialReducedMotion>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageList
            roomId={props.roomId ?? 1}
            roomName="OpenSecond"
            authorLabel="Ember"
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
  /** The reply streams on and the content grows. */
  const stream = (text: string, grow = 400) => {
    geo.scrollHeight += grow;
    view.rerender(list({ liveTurn: live(text) }));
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
});

describe("MessageList agent-attributed live turns", () => {
  it("stacks one attributed row per Agent working in the channel, the room's own first", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(
      list({
        liveTurn: null,
        liveTurns: [
          { live: { turn: 3, doing: null, text: "" }, agent: { id: "main", name: "Your assistant" } },
          { live: { turn: 4, doing: "Reading files", text: "" }, agent: { id: "analyst", name: "Research Analyst" } },
          { live: { turn: 5, doing: "Verifying build", text: "" }, agent: { id: "release-ops", name: "Release Ops" } },
        ],
      }),
    );
    const rows = screen.getAllByTestId("live-turn-spine");
    expect(rows.map((r) => r.getAttribute("data-agent"))).toEqual(["main", "analyst", "release-ops"]);
    // The emblem's initial is drawn, not read: the row says the name, a dot, then the phase word.
    const said = rows.map((r) => r.querySelector('[data-testid="live-turn-phase"]')?.textContent?.replace(/\s+/g, " ").trim());
    expect(said[0]).toBe("Your assistant·Thinking");
    expect(said[1]).toMatch(/Research Analyst·Reading files$/);
    expect(said[2]).toMatch(/Release Ops·Verifying build$/);
    // Each emblem breathes while its Agent works.
    expect(screen.getByTestId("agent-emblem-analyst")).toHaveAttribute("data-active", "true");
  });

  it("still shows an unattributed live turn alone when no list of turns is given", () => {
    store = createWorkspaceStore({ demoMode: null });
    render(list({ liveTurn: live("Half") }));
    expect(screen.getAllByTestId("live-turn-spine")).toHaveLength(1);
    expect(screen.queryByTestId("live-turn-agent")).not.toBeInTheDocument();
  });
});
