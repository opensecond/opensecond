import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg, OpenSecondState } from "@/api/types.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import {
  clearAllOfflineCache,
  clearServerOfflineCache,
  hasMirrorPersistence,
  hydrateWorkspaceFromMirrorOrCache,
  persistRoomSnapshot,
  persistWorkspaceSnapshot,
  readRoomFromMirrorOrCache,
} from "./offlineCache.ts";

const HUT = "http://cache-test.local:18990";
let originalBridge: OpenSecondBridge | undefined;

function makeMsg(id: number, text = `msg-${id}`): ChatMsg {
  return { id, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text };
}

function makeState(room: number, messages: ChatMsg[] = [makeMsg(1)]): OpenSecondState {
  return {
    on: true,
    room,
    busy: false,
    unread: false,
    earlier: false,
    chat: messages,
    rooms: [{ id: room, name: `Room ${room}`, active: true, busy: false, needs: 0, unread: 0, space: 1 }],
  } as OpenSecondState;
}

function installElectronBridge(overrides: {
  cache?: Partial<OpenSecondBridge["cache"]>;
  mirror?: Partial<OpenSecondBridge["mirror"]>;
  mediaCache?: Partial<NonNullable<OpenSecondBridge["mediaCache"]>>;
}): OpenSecondBridge {
  const base = getDesktopBridge();
  const mock: OpenSecondBridge = {
    ...base,
    cache: {
      ...base.cache,
      ...overrides.cache,
    },
    mirror: {
      ...base.mirror,
      ...overrides.mirror,
    },
    mediaCache: {
      get: () => Promise.resolve(null),
      put: () => Promise.resolve(false),
      clearServer: () => Promise.resolve(),
      clearAll: () => Promise.resolve(),
      ...overrides.mediaCache,
    },
  };
  window.opensecond = mock;
  return mock;
}

beforeEach(() => {
  originalBridge = window.opensecond;
  delete window.opensecond;
});

afterEach(async () => {
  vi.useRealTimers();
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) {
    window.opensecond = originalBridge;
  } else {
    delete window.opensecond;
  }
});

describe("offlineCache mirror-only writes & one-time legacy migration", () => {
  it("distinguishes Electron SQLite mirror bridge from browser fallback", () => {
    expect(hasMirrorPersistence()).toBe(false);
    installElectronBridge({});
    expect(hasMirrorPersistence()).toBe(true);
    window.opensecond = { ...getDesktopBridge(), mirror: undefined as unknown as OpenSecondBridge["mirror"] };
    expect(hasMirrorPersistence()).toBe(false);
  });

  it("writes only to SQLite mirror when active and skips legacy JSON writeWorkspace / writeRoom", async () => {
    vi.useFakeTimers();
    const writeWorkspace = vi.fn(() => Promise.resolve());
    const writeRoom = vi.fn(() => Promise.resolve());
    const ingestLegacyState = vi.fn(() => Promise.resolve(true));
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    installElectronBridge({
      cache: { writeWorkspace, writeRoom },
      mirror: { ingestLegacyState, upsertRoomMessages },
    });

    persistWorkspaceSnapshot(HUT, 1, makeState(1, [makeMsg(10, "ws")]));
    persistRoomSnapshot(HUT, 1, [makeMsg(10, "room")]);
    await vi.advanceTimersByTimeAsync(300);

    expect(ingestLegacyState).toHaveBeenCalledWith(HUT, 1, expect.objectContaining({ room: 1 }));
    expect(upsertRoomMessages).toHaveBeenCalledWith(HUT, 1, [expect.objectContaining({ id: 10, text: "room" })]);
    expect(writeWorkspace).not.toHaveBeenCalled();
    expect(writeRoom).not.toHaveBeenCalled();
  });

  it("keeps browser fallback JSON cache writes intact outside Electron", async () => {
    vi.useFakeTimers();
    delete window.opensecond;
    persistWorkspaceSnapshot(HUT, 2, makeState(2, [makeMsg(20, "browser-ws")]));
    persistRoomSnapshot(HUT, 2, [makeMsg(20, "browser-room")]);
    await vi.advanceTimersByTimeAsync(300);

    const ws = await getDesktopBridge().cache.readWorkspace(HUT);
    const room = await getDesktopBridge().cache.readRoom(HUT, 2);
    expect(ws?.activeRoom).toBe(2);
    expect(room?.messages).toHaveLength(1);
  });

  it("migrates legacy workspace and room JSON snapshots into SQLite mirror on mirror miss", async () => {
    const ingestLegacyState = vi.fn(() => Promise.resolve(true));
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    const readWorkspace = vi.fn(() =>
      Promise.resolve({
        serverUrl: HUT,
        activeRoom: 1,
        savedAt: "2026-12-27T10:00:00.000Z",
        state: makeState(1, [makeMsg(1, "legacy-ws")]),
      }),
    );
    const readRoom = vi.fn((_server: string, roomId: number) =>
      Promise.resolve({
        serverUrl: HUT,
        roomId,
        savedAt: "2026-12-27T10:00:00.000Z",
        messages: [makeMsg(roomId * 10, `legacy-room-${roomId}`)],
      }),
    );
    installElectronBridge({
      cache: { readWorkspace, readRoom },
      mirror: {
        hydrateTopRooms: () => Promise.resolve(null),
        hydrateColdState: () => Promise.resolve(null),
        listRoomMessages: () => Promise.resolve([]),
        getRoom: () => Promise.resolve(null),
        ingestLegacyState,
        upsertRoomMessages,
      },
    });

    const cold = await hydrateWorkspaceFromMirrorOrCache(HUT, 1);
    expect(cold.source).toBe("legacy");
    expect(ingestLegacyState).toHaveBeenCalledWith(
      HUT,
      1,
      expect.objectContaining({
        room: 1,
        chat: [expect.objectContaining({ id: 1 }), expect.objectContaining({ id: 10 })],
      }),
    );

    const roomHit = await readRoomFromMirrorOrCache(HUT, 5);
    expect(roomHit.source).toBe("legacy");
    expect(upsertRoomMessages).toHaveBeenCalledWith(HUT, 5, [expect.objectContaining({ id: 50, text: "legacy-room-5" })]);
  });

  it("drops migration writes if clearServerOfflineCache runs during the read", async () => {
    let resolveRead!: (value: null) => void;
    let markStarted!: () => void;
    const readStarted = new Promise<void>((resolve) => {
      markStarted = resolve;
    });
    const ingestLegacyState = vi.fn(() => Promise.resolve(true));
    installElectronBridge({
      cache: {
        readWorkspace: () =>
          Promise.resolve({
            serverUrl: HUT,
            activeRoom: 1,
            savedAt: "2026-12-27T10:00:00.000Z",
            state: makeState(1),
          }),
        readRoom: () => Promise.resolve(null),
      },
      mirror: {
        hydrateTopRooms: () => {
          markStarted();
          return new Promise<null>((resolve) => {
            resolveRead = resolve;
          });
        },
        ingestLegacyState,
      },
    });

    const pending = hydrateWorkspaceFromMirrorOrCache(HUT, 1);
    await readStarted;
    await clearServerOfflineCache(HUT);
    resolveRead(null);
    const result = await pending;
    expect(result.source).toBe("legacy");
    expect(ingestLegacyState).not.toHaveBeenCalled();
  });

  it("clears mediaCache alongside cache and mirror on server and global cache clears", async () => {
    const clearServer = vi.fn(() => Promise.resolve());
    const clearAll = vi.fn(() => Promise.resolve());
    installElectronBridge({ mediaCache: { clearServer, clearAll } });

    await clearServerOfflineCache(`${HUT}/`);
    expect(clearServer).toHaveBeenCalledWith(HUT);

    await clearAllOfflineCache();
    expect(clearAll).toHaveBeenCalledTimes(1);
  });
});
