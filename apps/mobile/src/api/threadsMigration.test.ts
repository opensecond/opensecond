import { describe, expect, it, vi } from "vitest";
import { ASSISTANT, taskKey, type ThreadDetail } from "@/api";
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

describe("Mobile canonical /api/threads migrations", () => {
  it("hydrates fetchThreadDetail via /api/threads/task:{id} or /api/threads/{roomId} and handles unsupported routes cleanly", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/threads/task%3A15", () => json(200, makeDetail()));
    const byTask = await fetchThreadDetail(null, 15, undefined, api);
    expect(byTask.detail?.id).toBe(42);
    expect(byTask.taskPage).toMatchObject({ id: 15, title: "Ship Wave 5", threadRoom: 42, spaceId: 1 });

    server.on("GET", "/api/threads/42", () => json(200, makeDetail()));
    const byRoom = await fetchThreadDetail(42, 15, undefined, api);
    expect(byRoom.detail?.id).toBe(42);
    expect(server.to("/api/threads/42")).toHaveLength(1);

    for (const status of [404, 405, 501]) {
      const older = fakeApi();
      older.server.on("GET", "/api/threads/task%3A15", () => json(status, { error: "unsupported" }));
      const result = await fetchThreadDetail(null, 15, undefined, older.api);
      expect(result.detail).toBeNull();
      expect(result.taskPage).toBeUndefined();
    }
  });

  it("hydrates fetchTaskPage via canonical /api/threads/task:{id}", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/threads/task%3A15", () => json(200, makeDetail()));
    await expect(fetchTaskPage(15, undefined, api)).resolves.toMatchObject({ id: 15, title: "Ship Wave 5", threadRoom: 42 });
  });
});
