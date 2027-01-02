import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatFile, ChatMsg, Live } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { AnswerPeekBanner } from "./AnswerPeekBanner.tsx";
import { MessageAttachments } from "./MessageAttachments.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import { MessageList } from "./MessageList.tsx";

let frames = new Map<number, FrameRequestCallback>();
let nextFrame = 1;

function flushFrames() {
  const pending = [...frames.values()];
  frames = new Map();
  act(() => pending.forEach((cb) => cb(performance.now())));
}

beforeEach(() => {
  frames = new Map();
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    const id = nextFrame++;
    frames.set(id, cb);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function makeImages(count: number): ChatFile[] {
  return Array.from({ length: count }, (_, i) => ({
    name: `photo-${i + 1}.png`,
    url: `data:image/png;base64,iVBORw0KGgo=`,
    kind: "image" as const,
  }));
}

function renderWithStore(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const view = render(
    <ThemeProvider initialReducedMotion>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...view, store };
}

describe("#22 PhotoSlicesStrip multi-photo layout & lightbox", () => {
  it("renders slices strip for 2+ images, expands on hover/focus/click, shows +N overflow badge, and navigates lightbox with keyboard and buttons", async () => {
    const images = makeImages(8);
    renderWithStore(<MessageAttachments files={images} mine={false} onOpenFile={vi.fn()} onOpenExternal={vi.fn()} />);

    const strip = await screen.findByTestId("photo-slices-strip");
    expect(strip).toHaveAttribute("aria-label", "8 photos");
    expect(screen.getAllByTestId(/^photo-slice-\d+$/)).toHaveLength(6);
    expect(screen.getByTestId("photo-slices-overflow")).toHaveTextContent("+2");

    // Hover expands slice 1 weight relative to siblings.
    const slice0 = screen.getByTestId("photo-slice-0");
    const slice1 = screen.getByTestId("photo-slice-1");
    expect(Number(slice0.style.flexGrow)).toBe(1);
    fireEvent.mouseEnter(slice1);
    expect(slice1).toHaveAttribute("data-active", "true");
    expect(Number(slice1.style.flexGrow)).toBeGreaterThan(Number(slice0.style.flexGrow));

    // Clicking an inactive slice expands it first; clicking the active slice opens the lightbox.
    const slice2 = screen.getByTestId("photo-slice-2");
    fireEvent.click(slice2);
    expect(slice2).toHaveAttribute("data-active", "true");
    expect(screen.queryByTestId("photo-slices-lightbox")).not.toBeInTheDocument();

    fireEvent.click(slice2);
    const dialog = await screen.findByRole("dialog", { name: "Photo preview: photo-3.png" });
    expect(dialog).toBeInTheDocument();
    expect(screen.getByTestId("photo-slices-counter")).toHaveTextContent("3 / 8");

    // ArrowRight / ArrowLeft and buttons navigate across all 8 images (including overflow).
    fireEvent.keyDown(window, { key: "ArrowRight" });
    expect(screen.getByTestId("photo-slices-counter")).toHaveTextContent("4 / 8");
    fireEvent.click(screen.getByRole("button", { name: "Previous photo" }));
    expect(screen.getByTestId("photo-slices-counter")).toHaveTextContent("3 / 8");
    fireEvent.keyDown(window, { key: "ArrowLeft" });
    expect(screen.getByTestId("photo-slices-counter")).toHaveTextContent("2 / 8");
    fireEvent.click(screen.getByRole("button", { name: "Next photo" }));
    expect(screen.getByTestId("photo-slices-counter")).toHaveTextContent("3 / 8");

    // Escape closes the lightbox cleanly.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("photo-slices-lightbox")).not.toBeInTheDocument();
  });

  it("keeps single-image messages on the existing single-image frame without slices", () => {
    renderWithStore(<MessageAttachments files={makeImages(1)} mine={false} onOpenFile={vi.fn()} onOpenExternal={vi.fn()} />);
    expect(screen.queryByTestId("photo-slices-strip")).not.toBeInTheDocument();
    expect(screen.getByTestId("chat-image-frame")).toBeInTheDocument();
  });
});

describe("#14 AnswerPeekBanner", () => {
  it("shows when another room receives a non-mine reply, navigates on click, dismisses via ×, and auto-hides after 5s", () => {
    vi.useFakeTimers();
    const store = createWorkspaceStore({ demoMode: null });
    const base = store.getState().state!;
    store.setState({
      route: { kind: "room", roomId: 1 },
      state: {
        ...base,
        rooms: [
          { id: 1, name: "General", active: true, busy: false, needs: 0, unread: 0, lastId: 10, last: "hi", lastMine: true },
          { id: 2, name: "Design", active: true, busy: false, needs: 0, unread: 0, lastId: 20, last: "initial", lastMine: true },
        ],
      },
    });

    renderWithStore(<AnswerPeekBanner />, store);
    // Initial snapshot never triggers a peek.
    expect(screen.queryByTestId("answer-peek-banner")).not.toBeInTheDocument();

    // Update in active room (1) does not trigger peek.
    act(() => {
      const s = store.getState().state!;
      store.setState({
        state: {
          ...s,
          rooms: [
            {
              id: 1,
              name: "General",
              active: true,
              busy: false,
              needs: 0,
              unread: 0,
              lastId: 11,
              last: "same room reply",
              lastMine: false,
            },
            { id: 2, name: "Design", active: true, busy: false, needs: 0, unread: 0, lastId: 20, last: "initial", lastMine: true },
          ],
        },
      });
    });
    expect(screen.queryByTestId("answer-peek-banner")).not.toBeInTheDocument();

    // Incoming non-mine reply in room 2 triggers the peek banner.
    act(() => {
      const s = store.getState().state!;
      store.setState({
        state: {
          ...s,
          rooms: [
            {
              id: 1,
              name: "General",
              active: true,
              busy: false,
              needs: 0,
              unread: 0,
              lastId: 11,
              last: "same room reply",
              lastMine: false,
            },
            {
              id: 2,
              name: "Design",
              active: true,
              busy: false,
              needs: 0,
              unread: 1,
              lastId: 21,
              last: "Updated hero mockup",
              lastMine: false,
            },
          ],
        },
      });
    });
    const banner = screen.getByTestId("answer-peek-banner");
    expect(banner).toHaveTextContent("Design");
    expect(banner).toHaveTextContent("Updated hero mockup");

    // Dismiss button clears immediately.
    fireEvent.click(screen.getByRole("button", { name: "Dismiss reply preview" }));
    expect(screen.queryByTestId("answer-peek-banner")).not.toBeInTheDocument();

    // Another update auto-hides after 5s.
    act(() => {
      const s = store.getState().state!;
      store.setState({
        state: {
          ...s,
          rooms: [
            {
              id: 1,
              name: "General",
              active: true,
              busy: false,
              needs: 0,
              unread: 0,
              lastId: 11,
              last: "same room reply",
              lastMine: false,
            },
            {
              id: 2,
              name: "Design",
              active: true,
              busy: false,
              needs: 0,
              unread: 2,
              lastId: 22,
              last: "Ready for review",
              lastMine: false,
            },
          ],
        },
      });
    });
    expect(screen.getByTestId("answer-peek-banner")).toHaveTextContent("Ready for review");
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.queryByTestId("answer-peek-banner")).not.toBeInTheDocument();

    // Clicking navigates directly into the room.
    act(() => {
      const s = store.getState().state!;
      store.setState({
        state: {
          ...s,
          rooms: [
            {
              id: 1,
              name: "General",
              active: true,
              busy: false,
              needs: 0,
              unread: 0,
              lastId: 11,
              last: "same room reply",
              lastMine: false,
            },
            { id: 2, name: "Design", active: true, busy: false, needs: 0, unread: 3, lastId: 23, last: "Ship it", lastMine: false },
          ],
        },
      });
    });
    fireEvent.click(screen.getByText("Ship it"));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 2 });
    expect(screen.queryByTestId("answer-peek-banner")).not.toBeInTheDocument();
  });
});

describe("#13 scrolled-up Done pill & #4 elastic send wave", () => {
  const baseMessages: ChatMsg[] = [
    { id: 1, mine: true, time: "09:00", at: "2026-12-09T09:00:00Z", text: "Hello" },
    { id: 2, mine: false, time: "09:01", at: "2026-12-09T09:01:00Z", text: "Hi there." },
  ];

  function makeList(messages: ChatMsg[], liveTurn: Live | null, store: ReturnType<typeof createWorkspaceStore>) {
    return (
      <ThemeProvider initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageList
              roomId={1}
              roomName="General"
              authorLabel="Ember"
              messages={messages}
              pinnedIds={new Set()}
              liveTurn={liveTurn}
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

  it("shows Done / N new replies floating pill when scrolled up and scrolls back down on click", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const view = render(makeList(baseMessages, { turn: 1, doing: "Working", text: "" }, store));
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
    flushFrames();
    fireEvent.scroll(el);

    // Scroll up away from bottom.
    fireEvent.wheel(el, { deltaY: -10 });
    geo.scrollTop = 800;
    fireEvent.scroll(el);
    expect(screen.queryByTestId("scrolled-up-done-pill")).not.toBeInTheDocument();

    // Live turn settles with one reply -> "Done".
    const msg3: ChatMsg = { id: 3, mine: false, time: "09:02", at: "2026-12-09T09:02:00Z", text: "All finished." };
    view.rerender(makeList([...baseMessages, msg3], null, store));
    const pill = await screen.findByTestId("scrolled-up-done-pill");
    expect(pill).toHaveTextContent("Done");

    // Second reply arrives while still scrolled up -> "2 new replies".
    const msg4: ChatMsg = { id: 4, mine: false, time: "09:03", at: "2026-12-09T09:03:00Z", text: "One more note." };
    view.rerender(makeList([...baseMessages, msg3, msg4], null, store));
    await waitFor(() => {
      expect(screen.getByTestId("scrolled-up-done-pill")).toHaveTextContent("2 new replies");
    });

    // Clicking scrolls smoothly back to bottom and hides the pill.
    fireEvent.click(screen.getByTestId("scrolled-up-done-pill"));
    expect(geo.scrollTop).toBe(1500);
    expect(screen.queryByTestId("scrolled-up-done-pill")).not.toBeInTheDocument();
  });

  it("adds eh-send-wave class on newly sent and optimistic own messages", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const view = render(makeList(baseMessages, null, store));

    // Existing own message does not animate with wave.
    expect(screen.queryByTestId("msg-enter-1")).not.toBeInTheDocument();

    // New own message receives eh-send-wave class.
    const ownMsg: ChatMsg = { id: 10, mine: true, time: "09:05", at: "2026-12-09T09:05:00Z", text: "Ship it" };
    view.rerender(makeList([...baseMessages, ownMsg], null, store));
    const enter = screen.getByTestId("msg-enter-10");
    expect(enter.className).toContain("eh-send-wave");
    expect(enter.className).toContain("eh-msg-send");
  });
});

describe("#10 folded work summary & #19 blur-to-sharp upload transition", () => {
  it("renders folded work summary via formatFoldedWorkSummary and opens trace drawer on click", () => {
    const onOpenTrace = vi.fn();
    renderWithStore(
      <MessageBubble
        message={{
          id: 901,
          mine: false,
          time: "09:15",
          at: "2026-12-03T09:15:00Z",
          text: "Refactored the module.",
          trace: { steps: 4, files: 9, added: 57, removed: 143, commands: 2 },
        }}
        authorLabel="Ember"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={onOpenTrace}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        workedMs={11 * 60 * 1000}
      />,
    );

    const summaryBtn = screen.getByTestId("folded-work-summary");
    expect(summaryBtn).toHaveTextContent("Worked for 11m · 9 files +57 -143");
    fireEvent.click(summaryBtn);
    expect(onOpenTrace).toHaveBeenCalledWith(901);
  });

  it("applies eh-upload-sharpen and data-uploading=true on optimistic uploading image messages", () => {
    renderWithStore(
      <MessageBubble
        message={{
          id: -1,
          mine: true,
          time: "09:16",
          at: "2026-12-03T09:16:00Z",
          text: "",
          files: makeImages(1),
        }}
        authorLabel="You"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
    );

    const img = screen.getByAltText("photo-1.png");
    expect(img.className).toContain("eh-upload-sharpen");
    expect(img).toHaveAttribute("data-uploading", "true");
  });
});
