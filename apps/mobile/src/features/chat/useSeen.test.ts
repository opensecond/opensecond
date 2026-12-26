import { describe, expect, it, vi } from "vitest";
import { evaluateSeenAction, type SeenSessionState } from "./useSeen";

vi.mock("react-native", () => ({
  AppState: { currentState: "active" },
}));
vi.mock("@react-navigation/native", () => ({
  useIsFocused: () => true,
}));
vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));
vi.mock("@/services", () => ({
  api: { chat: { seen: vi.fn(async () => undefined) } },
  syncEngine: { enqueueSeen: vi.fn(() => true) },
}));

describe("evaluateSeenAction", () => {
  it("marks room seen when unread is true even if data.unread would be false (current.unread > 0)", () => {
    const res = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: true,
      latest: 42,
      chatLoaded: true,
      session: null,
      marked: null,
    });
    expect(res.shouldMark).toBe(true);
    expect(res.key).toBe("5:42");
    expect(res.nextSession).toEqual({ room: 5, baseline: 42 });
    expect(res.nextMarked).toBe("5:42");
  });

  it("does not fire spuriously on opening a read room or hydrating its history", () => {
    const initial = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: false,
      latest: undefined,
      chatLoaded: false,
      session: null,
      marked: null,
    });
    expect(initial.shouldMark).toBe(false);
    expect(initial.nextSession).toEqual({ room: 5, baseline: null });

    const hydrated = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: false,
      latest: 100,
      chatLoaded: true,
      session: initial.nextSession,
      marked: initial.nextMarked,
    });
    expect(hydrated.shouldMark).toBe(false);
    expect(hydrated.nextSession).toEqual({ room: 5, baseline: 100 });
  });

  it("fires when a new committed reply arrives while focused and active even when unread is false", () => {
    const session: SeenSessionState = { room: 5, baseline: 100 };
    const res = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: false,
      latest: 101,
      chatLoaded: true,
      session,
      marked: null,
    });
    expect(res.shouldMark).toBe(true);
    expect(res.key).toBe("5:101");
    expect(res.nextSession).toEqual({ room: 5, baseline: 101 });
    expect(res.prevBaseline).toBe(100);

    // Repeating the same latest does not double-fire.
    const dup = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: false,
      latest: 101,
      chatLoaded: true,
      session: res.nextSession,
      marked: res.nextMarked,
    });
    expect(dup.shouldMark).toBe(false);
  });

  it("fires on the first incoming reply in an initially empty room once loaded", () => {
    const empty = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 7,
      unread: false,
      latest: undefined,
      chatLoaded: true,
      session: null,
      marked: null,
    });
    expect(empty.shouldMark).toBe(false);
    expect(empty.nextSession).toEqual({ room: 7, baseline: 0 });

    const firstReply = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 7,
      unread: false,
      latest: 10,
      chatLoaded: true,
      session: empty.nextSession,
      marked: empty.nextMarked,
    });
    expect(firstReply.shouldMark).toBe(true);
    expect(firstReply.key).toBe("7:10");
  });

  it("resets and re-arms cleanly across room switches, blur/refocus, backgrounding, and unread toggling", () => {
    const room5 = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: true,
      latest: 50,
      chatLoaded: true,
      session: null,
      marked: null,
    });
    expect(room5.shouldMark).toBe(true);

    // Unread transitions true -> false -> true: clears marked and re-arms.
    const cleared = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: false,
      latest: 50,
      chatLoaded: true,
      session: room5.nextSession,
      marked: room5.nextMarked,
    });
    expect(cleared.shouldMark).toBe(false);
    expect(cleared.nextMarked).toBeNull();

    const reUnread = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 5,
      unread: true,
      latest: 50,
      chatLoaded: true,
      session: cleared.nextSession,
      marked: cleared.nextMarked,
    });
    expect(reUnread.shouldMark).toBe(true);

    // Switching rooms resets session and marked.
    const room6 = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 6,
      unread: true,
      latest: 50,
      chatLoaded: true,
      session: reUnread.nextSession,
      marked: reUnread.nextMarked,
    });
    expect(room6.shouldMark).toBe(true);
    expect(room6.key).toBe("6:50");
    expect(room6.nextSession).toEqual({ room: 6, baseline: 50 });

    // Backgrounding preserves baseline so replies received while backgrounded fire on foreground return.
    const backgrounded = evaluateSeenAction({
      focused: true,
      appActive: false,
      room: 6,
      unread: false,
      latest: 55,
      chatLoaded: true,
      session: room6.nextSession,
      marked: room6.nextMarked,
    });
    expect(backgrounded.shouldMark).toBe(false);
    expect(backgrounded.nextSession).toEqual({ room: 6, baseline: 50 });
    expect(backgrounded.nextMarked).toBeNull();

    const foregrounded = evaluateSeenAction({
      focused: true,
      appActive: true,
      room: 6,
      unread: false,
      latest: 55,
      chatLoaded: true,
      session: backgrounded.nextSession,
      marked: backgrounded.nextMarked,
    });
    expect(foregrounded.shouldMark).toBe(true);
    expect(foregrounded.key).toBe("6:55");

    // Blurring clears session and marked completely.
    const blurred = evaluateSeenAction({
      focused: false,
      appActive: true,
      room: 6,
      unread: true,
      latest: 55,
      chatLoaded: true,
      session: foregrounded.nextSession,
      marked: foregrounded.nextMarked,
    });
    expect(blurred.shouldMark).toBe(false);
    expect(blurred.nextSession).toBeNull();
    expect(blurred.nextMarked).toBeNull();
  });
});
