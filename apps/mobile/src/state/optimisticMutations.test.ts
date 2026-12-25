import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import {
  ApiError,
  type Approval,
  type ApprovalsPage,
  type ChatMsg,
  type GroupInfoResponse,
  type OpenSecondState,
  type RoomNotificationPage,
} from "@/api";
import { createChatStore } from "./chat";
import {
  applyOptimisticMarkReadToState,
  runOptimisticApprovalDecision,
  runOptimisticDecisionResponse,
  runOptimisticMarkRoomRead,
  runOptimisticMessagePin,
  runOptimisticRoomMute,
  runOptimisticRoomStatus,
} from "./optimisticMutations";
import { queryKeys } from "./query";
import { createRoomNotificationsStore } from "./roomNotifications";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeState(overrides: Partial<OpenSecondState> = {}): OpenSecondState {
  return {
    on: true,
    room: 1,
    busy: false,
    unread: true,
    earlier: false,
    rooms: [
      { id: 1, name: "Main", unread: 2, needs: 0, busy: false, active: true, status: "active", project: 10 },
      { id: 2, name: "Launch", unread: 0, needs: 1, busy: false, active: true, status: "active", project: 20 },
    ],
    projects: [
      { id: 10, name: "Core", status: "active", priority: 1, kind: "deliverable", hard: false, open: 1, doneWeek: 0, hoursLeft: 0 },
    ],
    pinned: [],
    approvals: [],
    issues: [],
    working: [],
    needs: { total: 2, approvals: 1, tasks: 1, sessions: 0, later: 0 },
    ...overrides,
  } as unknown as OpenSecondState;
}

describe("optimisticMutations", () => {
  it("pins and unpins messages immediately, reconciles server reply, and rolls back on failure", async () => {
    const queryClient = new QueryClient();
    const pending = deferred<{
      ok: true;
      room: number;
      pinned: { id: number; mine: boolean; at: string; pinnedAt: string; text: string }[];
    }>();
    const chatApi = {
      pinMessage: vi.fn(() => pending.promise),
      unpinMessage: vi.fn(async () => {
        throw new Error("offline");
      }),
      seen: vi.fn(async () => ({})),
    };
    const fakeApi = { chat: chatApi } as unknown as Parameters<typeof runOptimisticMessagePin>[0]["api"];
    const chat = createChatStore(fakeApi as never);
    const msg: ChatMsg = { id: 42, mine: false, text: "Decision memo", time: "10:00", at: "2026-12-25T10:00:00Z" };
    chat.getState().hold(1, [msg]);
    queryClient.setQueryData(queryKeys.state(1), makeState());

    const runPin = runOptimisticMessagePin({ api: fakeApi, queryClient, chat, room: 1, message: msg, pinned: true });
    await vi.waitFor(() => {
      expect(chat.getState().chats[1]?.[0]?.pinned).toBe(true);
    });
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.pinned?.map((p) => p.id)).toEqual([42]);

    pending.resolve({
      ok: true,
      room: 1,
      pinned: [{ id: 42, mine: false, at: "2026-12-25T10:00:00Z", pinnedAt: "2026-12-25T10:00:01Z", text: "Server summary" }],
    });
    expect(await runPin).toBe(true);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.pinned?.[0]?.text).toBe("Server summary");

    const onError = vi.fn();
    expect(await runOptimisticMessagePin({ api: fakeApi, queryClient, chat, room: 1, message: msg, pinned: false, onError })).toBe(false);
    expect(chat.getState().chats[1]?.[0]?.pinned).toBe(true);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.pinned?.map((p) => p.id)).toEqual([42]);
    expect(onError).toHaveBeenCalledWith("offline", expect.any(Error));
  });

  it("updates room archive/pause status optimistically and rolls back on failure", async () => {
    const queryClient = new QueryClient();
    queryClient.setQueryData(queryKeys.state(1), makeState());
    queryClient.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(1), {
      room: 1,
      name: "Main",
      archived: false,
      muted: false,
    } as GroupInfoResponse);

    const pending = deferred<unknown>();
    const failApi = {
      settings: { apply: vi.fn(() => pending.promise) },
      threads: { update: vi.fn(async () => ({})) },
    } as unknown as Parameters<typeof runOptimisticRoomStatus>[0]["api"];
    const onError = vi.fn();

    const task = runOptimisticRoomStatus({ api: failApi, queryClient, roomId: 1, projectId: 10, status: "archived", onError });
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.[0]).toMatchObject({ status: "archived", active: false });
    expect(queryClient.getQueryData<GroupInfoResponse>(queryKeys.groupInfo(1))?.archived).toBe(true);

    pending.reject(new Error("server down"));
    expect(await task).toBe(false);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.[0]).toMatchObject({ status: "active", active: true });
    expect(queryClient.getQueryData<GroupInfoResponse>(queryKeys.groupInfo(1))?.archived).toBe(false);
    expect(onError).toHaveBeenCalledWith("server down", expect.any(Error));
  });

  it("mutes room optimistically across notification store, groupInfo, and state caches with rollback", async () => {
    const queryClient = new QueryClient();
    const roomNotifications = createRoomNotificationsStore();
    queryClient.setQueryData(queryKeys.state(1), makeState());
    queryClient.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(1), {
      room: 1,
      name: "Main",
      archived: false,
      muted: false,
    } as GroupInfoResponse);
    queryClient.setQueryData<RoomNotificationPage>(queryKeys.roomNotifications(1), {
      room: 1,
      notifications: {
        mode: "all",
        mutedUntil: null,
        priority: "normal",
        sound: "default",
        preview: "full",
        customTitle: null,
        icon: null,
      },
      effectiveMode: "all",
      updatedAt: "2026-12-25T09:00:00Z",
    });

    const pending = deferred<RoomNotificationPage>();
    const fakeApi = {
      roomNotifications: { patchRoomNotifications: vi.fn(() => pending.promise) },
    } as unknown as Parameters<typeof runOptimisticRoomMute>[0]["api"];
    const onError = vi.fn();

    const task = runOptimisticRoomMute({ api: fakeApi, queryClient, roomNotifications, room: 1, patch: { mode: "muted" }, onError });
    expect(roomNotifications.getState().byRoom[1]?.mode).toBe("muted");
    expect(queryClient.getQueryData<GroupInfoResponse>(queryKeys.groupInfo(1))?.muted).toBe(true);
    expect(queryClient.getQueryData<RoomNotificationPage>(queryKeys.roomNotifications(1))?.effectiveMode).toBe("muted");

    pending.reject(new Error("timeout"));
    expect(await task).toBe(false);
    expect(roomNotifications.getState().byRoom[1]).toBeUndefined();
    expect(queryClient.getQueryData<GroupInfoResponse>(queryKeys.groupInfo(1))?.muted).toBe(false);
    expect(queryClient.getQueryData<RoomNotificationPage>(queryKeys.roomNotifications(1))?.effectiveMode).toBe("all");
    expect(onError).toHaveBeenCalledWith("timeout", expect.any(Error));
  });

  it("marks a room read optimistically preserving identity when already read, and rolls back on failure", async () => {
    const clean = makeState({
      unread: false,
      rooms: [{ id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true }] as OpenSecondState["rooms"],
    });
    expect(applyOptimisticMarkReadToState(clean, 1)).toBe(clean);

    const queryClient = new QueryClient();
    queryClient.setQueryData(queryKeys.state(1), makeState());
    const pending = deferred<unknown>();
    const fakeApi = { chat: { seen: vi.fn(() => pending.promise) } } as unknown as Parameters<typeof runOptimisticMarkRoomRead>[0]["api"];
    const onError = vi.fn();

    const task = runOptimisticMarkRoomRead({ api: fakeApi, queryClient, room: 1, onError });
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.unread).toBe(false);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.[0]?.unread).toBe(0);

    pending.reject(new Error("network lost"));
    expect(await task).toBe(false);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.unread).toBe(true);
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.[0]?.unread).toBe(2);
    expect(onError).toHaveBeenCalledWith("network lost", expect.any(Error));
  });

  it("updates approvals optimistically across detail, list, and needs count, and rolls back on failure", async () => {
    const queryClient = new QueryClient();
    const approval: Approval = {
      id: 7,
      agent: "main",
      approver: "owner",
      kind: "deploy",
      state: "pending",
      payloadHash: "ab".repeat(32),
      createdAt: "2026-12-25T10:00:00Z",
    } as Approval;
    queryClient.setQueryData(queryKeys.approval(7), approval);
    queryClient.setQueryData<ApprovalsPage>(queryKeys.approvals({}), { approvals: [approval] });
    queryClient.setQueryData(queryKeys.state(1), makeState({ approvals: [approval] }));

    const pending = deferred<Approval>();
    const fakeApi = {
      approvals: { decide: vi.fn(() => pending.promise), withdraw: vi.fn() },
    } as unknown as Parameters<typeof runOptimisticApprovalDecision>[0]["api"];
    const onError = vi.fn();

    const task = runOptimisticApprovalDecision({
      api: fakeApi,
      queryClient,
      id: 7,
      action: { kind: "decide", decision: "approve", payloadHash: approval.payloadHash },
      onError,
    });
    expect(queryClient.getQueryData<Approval>(queryKeys.approval(7))?.state).toBe("approved");
    expect(queryClient.getQueryData<ApprovalsPage>(queryKeys.approvals({}))?.approvals[0]?.state).toBe("approved");
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.needs?.approvals).toBe(0);

    pending.reject(new Error("conflict"));
    expect(await task).toBeNull();
    expect(queryClient.getQueryData<Approval>(queryKeys.approval(7))?.state).toBe("pending");
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.needs?.approvals).toBe(1);
    expect(onError).toHaveBeenCalledTimes(1);
  });

  it("answers decision cards optimistically, falls back on unsupported thread route, and rolls back on failure", async () => {
    const queryClient = new QueryClient();
    const fakeApi = {
      threads: {
        updateWork: vi.fn(async () => {
          throw new ApiError(405, "Method not allowed");
        }),
      },
      settings: { apply: vi.fn(async () => ({ ok: true })) },
    } as unknown as Parameters<typeof runOptimisticDecisionResponse>[0]["api"];
    const chat = createChatStore(fakeApi as never);
    chat.getState().hold(1, [
      {
        id: 100,
        mine: false,
        text: "Pick one",
        time: "10:00",
        at: "2026-12-25T10:00:00Z",
        blocks: [{ kind: "decision", payload: { question: "Pick one", options: ["A", "B"], state: "open", taskId: 55, threadId: 9 } }],
      },
    ]);
    queryClient.setQueryData(
      queryKeys.state(1),
      makeState({
        issues: [{ id: 55, key: "T-55", title: "Pick", status: "waiting", threadRoom: 9 }] as OpenSecondState["issues"],
      }),
    );

    const ok = await runOptimisticDecisionResponse({
      api: fakeApi,
      queryClient,
      chat,
      roomId: 1,
      threadRoom: 9,
      taskId: 55,
      messageId: 100,
      choice: "A",
    });
    expect(ok).toBe(true);
    expect(chat.getState().chats[1]?.[0]?.blocks?.[0]?.payload).toMatchObject({ state: "answered", answeredChoice: "A" });
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.issues?.[0]?.status).toBe("todo");
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.needs?.tasks).toBe(0);

    // Reset and verify rollback on hard failure.
    chat.getState().hold(1, [
      {
        id: 100,
        mine: false,
        text: "Pick one",
        time: "10:00",
        at: "2026-12-25T10:00:00Z",
        blocks: [{ kind: "decision", payload: { question: "Pick one", options: ["A", "B"], state: "open", taskId: 55, threadId: 9 } }],
      },
    ]);
    queryClient.setQueryData(
      queryKeys.state(1),
      makeState({
        issues: [{ id: 55, key: "T-55", title: "Pick", status: "waiting", threadRoom: 9 }] as OpenSecondState["issues"],
      }),
    );
    const failApi = {
      threads: { updateWork: vi.fn(async () => Promise.reject(new Error("boom"))) },
      settings: { apply: vi.fn() },
    } as unknown as Parameters<typeof runOptimisticDecisionResponse>[0]["api"];
    const onError = vi.fn();
    expect(
      await runOptimisticDecisionResponse({
        api: failApi,
        queryClient,
        chat,
        roomId: 1,
        threadRoom: 9,
        taskId: 55,
        messageId: 100,
        choice: "B",
        onError,
      }),
    ).toBe(false);
    expect(chat.getState().chats[1]?.[0]?.blocks?.[0]?.payload).toMatchObject({ state: "open" });
    expect(queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.issues?.[0]?.status).toBe("waiting");
    expect(onError).toHaveBeenCalledWith("boom", expect.any(Error));
  });
});
