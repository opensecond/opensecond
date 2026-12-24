import { describe, expect, it, vi } from "vitest";
import type { ChatMsg, OpenSecondState } from "@/api";

vi.mock("react-native", () => ({
  AppState: { currentState: "active" },
}));
vi.mock("@react-navigation/native", () => ({
  useIsFocused: () => true,
}));
vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));
vi.mock("@/push/native", () => ({
  syncRoomNotificationChannels: vi.fn(async () => undefined),
  syncRoomNotificationChannelsFromState: vi.fn(async () => undefined),
}));
vi.mock("@/features/diary/store", () => ({
  isOlderServer: () => false,
}));
vi.mock("@/state/hooks", () => ({
  usePrefs: (sel: (s: { room: number }) => unknown) => sel({ room: 1 }),
  useRoomSync: () => undefined,
  useServerInUse: () => "https://opensecond.example",
  useSession: (sel: (s: { status: string; serverUrl: string | null }) => unknown) =>
    sel({ status: "ready", serverUrl: "https://opensecond.example" }),
}));
vi.mock("@/services", () => ({
  api: { chat: { seen: vi.fn(async () => undefined) } },
  chatStore: { getState: () => ({}) },
  connectionStore: { getState: () => ({}) },
  diaryStore: { getState: () => ({}) },
  liveStore: { getState: () => ({}) },
  prefsStore: { getState: () => ({}) },
  roomNotificationsStore: { getState: () => ({}) },
  serverKey: () => "https://opensecond.example",
  sessionStore: { getState: () => ({}) },
  stateSnapshot: { getState: () => ({}) },
  talkStore: { getState: () => ({}) },
  themeStore: { getState: () => ({}) },
}));

const { markRoomSeenInState } = await import("./useSeen");
const { patchStateWithChatMessage } = await import("@/state/queries");

function makeState(overrides: Partial<OpenSecondState> = {}): OpenSecondState {
  return {
    on: true,
    room: 1,
    busy: true,
    unread: true,
    earlier: false,
    live: { text: "streaming" } as unknown as OpenSecondState["live"],
    rooms: [
      { id: 1, name: "Main", busy: true, unread: 3, last: "Earlier", lastId: 10, lastMine: true },
      { id: 2, name: "Design", busy: false, unread: 2, last: "Notes", lastId: 50, lastMine: false },
    ],
    chat: [{ id: 10, mine: true, text: "Hello", time: "10:00" }],
    ...overrides,
  } as unknown as OpenSecondState;
}

describe("markRoomSeenInState", () => {
  it("clears unread flag and matching room unread count in place", () => {
    const prev = makeState();
    const next = markRoomSeenInState(prev, 1);

    expect(next).not.toBe(prev);
    expect(next?.unread).toBe(false);
    expect(next?.rooms?.find((r) => r.id === 1)?.unread).toBe(0);
    expect(next?.rooms?.find((r) => r.id === 2)?.unread).toBe(2);
  });

  it("clears room row unread count when viewing a different room snapshot", () => {
    const prev = makeState({ room: 2, unread: true });
    const next = markRoomSeenInState(prev, 1);

    expect(next).not.toBe(prev);
    expect(next?.unread).toBe(true);
    expect(next?.rooms?.find((r) => r.id === 1)?.unread).toBe(0);
  });

  it("returns the exact same reference when already seen", () => {
    const prev = makeState({
      unread: false,
      rooms: [
        { id: 1, name: "Main", busy: false, unread: 0 },
        { id: 2, name: "Design", busy: false, unread: 2 },
      ] as unknown as OpenSecondState["rooms"],
    });
    expect(markRoomSeenInState(prev, 1)).toBe(prev);
    expect(markRoomSeenInState(undefined, 1)).toBeUndefined();
  });
});

describe("patchStateWithChatMessage", () => {
  it("appends an assistant reply in order, updates room preview, and clears busy/live", () => {
    const prev = makeState();
    const reply = { id: 12, mine: false, text: "Done   checking  everything", time: "10:01", at: "2026-01-01T10:01:00Z" } as ChatMsg;
    const next = patchStateWithChatMessage(prev, 1, reply);

    expect(next?.chat?.map((m) => m.id)).toEqual([10, 12]);
    expect(next?.busy).toBe(false);
    expect(next?.live).toBeNull();
    const room1 = next?.rooms?.find((r) => r.id === 1);
    expect(room1).toMatchObject({
      last: "Done checking everything",
      lastAt: "2026-01-01T10:01:00Z",
      lastId: 12,
      lastMine: false,
      busy: false,
    });
  });

  it("inserts an out-of-order message into chat by id without regressing room preview lastId", () => {
    const prev = makeState({
      rooms: [
        { id: 1, name: "Main", busy: false, unread: 0, last: "Latest", lastId: 20, lastMine: false },
      ] as unknown as OpenSecondState["rooms"],
      chat: [
        { id: 10, mine: true, text: "First", time: "10:00" },
        { id: 20, mine: false, text: "Latest", time: "10:02" },
      ] as ChatMsg[],
    });
    const older = { id: 15, mine: true, text: "Middle", time: "10:01" } as ChatMsg;
    const next = patchStateWithChatMessage(prev, 1, older);

    expect(next?.chat?.map((m) => m.id)).toEqual([10, 15, 20]);
    const room1 = next?.rooms?.find((r) => r.id === 1);
    expect(room1?.lastId).toBe(20);
    expect(room1?.last).toBe("Latest");
  });

  it("updates room preview for another room without clearing active room busy/live state", () => {
    const prev = makeState();
    const other = { id: 55, mine: true, text: "Ping", time: "10:05" } as ChatMsg;
    const next = patchStateWithChatMessage(prev, 2, other);

    expect(next?.busy).toBe(true);
    expect(next?.live).toEqual(prev.live);
    expect(next?.chat).toBe(prev.chat);
    expect(next?.rooms?.find((r) => r.id === 2)).toMatchObject({
      last: "Ping",
      lastId: 55,
      lastMine: true,
    });
  });

  it("returns the exact same reference for an identical existing message with older lastId", () => {
    const existingMsg = { id: 10, mine: true, text: "Hello", time: "10:00" } as ChatMsg;
    const prev = makeState({
      rooms: [
        { id: 1, name: "Main", busy: true, unread: 0, last: "Hello", lastId: 12, lastMine: true },
      ] as unknown as OpenSecondState["rooms"],
      chat: [existingMsg],
    });
    expect(patchStateWithChatMessage(prev, 1, existingMsg)).toBe(prev);
  });
});
