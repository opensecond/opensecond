import { QueryClient } from "@tanstack/react-query";
import { createOutboxProcessor, type DiarySaveMutationPayload } from "@opensecond/client-sync/outbox";
import { describe, expect, it, vi } from "vitest";
import type { StateStorage } from "zustand/middleware";
import {
  ApiError,
  ASSISTANT,
  OWNER,
  type Approval,
  type ApprovalsPage,
  type ChatMsg,
  type Note,
  type NoteSave,
  type OpenSecondState,
} from "@/api";
import { emptyDiaryBook as emptyBook, noteOf, refusal, type DiaryBook as Book } from "@opensecond/ext-diary/model";
import { createDiaryStore, type DiaryPersistStorage } from "@opensecond/ext-diary/store";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { fakeApi, json, type Sent } from "@/test/fakes";
import { createChatStore } from "./chat";
import { runOptimisticApprovalDecision, runOptimisticMessagePin } from "./optimisticMutations";
import { queryKeys } from "./query";
import { createSyncQueueStore, LOCAL_UNPAIRED_SERVER_ID, mobileQueueServerId, pendingSyncCount, SYNC_QUEUE_STORAGE_KEY } from "./syncQueue";

function memoryStorage(initial: Record<string, string> = {}): StateStorage & DiaryPersistStorage & { map: Map<string, string> } {
  const map = new Map<string, string>(Object.entries(initial));
  return {
    map,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => {
      map.set(k, v);
    },
    removeItem: (k) => {
      map.delete(k);
    },
  };
}

function makeState(overrides: Partial<OpenSecondState> = {}): OpenSecondState {
  return {
    on: true,
    room: 1,
    busy: false,
    unread: false,
    earlier: false,
    rooms: [{ id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true, status: "active", project: 10 }],
    pinned: [],
    approvals: [],
    issues: [],
    working: [],
    needs: { total: 1, approvals: 1, tasks: 0, sessions: 0, later: 0 },
    ...overrides,
  } as unknown as OpenSecondState;
}

describe("syncQueue SQLite outbox durability and migration", () => {
  it("persists captures across store recreation and flushes FIFO into empty outbox", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const storage = memoryStorage();
    const serverId = mobileQueueServerId("machine:home-1");
    let seq = 0;
    let tick = Date.parse("2026-12-28T06:00:00.000Z");
    let online = false;

    const store1 = createSyncQueueStore({
      storage,
      newId: () => `cap-${++seq}`,
      now: () => new Date((tick += 1000)),
      canFlush: () => online,
      sendTask: async () => undefined,
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: { mirror, getServerId: () => serverId },
    });
    await store1.persist.rehydrate();

    expect(store1.getState().enqueue("task", "   ")).toBeNull();
    store1.getState().enqueue("task", "Ship mobile outbox");
    store1.getState().enqueue("note", "Captured offline");

    // Verify rows live directly in SQLite `outbox` and never write back to AsyncStorage.
    expect(storage.map.has(SYNC_QUEUE_STORAGE_KEY)).toBe(false);
    const sqlRows = mirror.listOutbox(serverId);
    expect(sqlRows.map((row) => `${row.kind}:${row.clientId}`)).toEqual(["create_task:cap-1", "create_note:cap-2"]);

    // Recreate a fresh store instance over the same SQLite mirror without touching AsyncStorage.
    const sent: string[] = [];
    const onSynced = vi.fn();
    const store2 = createSyncQueueStore({
      storage: memoryStorage(),
      newId: () => `cap-${++seq}`,
      now: () => new Date((tick += 1000)),
      canFlush: () => online,
      sendTask: async (title) => {
        sent.push(`task:${title}`);
      },
      sendNote: async (note) => {
        sent.push(`note:${note.uid}:${note.text}`);
      },
      onSynced,
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: { mirror, getServerId: () => serverId },
    });
    expect(store2.getState().items.map((item) => item.id)).toEqual(["cap-1", "cap-2"]);

    online = true;
    const result = await store2.getState().flush();
    expect(result).toEqual({ synced: 2, failed: 0, remaining: 0 });
    expect(sent).toEqual(["task:Ship mobile outbox", "note:cap-2:Captured offline"]);
    expect(mirror.listOutbox(serverId)).toEqual([]);
    expect(store2.getState().items).toEqual([]);
    expect(onSynced).toHaveBeenCalledTimes(2);

    adapter.closeSync();
  });

  it("performs safe idempotent one-time migration from AsyncStorage without duplicates", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const serverId = mobileQueueServerId("machine:migrate");
    const legacyPayload = JSON.stringify({
      version: 1,
      state: {
        items: [
          {
            id: "legacy-1",
            kind: "task",
            text: "Legacy pending task",
            createdAt: "2026-12-27T10:00:00.000Z",
            status: "pending",
            attempts: 0,
          },
          {
            id: "legacy-2",
            kind: "note",
            text: "Legacy failed note",
            createdAt: "2026-12-27T10:01:00.000Z",
            status: "failed",
            attempts: 2,
            lastError: "Rejected by server",
          },
          {
            id: "legacy-3",
            kind: "task",
            text: "Legacy stuck syncing",
            createdAt: "2026-12-27T10:02:00.000Z",
            status: "syncing",
            attempts: 1,
          },
        ],
      },
    });
    const storage = memoryStorage({ [SYNC_QUEUE_STORAGE_KEY]: legacyPayload });
    const finished = vi.fn();

    const store = createSyncQueueStore({
      storage,
      newId: () => "new-id",
      canFlush: () => false,
      sendTask: async () => undefined,
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: { mirror, getServerId: () => serverId },
    });
    store.persist.onFinishHydration(finished);
    await store.persist.rehydrate();

    expect(finished).toHaveBeenCalledOnce();
    expect(storage.map.has(SYNC_QUEUE_STORAGE_KEY)).toBe(false);
    expect(store.getState().items).toEqual([
      {
        id: "legacy-1",
        kind: "task",
        text: "Legacy pending task",
        createdAt: "2026-12-27T10:00:00.000Z",
        status: "pending",
        attempts: 0,
      },
      {
        id: "legacy-2",
        kind: "note",
        text: "Legacy failed note",
        createdAt: "2026-12-27T10:01:00.000Z",
        status: "failed",
        attempts: 2,
        lastError: "Rejected by server",
      },
      {
        id: "legacy-3",
        kind: "task",
        text: "Legacy stuck syncing",
        createdAt: "2026-12-27T10:02:00.000Z",
        status: "pending",
        attempts: 1,
      },
    ]);

    // Re-seeding identical legacy items and re-running migration must produce zero duplicates.
    storage.map.set(SYNC_QUEUE_STORAGE_KEY, legacyPayload);
    await store.persist.rehydrate();
    expect(storage.map.has(SYNC_QUEUE_STORAGE_KEY)).toBe(false);
    expect(mirror.listOutbox(serverId)).toHaveLength(3);
    expect(store.getState().items).toHaveLength(3);

    adapter.closeSync();
  });

  it("drains __local_unpaired__ captures seamlessly after signing in to a server", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    let activeSid: string | null = null;
    let seq = 0;
    let tick = Date.parse("2026-12-28T07:00:00.000Z");
    let online = false;
    const sent: string[] = [];

    const store = createSyncQueueStore({
      storage: memoryStorage(),
      newId: () => `pair-${++seq}`,
      now: () => new Date((tick += 1000)),
      canFlush: () => online,
      sendTask: async (title) => {
        sent.push(`task:${title}`);
      },
      sendNote: async (note) => {
        sent.push(`note:${note.uid}:${note.text}`);
      },
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: {
        mirror,
        getServerId: () => mobileQueueServerId(activeSid),
        unpairedServerId: LOCAL_UNPAIRED_SERVER_ID,
      },
    });
    await store.persist.rehydrate();

    // Capture offline before pairing.
    store.getState().enqueue("task", "Pre-pairing task");
    store.getState().enqueue("note", "Pre-pairing note");
    expect(mirror.listOutbox(LOCAL_UNPAIRED_SERVER_ID)).toHaveLength(2);

    // Pair to a real server and capture one more task.
    activeSid = "machine:home-paired";
    store.getState().enqueue("task", "Post-pairing task");
    expect(mirror.listOutbox(mobileQueueServerId(activeSid))).toHaveLength(1);
    expect(store.getState().items.map((item) => item.id)).toEqual(["pair-1", "pair-2", "pair-3"]);

    online = true;
    const res = await store.getState().flush();
    expect(res).toEqual({ synced: 3, failed: 0, remaining: 0 });
    expect(sent).toEqual(["task:Pre-pairing task", "note:pair-2:Pre-pairing note", "task:Post-pairing task"]);
    expect(mirror.listOutbox(LOCAL_UNPAIRED_SERVER_ID)).toEqual([]);
    expect(mirror.listOutbox(mobileQueueServerId(activeSid))).toEqual([]);

    adapter.closeSync();
  });

  it("tracks pendingSyncCount, retryFailed, and remove directly in SQLite outbox", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const serverId = mobileQueueServerId("machine:counts");
    const outbox = createOutboxProcessor({ mirror, canSend: () => false, execute: () => Promise.resolve() });
    let seq = 0;
    let rejectTask = true;

    const store = createSyncQueueStore({
      storage: memoryStorage(),
      newId: () => `id-${++seq}`,
      canFlush: () => true,
      sendTask: async () => {
        if (rejectTask) throw new ApiError(400, "Bad title");
      },
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: { mirror, outbox, getServerId: () => serverId },
    });
    await store.persist.rehydrate();

    store.getState().enqueue("task", "Will fail");
    await new Promise((resolve) => setTimeout(resolve, 15));
    expect(store.getState().items[0]).toMatchObject({ id: "id-1", status: "failed", lastError: "Bad title" });
    expect(outbox.countPendingMutations(serverId, ["create_note", "create_task"])).toBe(0);

    const bookWithOneDiary: Book = {
      ...emptyBook,
      outbox: {
        "d-1": {
          uid: "d-1",
          who: OWNER,
          day: "2026-12-28",
          at: "2026-12-28T06:00:00Z",
          text: "Diary draft",
          created: "2026-12-28T06:00:00Z",
          updated: "2026-12-28T06:00:00Z",
        },
      },
    };
    expect(pendingSyncCount(store.getState().items, bookWithOneDiary)).toBe(1);

    // Retry failed transitions the SQLite row back to pending and flushes it.
    rejectTask = false;
    expect(await store.getState().retryFailed()).toEqual({ synced: 1, failed: 0, remaining: 0 });
    expect(mirror.listOutbox(serverId)).toEqual([]);

    // Remove deletes from both Zustand and SQLite immediately.
    const removable = createSyncQueueStore({
      storage: memoryStorage(),
      newId: () => "rm-1",
      canFlush: () => false,
      sendTask: async () => undefined,
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
      durableOutbox: { mirror, outbox, getServerId: () => serverId },
    });
    removable.getState().enqueue("note", "Drop me");
    expect(mirror.listOutbox(serverId)).toHaveLength(1);
    removable.getState().remove("rm-1");
    expect(removable.getState().items).toEqual([]);
    expect(mirror.listOutbox(serverId)).toEqual([]);

    outbox.stop();
    adapter.closeSync();
  });
});

describe("diary SQLite outbox mirroring hooks", () => {
  it("mirrors unsent diary edits into SQLite diary_save entries and removes them on sync or permanent refusal", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const outbox = createOutboxProcessor({ mirror, canSend: () => false, execute: () => Promise.resolve() });
    const partition = mobileQueueServerId("machine:diary");
    const { server, api } = fakeApi();
    const held = new Map<string, Note>();
    let mode: "offline" | "ok" | "refuse" = "offline";

    server.on("POST", "/api/notes", (req: Sent) => {
      const send = req.body as NoteSave;
      if (mode === "offline") return json(503, { error: "down" });
      if (mode === "refuse") return json(400, { ok: false, error: "Too noisy" });
      const note: Note = {
        uid: send.uid,
        who: OWNER,
        day: "2026-12-28",
        at: send.at ?? "2026-12-28T06:00:00.000Z",
        text: send.text,
        created: send.at ?? "",
        updated: send.at ?? "",
      };
      held.set(note.uid, note);
      return json(200, { ok: true, note });
    });
    server.on("GET", "/api/notes", () => json(200, { notes: [...held.values()] }));

    let ids = 0;
    const storage = memoryStorage();
    const makeDiary = () =>
      createDiaryStore({
        notes: api.notes,
        storage,
        newId: () => `diary-${++ids}`,
        now: () => new Date("2026-12-28T06:00:00.000Z"),
        setTimer: () => 0,
        clearTimer: () => undefined,
        onOutboxUpsert: (note) => {
          const payload: DiarySaveMutationPayload = { uid: note.uid, text: note.text, updatedAt: note.updated || note.at };
          outbox.enqueueMutation(partition, "diary_save", payload, { clientId: `diary:${note.uid}`, targetId: note.uid });
        },
        onOutboxRemove: (uid) => {
          outbox.removeMutation(partition, `diary:${uid}`);
        },
      });

    const store = makeDiary();
    store.getState().save("First draft");
    await store.getState().sync();
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toMatchObject([
      { clientId: "diary:diary-1", kind: "diary_save", payload: { uid: "diary-1", text: "First draft" } },
    ]);

    // Editing updates the mirrored SQLite entry in place.
    store.getState().save("Edited draft", "diary-1");
    await store.getState().sync();
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toMatchObject([
      { clientId: "diary:diary-1", kind: "diary_save", payload: { uid: "diary-1", text: "Edited draft" } },
    ]);

    // Rehydrating onto a fresh store mirrors pre-existing outbox entries into SQLite.
    mirror.removeOutbox(partition, "diary:diary-1");
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toEqual([]);
    const rehydrated = makeDiary();
    await rehydrated.persist.rehydrate();
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toMatchObject([
      { clientId: "diary:diary-1", kind: "diary_save", payload: { uid: "diary-1", text: "Edited draft" } },
    ]);

    // Successful sync removes the SQLite diary_save row.
    mode = "ok";
    await store.getState().sync();
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toEqual([]);

    // Permanent 400 refusal removes the SQLite diary_save row while preserving the refused note in Book.
    mode = "refuse";
    store.getState().save("Refused note");
    await store.getState().sync();
    expect(outbox.listPendingMutations(partition, ["diary_save"])).toEqual([]);
    expect(noteOf(store.getState().book, "diary-3")?.text).toBe("Refused note");
    expect(refusal(store.getState().book, "diary-3")).toBe("Too noisy");

    // Keep ASSISTANT import unused warning clear by checking empty assistant book entry compatibility.
    expect(ASSISTANT).toBe("assistant");
    outbox.stop();
    adapter.closeSync();
  });
});

describe("optimisticMutations enqueueOfflineRetry", () => {
  it("queues retryable pin errors without rolling back, and rolls back on permanent errors or when omitted", async () => {
    const queryClient = new QueryClient();
    const msg: ChatMsg = { id: 42, mine: false, text: "Pin me", time: "10:00", at: "2026-12-28T06:00:00Z" };
    let failure: unknown = new ApiError(0, "offline");
    const fakeApi = {
      chat: {
        pinMessage: vi.fn(async () => Promise.reject(failure)),
        unpinMessage: vi.fn(async () => Promise.reject(failure)),
      },
    } as unknown as Parameters<typeof runOptimisticMessagePin>[0]["api"];
    const chat = createChatStore(fakeApi as never);
    chat.getState().hold(1, [msg]);
    queryClient.setQueryData(queryKeys.state(1), makeState());

    const enqueueOfflineRetry = vi.fn();
    const onError = vi.fn();
    const ok = await runOptimisticMessagePin({
      api: fakeApi,
      queryClient,
      chat,
      room: 1,
      message: msg,
      pinned: true,
      onError,
      enqueueOfflineRetry,
    });
    expect(ok).toBe(true);
    expect(enqueueOfflineRetry).toHaveBeenCalledWith({ roomId: 1, messageId: 42, pinned: true }, failure);
    expect(chat.getState().chats[1]?.[0]?.pinned).toBe(true);
    expect(onError).not.toHaveBeenCalled();

    // Permanent 400 error bypasses offline retry and rolls back immediately.
    enqueueOfflineRetry.mockClear();
    chat.getState().setPinned(1, 42, false);
    queryClient.setQueryData(queryKeys.state(1), makeState());
    failure = new ApiError(400, "invalid");
    expect(
      await runOptimisticMessagePin({ api: fakeApi, queryClient, chat, room: 1, message: msg, pinned: true, onError, enqueueOfflineRetry }),
    ).toBe(false);
    expect(enqueueOfflineRetry).not.toHaveBeenCalled();
    expect(chat.getState().chats[1]?.[0]?.pinned).toBe(false);
    expect(onError).toHaveBeenCalledTimes(1);

    // Omitting enqueueOfflineRetry preserves immediate rollback on retryable errors.
    onError.mockClear();
    failure = new ApiError(503, "server busy");
    expect(await runOptimisticMessagePin({ api: fakeApi, queryClient, chat, room: 1, message: msg, pinned: true, onError })).toBe(false);
    expect(chat.getState().chats[1]?.[0]?.pinned).toBe(false);
    expect(onError).toHaveBeenCalledTimes(1);
  });

  it("queues retryable approval decisions without rolling back, and rolls back on permanent errors or when omitted", async () => {
    const queryClient = new QueryClient();
    const approval: Approval = {
      id: 7,
      agent: "main",
      approver: "owner",
      kind: "deploy",
      state: "pending",
      payloadHash: "ab".repeat(32),
      createdAt: "2026-12-28T06:00:00Z",
    } as Approval;
    let failure: unknown = new ApiError(503, "unavailable");
    const fakeApi = {
      approvals: {
        decide: vi.fn(async () => Promise.reject(failure)),
        withdraw: vi.fn(async () => Promise.reject(failure)),
      },
    } as unknown as Parameters<typeof runOptimisticApprovalDecision>[0]["api"];

    const resetCaches = () => {
      queryClient.setQueryData(queryKeys.approval(7), approval);
      queryClient.setQueryData<ApprovalsPage>(queryKeys.approvals({}), { approvals: [approval] });
      queryClient.setQueryData(queryKeys.state(1), makeState({ approvals: [approval] }));
    };

    resetCaches();
    const enqueueOfflineRetry = vi.fn();
    const onError = vi.fn();
    const res = await runOptimisticApprovalDecision({
      api: fakeApi,
      queryClient,
      id: 7,
      action: { kind: "decide", decision: "approve", payloadHash: approval.payloadHash },
      onError,
      enqueueOfflineRetry,
    });
    expect(res).toBeNull();
    expect(enqueueOfflineRetry).toHaveBeenCalledWith({ approvalId: 7, decision: "approve" }, failure);
    expect(queryClient.getQueryData<Approval>(queryKeys.approval(7))?.state).toBe("approved");
    expect(onError).not.toHaveBeenCalled();

    // Permanent 409 conflict bypasses enqueueOfflineRetry and rolls back.
    resetCaches();
    enqueueOfflineRetry.mockClear();
    failure = new ApiError(409, "stale");
    await runOptimisticApprovalDecision({
      api: fakeApi,
      queryClient,
      id: 7,
      action: { kind: "decide", decision: "approve", payloadHash: approval.payloadHash },
      onError,
      enqueueOfflineRetry,
    });
    expect(enqueueOfflineRetry).not.toHaveBeenCalled();
    expect(queryClient.getQueryData<Approval>(queryKeys.approval(7))?.state).toBe("pending");
    expect(onError).toHaveBeenCalledTimes(1);

    // Omitting enqueueOfflineRetry preserves immediate rollback on retryable errors.
    resetCaches();
    onError.mockClear();
    failure = new ApiError(0, "offline");
    await runOptimisticApprovalDecision({
      api: fakeApi,
      queryClient,
      id: 7,
      action: { kind: "decide", decision: "reject", payloadHash: approval.payloadHash },
      onError,
    });
    expect(queryClient.getQueryData<Approval>(queryKeys.approval(7))?.state).toBe("pending");
    expect(onError).toHaveBeenCalledTimes(1);
  });
});
