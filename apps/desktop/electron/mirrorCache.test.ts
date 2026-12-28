// @vitest-environment node
import { DatabaseSync } from "node:sqlite";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { OpenSecondState, RoomRow } from "@opensecond/api-types";
import { projectOpenSecondState } from "@opensecond/client-sync/mappers";
import { MESSAGES_FTS_TABLE, MIRROR_TABLES } from "@opensecond/client-sync/schema";
import { afterEach, describe, expect, it } from "vitest";
import { IPC_CHANNELS } from "../src/shared/ipc.ts";
import { DesktopMirrorHost, handleMirrorIpc, isValidMirrorServerUrl, normalizeMirrorServerUrl } from "./mirrorCache.ts";
import { folderForServer } from "./snapshotCache.ts";

const activeHosts: DesktopMirrorHost[] = [];
const tempDirs: string[] = [];

function makeHost(now?: () => string): { root: string; host: DesktopMirrorHost } {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "opensecond-mirror-"));
  const host = new DesktopMirrorHost(root, now ? { now } : undefined);
  tempDirs.push(root);
  activeHosts.push(host);
  return { root, host };
}

function makeRoom(id: number, overrides: Partial<RoomRow> = {}): RoomRow {
  return {
    id,
    name: `Room ${id}`,
    active: true,
    busy: false,
    needs: 0,
    project: null,
    unread: 0,
    space: 1,
    kind: "ongoing",
    visibility: "private",
    ...overrides,
  };
}

function makeLegacyState(roomId: number, overrides: Partial<OpenSecondState> = {}): OpenSecondState {
  return {
    on: true,
    room: roomId,
    busy: true,
    live: {
      id: 99,
      at: "2026-12-27T10:00:00Z",
      blocks: [],
      log: [],
      text: "Streaming...",
    },
    unread: true,
    earlier: true,
    chat: [
      { id: 10, text: "First legacy message", mine: true, at: "2026-12-27T09:50:00Z", time: "9:50" },
      { id: 11, text: "Second legacy message", mine: false, at: "2026-12-27T09:51:00Z", time: "9:51" },
    ],
    rooms: [makeRoom(roomId, { name: "General" })],
    agents: [
      {
        id: "agent-1",
        name: "Spark",
        enabled: true,
        principal: "owner",
        homeSpace: 1,
        dmRoomId: roomId,
      },
    ],
    agentsNow: [{ id: "agent-1", doing: "thinking" }] as unknown as OpenSecondState["agentsNow"],
    executions: [{ id: "exec-1" }] as OpenSecondState["executions"],
    queued: [{ text: "queued draft" }] as OpenSecondState["queued"],
    starred: [roomId],
    thread: null,
    roomContext: { tokens: 1200, limit: 128000 } as unknown as OpenSecondState["roomContext"],
    pinned: [{ id: 10, text: "First legacy message", at: "2026-12-27T09:50:00Z", mine: true }],
    ...overrides,
  } as OpenSecondState;
}

afterEach(() => {
  while (activeHosts.length > 0) {
    activeHosts.pop()?.closeAll();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("DesktopMirrorHost (Electron node:sqlite mirror)", () => {
  it("applies sync envelopes, reads rooms/messages, hydrates cold state, and persists across reopen", () => {
    const { root, host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "https://alpha.example.com";

    // Reading a server that has never been written returns empty results without creating files on disk.
    expect(host.hydrateColdState(serverUrl, 1, 20)).toBeNull();
    expect(host.listRoomMessages(serverUrl, 1, 20)).toEqual([]);
    expect(host.getRoom(serverUrl, 1)).toBeNull();
    expect(fs.existsSync(path.join(root, folderForServer(serverUrl)))).toBe(false);

    const meta = host.applySyncEnvelope(
      serverUrl,
      {
        seq: 42,
        reset: true,
        serverTime: "2026-12-27T11:55:00.000Z",
        spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-20T00:00:00Z" }],
        rooms: [makeRoom(1, { name: "Home", unread: 2, lastId: 3, last: "Third message", lastAt: "2026-12-27T11:54:00Z" })],
        messagesByRoom: {
          "1": [
            { id: 1, text: "First message", mine: true, at: "2026-12-27T11:52:00Z", time: "11:52" },
            { id: 2, text: "Second message", mine: false, at: "2026-12-27T11:53:00Z", time: "11:53" },
            { id: 3, text: "Third message", mine: false, at: "2026-12-27T11:54:00Z", time: "11:54" },
          ],
        },
      },
      'W/"sync-42"',
    );
    expect(meta?.lastSeq).toBe(42);
    expect(meta?.etag).toBe('W/"sync-42"');

    const dbPath = host.dbPathForServer(serverUrl);
    const serverDir = path.dirname(dbPath);
    if (process.platform !== "win32") {
      expect(fs.statSync(serverDir).mode & 0o777).toBe(0o700);
      expect(fs.statSync(dbPath).mode & 0o777).toBe(0o600);
      for (const sidecar of [`${dbPath}-wal`, `${dbPath}-shm`]) {
        if (fs.existsSync(sidecar)) {
          expect(fs.statSync(sidecar).mode & 0o777).toBe(0o600);
        }
      }
    }

    expect(host.getRoom(serverUrl, 1)?.name).toBe("Home");
    expect(host.getRoom(serverUrl, 99)).toBeNull();
    expect(host.listRoomMessages(serverUrl, 1, 2).map((m) => m.id)).toEqual([2, 3]);

    const hydrated = host.hydrateColdState(serverUrl, 1, 50);
    expect(hydrated?.syncMeta?.lastSeq).toBe(42);
    expect(hydrated?.rooms).toHaveLength(1);
    expect(hydrated?.activeMessages.map((m) => m.id)).toEqual([1, 2, 3]);

    const projected = hydrated ? projectOpenSecondState(hydrated, 1) : undefined;
    expect(projected?.room).toBe(1);
    expect(projected?.chat.map((m) => m.id)).toEqual([1, 2, 3]);

    // Close and reopen from disk with a new host instance.
    host.closeAll();
    host.closeAll(); // Idempotent close

    const reopened = new DesktopMirrorHost(root);
    activeHosts.push(reopened);
    expect(reopened.getRoom(`${serverUrl}/`, 1)?.name).toBe("Home");
    expect(reopened.listRoomMessages(serverUrl, 1, 10).map((m) => m.id)).toEqual([1, 2, 3]);
  });

  it("upserts room messages with update, replaceAllForRoom, and hasEarlier flags", () => {
    const { host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "https://messages.example.com";

    expect(
      host.upsertRoomMessages(
        serverUrl,
        7,
        [
          { id: 1, text: "alpha", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" },
          { id: 2, text: "beta", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01" },
        ],
        { hasEarlier: false },
      ),
    ).toBe(true);

    // Update message id 2 in place.
    host.upsertRoomMessages(serverUrl, 7, [{ id: 2, text: "beta edited", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01" }]);
    expect(host.listRoomMessages(serverUrl, 7, 10).map((m) => m.text)).toEqual(["alpha", "beta edited"]);

    // Replace all messages for the room.
    host.upsertRoomMessages(serverUrl, 7, [{ id: 30, text: "gamma", mine: true, at: "2026-12-27T10:05:00Z", time: "10:05" }], {
      replaceAllForRoom: true,
    });
    expect(host.listRoomMessages(serverUrl, 7, 10).map((m) => m.id)).toEqual([30]);
  });

  it("ingests legacy OpenSecondState, strips transient/auth fields, and prunes stale approvals", () => {
    const { host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "http://127.0.0.1:18990";

    const firstState = makeLegacyState(5, {
      rooms: [
        makeRoom(5, {
          name: "Ops",
          agents: [
            {
              agent: "agent-1",
              name: "Spark",
              role: "member",
              mode: "active",
              lanePolicy: "per_channel",
              isLead: true,
              sharePastMessages: true,
            },
          ],
        }),
      ],
      approvals: [
        { id: 1, title: "Old approval" } as unknown as NonNullable<OpenSecondState["approvals"]>[number],
        { id: 2, title: "Keep approval" } as unknown as NonNullable<OpenSecondState["approvals"]>[number],
      ],
      roomNotifications: {
        room: 5,
        effectiveMode: "important",
        notifications: { mode: "important" },
      } as OpenSecondState["roomNotifications"],
      auth: { token: "should-never-persist" } as unknown as OpenSecondState["auth"],
    });

    expect(host.ingestLegacyState(serverUrl, 5, firstState, 'W/"state-1"')).toBe(true);

    const hydrated1 = host.hydrateColdState(serverUrl, 5, 50);
    expect(hydrated1?.syncMeta?.etag).toBe('W/"state-1"');
    expect(hydrated1?.rooms[0]?.name).toBe("Ops");
    expect(hydrated1?.roomMembersByRoom[5]?.[0]?.agentId).toBe("agent-1");
    expect(hydrated1?.agents[0]?.name).toBe("Spark");
    expect(hydrated1?.activeMessages.map((m) => m.id)).toEqual([10, 11]);
    expect(
      hydrated1?.entities
        .filter((e) => e.kind === "approvals")
        .map((e) => e.entityKey)
        .sort(),
    ).toEqual(["1", "2"]);

    const envelope = hydrated1?.entities.find((e) => e.kind === "state_envelope")?.payload as Partial<OpenSecondState> | undefined;
    expect(envelope?.busy).toBe(false);
    expect(envelope?.live).toBeUndefined();
    expect(envelope?.queued).toBeUndefined();
    expect(envelope?.chat).toBeUndefined();
    expect(envelope?.auth).toBeUndefined();
    expect(envelope?.agentsNow).toEqual([]);
    expect(envelope?.executions).toEqual([]);

    // Re-ingest with only approval 2 and updated etag -> approval 1 is pruned.
    const secondState = makeLegacyState(5, {
      chat: [],
      earlier: false,
      approvals: [{ id: 2, title: "Keep approval" } as unknown as NonNullable<OpenSecondState["approvals"]>[number]],
    });
    expect(host.ingestLegacyState(serverUrl, 5, secondState, 'W/"state-2"')).toBe(true);

    const hydrated2 = host.hydrateColdState(serverUrl, 5, 50);
    expect(hydrated2?.syncMeta?.etag).toBe('W/"state-2"');
    expect(hydrated2?.entities.filter((e) => e.kind === "approvals").map((e) => e.entityKey)).toEqual(["2"]);
    expect(hydrated2?.rooms[0]?.hasEarlier).toBe(false);
  });

  it("creates all 16 schema tables, builds FTS5 index, and supports search queries", () => {
    const { host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "https://fts.example.com";

    host.upsertRoomMessages(serverUrl, 1, [
      { id: 101, text: "Quarterly budget projection 100%_final", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" },
    ]);
    host.upsertRoomMessages(serverUrl, 2, [
      { id: 201, text: "Quarterly budget projection 1000Xfinal", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01" },
    ]);

    expect(
      host
        .searchMessages(serverUrl, "proj")
        .map((h) => h.roomId)
        .sort(),
    ).toEqual([1, 2]);
    expect(host.searchMessages(serverUrl, "100%_final").map((h) => h.messageId)).toEqual([101]);
    expect(host.searchMessages(serverUrl, "budget", [2]).map((h) => h.messageId)).toEqual([201]);

    // Update message text and ensure FTS index follows.
    host.upsertRoomMessages(serverUrl, 1, [
      { id: 101, text: "Revised launch memo", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" },
    ]);
    expect(host.searchMessages(serverUrl, "100%_final")).toEqual([]);
    expect(host.searchMessages(serverUrl, "launch").map((h) => h.messageId)).toEqual([101]);

    // Inspect schema directly on disk via node:sqlite.
    const raw = new DatabaseSync(host.dbPathForServer(serverUrl));
    try {
      const baseTables = raw
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'")
        .all()
        .map((row) => String((row as { name: string }).name))
        .sort();
      expect(baseTables).toEqual([...MIRROR_TABLES].sort());

      const ftsRow = raw.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?").get(MESSAGES_FTS_TABLE);
      expect(ftsRow).toBeDefined();
      expect(() => raw.exec("INSERT INTO messages_fts(messages_fts) VALUES('integrity-check');")).not.toThrow();
    } finally {
      raw.close();
    }
  });

  it("isolates data per normalized server URL including sealed homes", () => {
    const { host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverA = "https://alpha.example.com";
    const serverB = "https://beta.example.com";
    const sealed = `opensecond-home://${"a".repeat(32)}`;

    host.applySyncEnvelope(serverA, {
      seq: 1,
      rooms: [makeRoom(1, { name: "Alpha Room" })],
      messagesByRoom: { "1": [{ id: 1, text: "alpha secret phrase", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" }] },
    });
    host.applySyncEnvelope(serverB, {
      seq: 2,
      rooms: [makeRoom(1, { name: "Beta Room" })],
      messagesByRoom: { "1": [{ id: 1, text: "beta secret phrase", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }] },
    });
    host.applySyncEnvelope(sealed, {
      seq: 3,
      rooms: [makeRoom(1, { name: "Sealed Room" })],
      messagesByRoom: { "1": [{ id: 1, text: "sealed home phrase", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" }] },
    });

    // Trailing slash normalizes to the same DB.
    expect(host.getRoom(`${serverA}/`, 1)?.name).toBe("Alpha Room");
    expect(host.getRoom(serverB, 1)?.name).toBe("Beta Room");
    expect(host.getRoom(sealed, 1)?.name).toBe("Sealed Room");

    expect(host.searchMessages(serverA, "beta")).toEqual([]);
    expect(host.searchMessages(serverB, "alpha")).toEqual([]);
    expect(host.searchMessages(sealed, "alpha")).toEqual([]);
    expect(host.searchMessages(sealed, "sealed").map((h) => h.messageId)).toEqual([1]);

    expect(host.dbPathForServer(serverA)).not.toBe(host.dbPathForServer(serverB));
    expect(host.dbPathForServer(serverA)).not.toBe(host.dbPathForServer(sealed));
  });

  it("closes handles and deletes files on clearServer/clearAll while dropping stale generation writes", () => {
    const { root, host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverA = "https://alpha.example.com";
    const serverB = "https://beta.example.com";

    host.upsertRoomMessages(serverA, 1, [{ id: 1, text: "A", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" }]);
    host.upsertRoomMessages(serverB, 1, [{ id: 1, text: "B", mine: true, at: "2026-12-27T10:00:00Z", time: "10:00" }]);

    const dirA = path.dirname(host.dbPathForServer(serverA));
    const dirB = path.dirname(host.dbPathForServer(serverB));
    const staleGenA = host.getGeneration(serverA);
    const staleGenB = host.getGeneration(serverB);

    host.clearServer(serverA);
    expect(fs.existsSync(dirA)).toBe(false);
    expect(fs.existsSync(dirB)).toBe(true);

    // Pre-clear generation writes are dropped without recreating files.
    expect(host.applySyncEnvelope(serverA, { seq: 10 }, null, { expectedGeneration: staleGenA })).toBeNull();
    expect(
      host.upsertRoomMessages(serverA, 1, [{ id: 2, text: "stale", mine: true, at: "2026-12-27T10:01:00Z", time: "10:01" }], {
        expectedGeneration: staleGenA,
      }),
    ).toBe(false);
    expect(host.ingestLegacyState(serverA, 1, makeLegacyState(1), null, { expectedGeneration: staleGenA })).toBe(false);
    expect(fs.existsSync(dirA)).toBe(false);

    // Fresh reads stay empty and do not recreate directory.
    expect(host.hydrateColdState(serverA, 1, 20)).toBeNull();
    expect(fs.existsSync(dirA)).toBe(false);

    // Fresh write after clear succeeds cleanly.
    expect(host.upsertRoomMessages(serverA, 1, [{ id: 3, text: "fresh", mine: true, at: "2026-12-27T10:02:00Z", time: "10:02" }])).toBe(
      true,
    );
    expect(host.listRoomMessages(serverA, 1, 10).map((m) => m.id)).toEqual([3]);

    // clearAll closes all handles, removes rootDir, and invalidates all server generations.
    const preClearAllGenA = host.getGeneration(serverA);
    host.clearAll();
    expect(fs.existsSync(root)).toBe(false);
    expect(host.applySyncEnvelope(serverA, { seq: 11 }, null, { expectedGeneration: preClearAllGenA })).toBeNull();
    expect(
      host.upsertRoomMessages(serverB, 1, [{ id: 4, text: "stale B", mine: true, at: "2026-12-27T10:03:00Z", time: "10:03" }], {
        expectedGeneration: staleGenB,
      }),
    ).toBe(false);
    expect(fs.existsSync(root)).toBe(false);

    // Fresh write after clearAll recreates root and succeeds.
    expect(host.upsertRoomMessages(serverB, 1, [{ id: 5, text: "fresh B", mine: true, at: "2026-12-27T10:04:00Z", time: "10:04" }])).toBe(
      true,
    );
    expect(host.listRoomMessages(serverB, 1, 10).map((m) => m.id)).toEqual([5]);
  });

  it("rejects invalid server URLs, room IDs, and message limits", () => {
    const { host } = makeHost();

    for (const badUrl of ["", "   ", "not-a-url", "file:///etc/passwd", "javascript:alert(1)"]) {
      expect(isValidMirrorServerUrl(badUrl)).toBe(false);
      expect(() => normalizeMirrorServerUrl(badUrl)).toThrow();
      expect(() => host.hydrateColdState(badUrl, 1, 10)).toThrow();
    }

    const valid = "https://valid.example.com";
    for (const badRoom of [0, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(() => host.hydrateColdState(valid, badRoom, 10)).toThrow(/roomId/);
      expect(() => host.listRoomMessages(valid, badRoom, 10)).toThrow(/roomId/);
      expect(() => host.getRoom(valid, badRoom)).toThrow(/roomId/);
      expect(() => host.upsertRoomMessages(valid, badRoom, [])).toThrow(/roomId/);
      expect(() => host.ingestLegacyState(valid, badRoom, makeLegacyState(1))).toThrow(/roomId/);
    }

    for (const badLimit of [0, -5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(() => host.hydrateColdState(valid, 1, badLimit)).toThrow(/messageLimit/);
      expect(() => host.listRoomMessages(valid, 1, badLimit)).toThrow(/messageLimit/);
      expect(() => host.hydrateTopRooms(valid, 1, { maxRooms: badLimit })).toThrow(/maxRooms/);
      expect(() => host.hydrateTopRooms(valid, 1, { messagesPerRoom: badLimit })).toThrow(/messageLimit/);
      expect(() => host.hydrateTopRooms(valid, 1, { activeMessageLimit: badLimit })).toThrow(/messageLimit/);
    }
  });

  it("hydrates top-N most recently active non-archived rooms in one call via hydrateTopRooms and handleMirrorIpc", () => {
    const { root, host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "https://toprooms.example.com";

    // Missing DB returns null without creating files on disk.
    expect(host.hydrateTopRooms(serverUrl, 1)).toBeNull();
    expect(fs.existsSync(path.join(root, folderForServer(serverUrl)))).toBe(false);

    const rooms: RoomRow[] = [
      makeRoom(1, { name: "Active 1", lastId: 100, lastAt: "2026-12-27T11:00:00Z" }),
      makeRoom(2, { name: "Most Recent", lastId: 205, lastAt: "2026-12-27T11:55:00Z" }),
      makeRoom(3, { name: "Second Recent", lastId: 302, lastAt: "2026-12-27T11:40:00Z" }),
      makeRoom(4, { name: "Oldest Non-Archived", lastId: 401, lastAt: "2026-12-27T09:00:00Z" }),
      makeRoom(5, { name: "Archived Recent", active: false, lastId: 501, lastAt: "2026-12-27T11:59:00Z" }),
    ];

    host.applySyncEnvelope(serverUrl, {
      seq: 7,
      reset: true,
      rooms,
      messagesByRoom: {
        "1": Array.from({ length: 6 }, (_, i) => ({
          id: 95 + i,
          text: `active-${i}`,
          mine: i % 2 === 0,
          at: `2026-12-27T10:5${i}:00Z`,
          time: `10:5${i}`,
        })),
        "2": Array.from({ length: 5 }, (_, i) => ({
          id: 201 + i,
          text: `r2-${i}`,
          mine: false,
          at: `2026-12-27T11:5${i}:00Z`,
          time: `11:5${i}`,
        })),
        "3": [
          { id: 301, text: "r3-0", mine: true, at: "2026-12-27T11:39:00Z", time: "11:39" },
          { id: 302, text: "r3-1", mine: false, at: "2026-12-27T11:40:00Z", time: "11:40" },
        ],
        "4": [{ id: 401, text: "r4-0", mine: false, at: "2026-12-27T09:00:00Z", time: "09:00" }],
        "5": [{ id: 501, text: "r5-archived", mine: false, at: "2026-12-27T11:59:00Z", time: "11:59" }],
      },
    });

    const top = host.hydrateTopRooms(serverUrl, 1, {
      maxRooms: 3,
      messagesPerRoom: 3,
      activeMessageLimit: 4,
    });
    expect(top).not.toBeNull();
    expect(top?.activeMessages.map((m) => m.id)).toEqual([97, 98, 99, 100]);
    // Top 3 non-archived rooms by recency: 2 (11:55), 3 (11:40), 1 (11:00). Archived room 5 and older room 4 are excluded.
    expect(
      Object.keys(top?.roomMessagesByRoom ?? {})
        .map(Number)
        .sort((a, b) => a - b),
    ).toEqual([1, 2, 3]);
    expect(top?.roomMessagesByRoom[1]?.map((m) => m.id)).toEqual([97, 98, 99, 100]);
    expect(top?.roomMessagesByRoom[2]?.map((m) => m.id)).toEqual([203, 204, 205]);
    expect(top?.roomHasEarlierByRoom[2]).toBe(true);
    expect(top?.roomMessagesByRoom[3]?.map((m) => m.id)).toEqual([301, 302]);
    expect(top?.roomHasEarlierByRoom[3]).toBe(false);
    expect(top?.roomMessagesByRoom[4]).toBeUndefined();
    expect(top?.roomMessagesByRoom[5]).toBeUndefined();

    // IPC dispatch validates and returns the same bulk shape.
    expect(handleMirrorIpc(host, IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS, null)).toBeNull();
    expect(handleMirrorIpc(host, IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS, { serverUrl, activeRoomId: 0 })).toBeNull();
    expect(handleMirrorIpc(host, IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS, { serverUrl, activeRoomId: 1, maxRooms: -2 })).toBeNull();
    const viaIpc = handleMirrorIpc(host, IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS, {
      serverUrl,
      activeRoomId: 1,
      maxRooms: 999,
      messagesPerRoom: 2000,
    }) as ReturnType<DesktopMirrorHost["hydrateTopRooms"]>;
    expect(viaIpc?.roomMessagesByRoom[4]?.map((m) => m.id)).toEqual([401]);
    expect(viaIpc?.roomMessagesByRoom[5]).toBeUndefined();
    expect(viaIpc?.roomMessagesByRoom[2]).toHaveLength(5);
  });

  it("persists SQLite outbox entries across closeAll/reopen, strips secrets, handles retry/remove/clearServer, and validates IPC", () => {
    const { root, host } = makeHost(() => "2026-12-27T12:00:00.000Z");
    const serverUrl = "https://outbox.example.com";

    // Missing DB reads/updates return empty/false without creating files on disk.
    expect(host.listOutbox(serverUrl)).toEqual([]);
    expect(host.markOutboxRetry(serverUrl, "missing", { lastError: "nope" })).toBe(false);
    expect(host.removeOutbox(serverUrl, "missing")).toBe(false);
    expect(fs.existsSync(path.join(root, folderForServer(serverUrl)))).toBe(false);

    const pendingRecord = host.enqueueOutbox(serverUrl, {
      clientId: "cid-pending",
      roomId: 3,
      payload: {
        localId: "fail-1",
        clientId: "cid-pending",
        room: 3,
        text: "offline hello",
        accessToken: "must-be-stripped",
      },
      status: "pending",
      lastError: "Waiting for internet…",
    });
    expect(pendingRecord?.status).toBe("pending");
    expect(pendingRecord?.kind).toBe("send_message");
    expect(pendingRecord?.roomId).toBe(3);
    expect(pendingRecord?.lastError).toBe("Waiting for internet…");
    expect(pendingRecord?.payloadJson).not.toContain("must-be-stripped");

    const failedRecord = host.enqueueOutbox(serverUrl, {
      clientId: "cid-failed",
      roomId: 4,
      payload: JSON.stringify({
        localId: "fail-2",
        clientId: "cid-failed",
        room: 4,
        text: "bad request",
        refreshToken: "also-stripped",
      }),
      status: "failed",
      lastError: "Invalid message",
    });
    expect(failedRecord?.status).toBe("failed");
    expect(failedRecord?.lastError).toBe("Invalid message");
    expect(failedRecord?.payloadJson).not.toContain("also-stripped");

    const dbPath = host.dbPathForServer(serverUrl);
    if (process.platform !== "win32") {
      expect(fs.statSync(dbPath).mode & 0o777).toBe(0o600);
    }

    expect(host.listOutbox(serverUrl).map((r) => r.clientId)).toEqual(["cid-pending", "cid-failed"]);
    expect(host.listOutbox(serverUrl, ["pending"]).map((r) => r.clientId)).toEqual(["cid-pending"]);
    expect(host.listOutbox(serverUrl, ["failed"]).map((r) => r.clientId)).toEqual(["cid-failed"]);

    // Close and reopen from disk.
    host.closeAll();
    const reopened = new DesktopMirrorHost(root, { now: () => "2026-12-27T12:05:00.000Z" });
    activeHosts.push(reopened);

    const restored = reopened.listOutbox(`${serverUrl}/`, ["pending", "sending", "failed"]);
    expect(restored.map((r) => r.clientId)).toEqual(["cid-pending", "cid-failed"]);
    expect(restored[0]?.lastError).toBe("Waiting for internet…");
    expect(restored[1]?.status).toBe("failed");
    expect(JSON.parse(restored[0]!.payloadJson)).toMatchObject({ text: "offline hello", room: 3 });

    // markOutboxRetry updates status/error/nextRetryAt and increments attempts.
    expect(
      reopened.markOutboxRetry(serverUrl, "cid-pending", {
        lastError: "Timeout",
        nextAttemptAt: "2026-12-27T12:06:00.000Z",
        status: "failed",
      }),
    ).toBe(true);
    expect(reopened.markOutboxRetry(serverUrl, "does-not-exist", { lastError: "nope" })).toBe(false);
    const afterRetry = reopened.listOutbox(serverUrl, ["failed"]).find((r) => r.clientId === "cid-pending");
    expect(afterRetry?.lastError).toBe("Timeout");
    expect(afterRetry?.nextRetryAt).toBe("2026-12-27T12:06:00.000Z");
    expect(afterRetry?.attempts).toBe(2);

    // removeOutbox deletes row.
    expect(reopened.removeOutbox(serverUrl, "cid-pending")).toBe(true);
    expect(reopened.listOutbox(serverUrl).map((r) => r.clientId)).toEqual(["cid-failed"]);

    // IPC validation & dispatch.
    expect(handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_LIST, null)).toEqual([]);
    expect(handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_LIST, { serverUrl: "file:///bad" })).toEqual([]);
    expect(handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_LIST, { serverUrl, statuses: ["bogus"] })).toEqual([]);
    expect(() => handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE, null)).toThrow();
    expect(() => handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE, { serverUrl, clientId: " ", payload: {} })).toThrow(
      /clientId/,
    );
    expect(() =>
      handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE, { serverUrl, clientId: "x", status: "sending", payload: {} }),
    ).toThrow(/status/);
    expect(() =>
      handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_MARK_RETRY, { serverUrl, clientId: "cid-failed", lastError: 42 }),
    ).toThrow(/lastError/);
    expect(() => handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_REMOVE, { serverUrl, clientId: "" })).toThrow(/clientId/);

    const viaEnqueue = handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE, {
      serverUrl,
      clientId: "cid-ipc",
      roomId: 9,
      payload: { room: 9, text: "via ipc" },
      status: "pending",
    }) as ReturnType<DesktopMirrorHost["enqueueOutbox"]>;
    expect(viaEnqueue?.clientId).toBe("cid-ipc");
    const viaList = handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_LIST, {
      serverUrl,
      statuses: ["pending", "failed"],
    }) as ReturnType<DesktopMirrorHost["listOutbox"]>;
    expect(viaList.map((r) => r.clientId)).toEqual(["cid-failed", "cid-ipc"]);
    expect(
      handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_MARK_RETRY, {
        serverUrl,
        clientId: "cid-ipc",
        lastError: "Retry later",
        status: "pending",
      }),
    ).toBe(true);
    expect(handleMirrorIpc(reopened, IPC_CHANNELS.MIRROR_OUTBOX_REMOVE, { serverUrl, clientId: "cid-ipc" })).toBe(true);

    // clearServer wipes outbox and drops stale generation writes.
    const staleGen = reopened.getGeneration(serverUrl);
    reopened.clearServer(serverUrl);
    expect(reopened.listOutbox(serverUrl)).toEqual([]);
    expect(
      reopened.enqueueOutbox(serverUrl, { clientId: "cid-stale", payload: { text: "stale" } }, { expectedGeneration: staleGen }),
    ).toBeNull();
    expect(fs.existsSync(path.join(root, folderForServer(serverUrl)))).toBe(false);
  });
});
