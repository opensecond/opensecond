import { describe, expect, it, vi } from "vitest";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createAppGroupPreHydrationStorage } from "./expoPushPreHydrationStorage";
import {
  DEFAULT_APP_GROUP_ID,
  drainPushPreHydration,
  ingestPreHydrationJsonlSync,
  parsePreHydrationJsonl,
  parsePreHydrationRecord,
  PREHYDRATION_MAX_TEXT_CHARS,
  PREHYDRATION_RELATIVE_PATH,
  PREHYDRATION_SCHEMA_VERSION,
  serializePreHydrationJsonl,
  toMirrorChatMsg,
  utf8ByteLength,
  type PreHydrationMirrorTarget,
  type PreHydrationStorageAdapter,
} from "./pushPreHydration";

vi.mock("expo-constants", () => ({ default: { expoConfig: null } }));
vi.mock("expo-file-system", () => ({ Directory: class {}, File: class {}, Paths: { appleSharedContainers: {} } }));
vi.mock("react-native", () => ({ Platform: { OS: "ios" } }));

function createMemoryPreHydrationStorage(initial: string | null) {
  let value = initial;
  const storage: PreHydrationStorageAdapter = {
    read: vi.fn(() => Promise.resolve(value)),
    write: vi.fn((contents: string) => {
      value = contents;
      return Promise.resolve();
    }),
    clear: vi.fn(() => {
      value = null;
      return Promise.resolve();
    }),
  };
  return {
    storage,
    getValue: () => value,
  };
}

describe("pushPreHydration", () => {
  it("exposes expected App Group path and schema constants and computes UTF-8 byte lengths accurately", () => {
    expect(DEFAULT_APP_GROUP_ID).toBe("group.ai.opensecond.mobile");
    expect(PREHYDRATION_RELATIVE_PATH).toBe("prehydration/pending-messages.jsonl");
    expect(PREHYDRATION_SCHEMA_VERSION).toBe(1);
    expect(utf8ByteLength("abc")).toBe(3);
    expect(utf8ByteLength("é")).toBe(2);
    expect(utf8ByteLength("🚀")).toBe(4);
  });

  it("validates records strictly and strips unknown or secret-bearing fields", () => {
    const valid = parsePreHydrationRecord({
      schemaVersion: 1,
      serverId: "srv-1",
      roomId: "12",
      messageId: 345,
      text: "Hello from push",
      createdAt: "2026-12-25T10:00:00.000Z",
      senderKind: "assistant",
      authorAgentId: "planner",
      authorName: "Planner",
      clientId: "cli-9",
      roomName: "Deployments",
      isGuestAuthored: true,
      accessToken: "must-be-dropped",
      refreshToken: "must-be-dropped",
      nested: { secret: true },
    });
    expect(valid).toEqual({
      schemaVersion: 1,
      serverId: "srv-1",
      roomId: 12,
      messageId: 345,
      text: "Hello from push",
      createdAt: "2026-12-25T10:00:00.000Z",
      senderKind: "assistant",
      authorAgentId: "planner",
      authorName: "Planner",
      clientId: "cli-9",
      roomName: "Deployments",
      isGuestAuthored: true,
    });
    expect(valid).not.toHaveProperty("accessToken");
    expect(valid).not.toHaveProperty("refreshToken");

    // Reject invalid schema versions, IDs, timestamps, sender kinds, and non-string text.
    expect(parsePreHydrationRecord({ schemaVersion: 2, serverId: "s", roomId: 1, messageId: 1, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "", roomId: 1, messageId: 1, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "bad\nid", roomId: 1, messageId: 1, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 0, messageId: 1, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1.5, messageId: 1, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: -5, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: Number.NaN, text: "x" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: 1, text: 42 })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: 1, text: "x", createdAt: "not-a-date" })).toBeNull();
    expect(parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: 1, text: "x", senderKind: "system" })).toBeNull();
  });

  it("deduplicates by (serverId, roomId, messageId), tolerates corrupt lines, and enforces size/record caps", () => {
    const longText = "a".repeat(PREHYDRATION_MAX_TEXT_CHARS + 100);
    const truncated = parsePreHydrationRecord({ serverId: "s", roomId: 1, messageId: 9, text: longText });
    expect(truncated?.text.length).toBe(PREHYDRATION_MAX_TEXT_CHARS);

    const jsonl = [
      JSON.stringify({ schemaVersion: 1, serverId: "s1", roomId: 5, messageId: 10, text: "old", createdAt: "2026-12-25T10:00:00Z" }),
      "{corrupt json",
      JSON.stringify({ schemaVersion: 1, serverId: "s1", roomId: 5, messageId: 11, text: "ok", createdAt: "2026-12-25T10:00:01Z" }),
      JSON.stringify({
        schemaVersion: 1,
        serverId: "s1",
        roomId: 5,
        messageId: 12,
        text: "x".repeat(400),
        createdAt: "2026-12-25T10:00:02Z",
      }),
      JSON.stringify({ schemaVersion: 1, serverId: "s1", roomId: 5, messageId: 10, text: "new", createdAt: "2026-12-25T10:00:03Z" }),
      JSON.stringify({ schemaVersion: 1, serverId: "s1", roomId: 5, messageId: 13, text: "latest", createdAt: "2026-12-25T10:00:04Z" }),
      '{"schemaVersion":1,"serverId":"s1","truncated',
    ].join("\n");

    const parsed = parsePreHydrationJsonl(jsonl, { maxLineBytes: 256, maxRecords: 2 });
    expect(parsed.invalidCount).toBe(2);
    expect(parsed.deduplicatedCount).toBe(1);
    expect(parsed.droppedOversizedCount).toBe(1);
    expect(parsed.droppedByCapCount).toBe(1);
    expect(parsed.records.map((r) => [r.messageId, r.text])).toEqual([
      [10, "new"],
      [13, "latest"],
    ]);

    const bigFile = Array.from({ length: 10 }, (_, idx) =>
      JSON.stringify({ schemaVersion: 1, serverId: "s1", roomId: 1, messageId: idx + 1, text: "payload-" + "x".repeat(40) }),
    ).join("\n");
    const boundedFile = parsePreHydrationJsonl(bigFile, { maxFileBytes: 280 });
    expect(boundedFile.droppedOversizedCount).toBeGreaterThan(0);
    expect(boundedFile.records[boundedFile.records.length - 1]?.messageId).toBe(10);
  });

  it("ingests staged records synchronously into SQLite mirror.upsertMessages sorted by messageId", () => {
    const mirror = createMirrorDb(createNodeSqliteAdapter());
    const jsonl = serializePreHydrationJsonl([
      {
        schemaVersion: 1,
        serverId: "srv-alpha",
        roomId: 7,
        messageId: 102,
        text: "Second message",
        createdAt: "2026-12-25T10:02:00.000Z",
        senderKind: "owner",
        clientId: "c-102",
      },
      {
        schemaVersion: 1,
        serverId: "srv-alpha",
        roomId: 7,
        messageId: 101,
        text: "First message",
        createdAt: "2026-12-25T10:01:00.000Z",
        senderKind: "assistant",
        authorAgentId: "agent-1",
        authorName: "Builder",
        isGuestAuthored: true,
      },
      {
        schemaVersion: 1,
        serverId: "srv-beta",
        roomId: 9,
        messageId: 201,
        text: "Other server message",
        createdAt: "2026-12-25T10:03:00.000Z",
        senderKind: "event",
      },
    ]);

    const result = ingestPreHydrationJsonlSync(jsonl, mirror, { serverId: "srv-alpha" });
    expect(result.ingestedCount).toBe(2);
    expect(result.roomsUpdated).toBe(1);
    expect(result.remainingRecords).toHaveLength(1);
    expect(result.remainingRecords[0]?.serverId).toBe("srv-beta");

    const rows = mirror.listMessages("srv-alpha", 7, 10);
    expect(rows.map((m) => m.id)).toEqual([101, 102]);
    expect(rows[0]).toMatchObject({
      id: 101,
      text: "First message",
      at: "2026-12-25T10:01:00.000Z",
      mine: false,
      senderKind: "assistant",
      authorAgentId: "agent-1",
      authorName: "Builder",
      isGuestAuthored: true,
    });
    expect(rows[1]).toMatchObject({
      id: 102,
      text: "Second message",
      at: "2026-12-25T10:02:00.000Z",
      mine: true,
      senderKind: "owner",
      clientId: "c-102",
    });
    expect(mirror.listMessages("srv-beta", 9, 10)).toEqual([]);

    const eventMsg = toMirrorChatMsg(result.remainingRecords[0]!);
    expect(eventMsg).toMatchObject({ id: 201, event: true, mine: false, senderKind: "event" });
  });

  it("drains safely: clears queue after success, preserves other servers, preserves on upsert error, and survives clear error", async () => {
    const mirror = createMirrorDb(createNodeSqliteAdapter());
    const multiServer = serializePreHydrationJsonl([
      {
        schemaVersion: 1,
        serverId: "srv-a",
        roomId: 1,
        messageId: 50,
        text: "A",
        createdAt: "2026-12-25T11:00:00.000Z",
        senderKind: "assistant",
      },
      {
        schemaVersion: 1,
        serverId: "srv-b",
        roomId: 2,
        messageId: 60,
        text: "B",
        createdAt: "2026-12-25T11:01:00.000Z",
        senderKind: "assistant",
      },
    ]);

    // Single-server drain rewrites remaining records for srv-b.
    const box = createMemoryPreHydrationStorage(multiServer);
    const partial = await drainPushPreHydration({ storage: box.storage, mirror, serverId: "srv-a" });
    expect(partial.ingestedCount).toBe(1);
    expect(partial.cleared).toBe(true);
    expect(box.storage.clear).not.toHaveBeenCalled();
    expect(box.storage.write).toHaveBeenCalledTimes(1);
    expect(box.getValue()).toContain("srv-b");
    expect(box.getValue()).not.toContain("srv-a");

    // Second drain finishes srv-b and clears the queue file.
    const finished = await drainPushPreHydration({ storage: box.storage, mirror, serverId: "srv-b" });
    expect(finished.ingestedCount).toBe(1);
    expect(finished.cleared).toBe(true);
    expect(box.storage.clear).toHaveBeenCalledTimes(1);
    expect(box.getValue()).toBeNull();

    // Corrupt-only queue is cleared without crashing.
    const corrupt = createMemoryPreHydrationStorage("{not-json\n");
    const corruptRes = await drainPushPreHydration({ storage: corrupt.storage, mirror });
    expect(corruptRes.ingestedCount).toBe(0);
    expect(corruptRes.invalidCount).toBe(1);
    expect(corruptRes.cleared).toBe(true);
    expect(corrupt.storage.clear).toHaveBeenCalledTimes(1);

    // If mirror.upsertMessages throws, storage is NOT cleared.
    const failingStorage = createMemoryPreHydrationStorage(multiServer);
    const failingMirror: PreHydrationMirrorTarget = {
      upsertMessages: () => {
        throw new Error("sqlite busy");
      },
    };
    await expect(drainPushPreHydration({ storage: failingStorage.storage, mirror: failingMirror })).rejects.toThrow(/sqlite busy/);
    expect(failingStorage.storage.clear).not.toHaveBeenCalled();
    expect(failingStorage.storage.write).not.toHaveBeenCalled();

    // If storage.clear throws after upsert succeeded, error is reported and hydrated counts stay intact.
    const clearFailStorage: PreHydrationStorageAdapter = {
      read: () =>
        Promise.resolve(
          JSON.stringify({
            schemaVersion: 1,
            serverId: "srv-c",
            roomId: 3,
            messageId: 70,
            text: "Survives clear error",
            createdAt: "2026-12-25T11:02:00.000Z",
          }),
        ),
      clear: () => Promise.reject(new Error("fs error")),
    };
    const onError = vi.fn();
    const resilient = await drainPushPreHydration({ storage: clearFailStorage, mirror, onError });
    expect(resilient.ingestedCount).toBe(1);
    expect(resilient.cleared).toBe(false);
    expect(onError).toHaveBeenCalledTimes(1);
    expect(mirror.listMessages("srv-c", 3, 10)).toHaveLength(1);
  });

  it("returns sorted updatedRoomIds and handles App Group storage safely across iOS, missing containers, and non-iOS", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const jsonl = [
      JSON.stringify({ schemaVersion: 1, serverId: "srv-g", roomId: 9, messageId: 1, text: "B", createdAt: "2026-12-25T11:00:00.000Z" }),
      JSON.stringify({ schemaVersion: 1, serverId: "srv-g", roomId: 3, messageId: 2, text: "A", createdAt: "2026-12-25T11:00:01.000Z" }),
    ].join("\n");

    let stored: string | null = jsonl;
    const files = new Map<string, string>();
    const iosStorage = createAppGroupPreHydrationStorage({
      isIos: true,
      appGroupIds: ["group.ai.opensecond.mobile"],
      getSharedContainers: () => ({ "group.ai.opensecond.mobile": { uri: "file:///group/" } }),
      createFile: (_container, segments) => {
        const key = segments.join("/");
        return {
          get exists() {
            return files.has(key);
          },
          text: () => Promise.resolve(files.get(key) ?? ""),
          create: () => undefined,
          write: (contents: string) => {
            files.set(key, contents);
          },
          delete: () => {
            files.delete(key);
          },
        };
      },
    });
    await iosStorage.write?.(stored);
    const result = await drainPushPreHydration({ storage: iosStorage, mirror, serverId: "srv-g" });
    expect(result.updatedRoomIds).toEqual([3, 9]);
    expect(result.cleared).toBe(true);
    expect(await iosStorage.read()).toBeNull();
    stored = null;
    expect(stored).toBeNull();

    const androidStorage = createAppGroupPreHydrationStorage({
      isIos: false,
      appGroupIds: ["group.ai.opensecond.mobile"],
      getSharedContainers: () => {
        throw new Error("should not be called");
      },
      createFile: () => {
        throw new Error("should not be called");
      },
    });
    expect(await androidStorage.read()).toBeNull();
    await androidStorage.write?.("ignored");
    await androidStorage.clear();

    const missingContainerStorage = createAppGroupPreHydrationStorage({
      isIos: true,
      appGroupIds: ["group.ai.opensecond.mobile"],
      getSharedContainers: () => ({}),
      createFile: () => {
        throw new Error("should not be called");
      },
    });
    expect(await missingContainerStorage.read()).toBeNull();
    adapter.closeSync();
  });
});
