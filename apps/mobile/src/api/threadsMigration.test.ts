import { describe, expect, it, vi } from "vitest";
import { ASSISTANT, taskKey, type SendThreadMessageReply, type TaskPage, type ThreadDetail } from "@/api";
import { fetchTaskPage, fetchThreadDetail } from "@/state/queries";
import { fakeApi, json } from "@/test/fakes";

vi.mock("react-native", () => ({
  AppState: { currentState: "active" },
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

vi.mock("@/services", () => ({
  api: {},
  chatStore: { getState: () => ({}) },
  connectionStore: { getState: () => ({}) },
  diaryStore: { getState: () => ({}) },
  liveStore: { getState: () => ({}) },
  prefsStore: { getState: () => ({}) },
  roomNotificationsStore: { getState: () => ({}) },
  sessionStore: { getState: () => ({}) },
  stateSnapshot: {},
  talkStore: { getState: () => ({}) },
  themeStore: { getState: () => ({}) },
  serverKey: () => "test",
}));

function makeDetail(overrides: Partial<ThreadDetail> = {}): ThreadDetail {
  return {
    id: 42,
    handle: "thread-42",
    title: "Ship Wave 5",
    spaceId: 1,
    channelId: 2,
    status: "active",
    activity: "thinking",
    threadGroup: "working",
    threadState: "running",
    surface: "home_direct",
    statusLabel: "Working",
    statusSummary: "Migrating clients",
    createdAt: "2026-12-22T10:00:00Z",
    updatedAt: "2026-12-22T10:05:00Z",
    messages: [],
    earlier: false,
    work: {
      taskId: 15,
      key: taskKey(15),
      owner: ASSISTANT,
      taskStatus: "working",
      priority: 1,
      today: true,
    },
    ...overrides,
  };
}

function makeMessageReply(overrides: Partial<SendThreadMessageReply> = {}): SendThreadMessageReply {
  return {
    ok: true,
    threadId: 42,
    delivery: "worker",
    queued: false,
    started: true,
    status: "active",
    activity: "thinking",
    ...overrides,
  };
}

const legacyTaskPage: TaskPage = {
  id: 15,
  key: taskKey(15),
  title: "Legacy task",
  owner: ASSISTANT,
  status: "working",
  priority: 1,
  today: true,
  updated: "2026-12-22T10:05:00Z",
  history: [],
  subtasks: [],
  findings: [],
  links: [],
  runs: [],
  sessions: [],
};

describe("Mobile canonical /api/threads migrations", () => {
  it("routes api.tasks.message to POST /api/threads/task:{id}/messages and maps delivery", async () => {
    const { server, api } = fakeApi();
    const path = "/api/threads/task%3A4/messages";
    server.on("POST", path, () => json(200, makeMessageReply({ delivery: "worker" })));
    await expect(api.tasks.message(4, { text: "Keep going", files: [] })).resolves.toEqual({ ok: true, to: "worker" });
    expect(server.to(path)[0]?.body).toEqual({ text: "Keep going", files: [] });
    expect(server.to("/api/tasks/4/message")).toHaveLength(0);

    server.on("POST", path, () => json(200, makeMessageReply({ delivery: "runner_session", sessionId: "r-9" })));
    await expect(api.tasks.message(4, { text: "Status?", files: [] })).resolves.toEqual({ ok: true, to: "session", session: "r-9" });

    server.on("POST", path, () => json(200, makeMessageReply({ delivery: "queued", queued: true, started: false })));
    await expect(api.tasks.message(4, { text: "Next", files: [] })).resolves.toEqual({ ok: true, to: ASSISTANT, queued: true });
  });

  it("uses roomId directly for api.tasks.message when supplied", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/threads/42/messages", () => json(200, makeMessageReply({ delivery: "room_turn" })));
    await expect(api.tasks.message(4, { text: "Hi", files: [] }, 42)).resolves.toEqual({ ok: true, to: ASSISTANT });
    expect(server.to("/api/threads/42/messages")[0]?.body).toEqual({ text: "Hi", files: [] });
  });

  it("falls back api.tasks.message on 404/405/501 and does not fall back on 400", async () => {
    for (const status of [404, 405, 501]) {
      const { server, api } = fakeApi();
      server.on("POST", "/api/threads/task%3A4/messages", () => json(status, { error: "missing" }));
      server.on("POST", "/api/tasks/4/message", () => json(200, { ok: true, to: "worker" }));
      await expect(api.tasks.message(4, { text: "Fallback", files: [] })).resolves.toEqual({ ok: true, to: "worker" });
      expect(server.to("/api/tasks/4/message")).toHaveLength(1);
    }

    const { server, api } = fakeApi();
    server.on("POST", "/api/threads/task%3A4/messages", () => json(400, { error: "empty" }));
    await expect(api.tasks.message(4, { text: "", files: [] })).rejects.toMatchObject({ status: 400 });
    expect(server.to("/api/tasks/4/message")).toHaveLength(0);
  });

  it("hydrates fetchThreadDetail via /api/threads/task:{id} or /api/threads/{roomId} with legacy fallback", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/threads/task%3A15", () => json(200, makeDetail()));
    const byTask = await fetchThreadDetail(null, 15, undefined, api);
    expect(byTask.detail?.id).toBe(42);
    expect(byTask.taskPage).toMatchObject({ id: 15, title: "Ship Wave 5", threadRoom: 42, spaceId: 1 });
    expect(server.to("/api/tasks/15")).toHaveLength(0);

    server.on("GET", "/api/threads/42", () => json(200, makeDetail()));
    const byRoom = await fetchThreadDetail(42, 15, undefined, api);
    expect(byRoom.detail?.id).toBe(42);
    expect(server.to("/api/threads/42")).toHaveLength(1);

    for (const status of [404, 405, 501]) {
      const older = fakeApi();
      older.server.on("GET", "/api/threads/task%3A15", () => json(status, { error: "unsupported" }));
      older.server.on("GET", "/api/tasks/15", () => json(200, legacyTaskPage));
      const result = await fetchThreadDetail(null, 15, undefined, older.api);
      expect(result.detail).toBeNull();
      expect(result.taskPage?.title).toBe("Legacy task");
    }
  });

  it("hydrates fetchTaskPage via /api/threads/task:{id} with legacy fallback on 404/405/501", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/threads/task%3A15", () => json(200, makeDetail()));
    await expect(fetchTaskPage(15, undefined, api)).resolves.toMatchObject({ id: 15, title: "Ship Wave 5", threadRoom: 42 });
    expect(server.to("/api/tasks/15")).toHaveLength(0);

    for (const status of [404, 405, 501]) {
      const older = fakeApi();
      older.server.on("GET", "/api/threads/task%3A15", () => json(status, { error: "unsupported" }));
      older.server.on("GET", "/api/tasks/15", () => json(200, legacyTaskPage));
      await expect(fetchTaskPage(15, undefined, older.api)).resolves.toMatchObject({ id: 15, title: "Legacy task" });
    }
  });
});
