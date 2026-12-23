import { describe, expect, it } from "vitest";
import { ASSISTANT, TASK_PATH, taskKey, type Issue, type ThreadDetail } from "@/api";
import { fakeApi, json } from "@/test/fakes";
import { newTitle, renameFailure } from "./rename";

const task: Issue = { id: 4, key: taskKey(4), title: "Bake rye", owner: ASSISTANT, status: "todo", priority: 0, today: false, updated: "" };

function threadDetail(overrides: Partial<ThreadDetail> = {}): ThreadDetail {
  return {
    id: 42,
    handle: "thread-42",
    title: "Bake rye",
    spaceId: 1,
    channelId: 2,
    status: "active",
    activity: "idle",
    threadGroup: "idle",
    threadState: "ready",
    surface: "home_direct",
    statusLabel: "Ready",
    statusSummary: "Ready",
    createdAt: "2026-12-22T10:00:00Z",
    updatedAt: "2026-12-22T10:05:00Z",
    messages: [],
    earlier: false,
    work: {
      taskId: 4,
      key: taskKey(4),
      owner: ASSISTANT,
      taskStatus: "todo",
      priority: 0,
      today: false,
    },
    ...overrides,
  };
}

describe("Rename", () => {
  it("sends the title typed, trimmed, unless it is the task's", () => {
    expect(newTitle("Bake", "  Bake rye ")).toBe("Bake rye");
    expect(newTitle("Bake", " Bake ")).toBeNull();
    expect(newTitle("Bake", "   ")).toBe("");
  });

  it("patches canonical /api/threads/task:{id} with the title and projects ThreadDetail back to Issue", async () => {
    const { server, api } = fakeApi();
    const canonicalPath = "/api/threads/task%3A4";
    server.on("PATCH", canonicalPath, () => json(200, threadDetail()));
    await expect(api.tasks.rename(4, "Bake rye")).resolves.toMatchObject({ id: 4, title: "Bake rye", threadRoom: 42 });
    expect(server.to(canonicalPath)[0]?.body).toEqual({ title: "Bake rye" });
    expect(server.to(`${TASK_PATH}4`)).toHaveLength(0);
  });

  it("uses the bounded room id when supplied", async () => {
    const { server, api } = fakeApi();
    server.on("PATCH", "/api/threads/42", () => json(200, threadDetail({ title: "Bake sourdough" })));
    await expect(api.tasks.rename(4, "Bake sourdough", 42)).resolves.toMatchObject({ id: 4, title: "Bake sourdough", threadRoom: 42 });
    expect(server.to("/api/threads/42")[0]?.body).toEqual({ title: "Bake sourdough" });
  });

  it("falls back to PATCH /api/tasks/{id} on 404, 405, and 501 from older servers", async () => {
    for (const status of [404, 405, 501]) {
      const { server, api } = fakeApi();
      server.on("PATCH", "/api/threads/task%3A4", () => json(status, { ok: false, error: "not available" }));
      server.on("PATCH", `${TASK_PATH}4`, () => json(200, task));
      await expect(api.tasks.rename(4, "Bake rye")).resolves.toMatchObject({ id: 4, title: "Bake rye" });
      expect(server.to("/api/threads/task%3A4")).toHaveLength(1);
      expect(server.to(`${TASK_PATH}4`)).toHaveLength(1);
    }
  });

  it("says the server's reason when it refuses: 400 stays on canonical route, 404 propagates after fallback", async () => {
    const { server, api } = fakeApi();
    server.on("PATCH", "/api/threads/task%3A4", () => json(400, { ok: false, error: "a title is 1 to 200 characters" }));
    server.on("PATCH", "/api/threads/task%3A9", () => json(404, { ok: false, error: "not found" }));
    server.on("PATCH", `${TASK_PATH}9`, () => json(404, { ok: false, error: "no such task" }));
    const empty = await api.tasks.rename(4, "").catch((cause: unknown) => cause);
    const unknown = await api.tasks.rename(9, "x").catch((cause: unknown) => cause);
    expect(server.to(`${TASK_PATH}4`)).toHaveLength(0);
    expect(empty).toMatchObject({ status: 400 });
    expect(renameFailure(empty)).toBe("Not renamed: a title is 1 to 200 characters");
    expect(unknown).toMatchObject({ status: 404 });
    expect(renameFailure(unknown)).toBe("Not renamed: no such task");
    expect(renameFailure(null)).toBe("Not renamed: unknown");
  });
});
