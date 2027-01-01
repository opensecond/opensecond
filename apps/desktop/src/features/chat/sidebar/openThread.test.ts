import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondState } from "@/api/types.ts";
import { resetRoomSidebar, roomSidebarStore } from "./roomSidebarStore.ts";
import {
  openThreadInPane,
  resolveRoomThreadTarget,
  resolveSessionTarget,
  resolveTaskHostRoomId,
  resolveTaskThreadRoomId,
} from "./openThread.ts";
import { synthesizeActiveThread } from "./threadModel.ts";
import { collectThreadOutputs, resolveDesktopLiveScreen } from "./threadPaneHelpers.ts";

beforeEach(() => {
  localStorage.clear();
  resetRoomSidebar();
});

const state = {
  rooms: [
    { id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true, kind: "ongoing" },
    { id: 3, name: "Design", unread: 0, needs: 0, busy: false, active: true, kind: "ongoing" },
    { id: 40, name: "Header polish", parent: 3, task: 12, unread: 0, needs: 0, busy: false, active: true, kind: "bounded" },
    { id: 41, name: "Color chat", parent: 3, unread: 0, needs: 0, busy: false, active: true, kind: "bounded" },
  ],
  issues: [
    {
      id: 12,
      key: "E-12",
      title: "Header polish",
      status: "working",
      owner: "assistant",
      priority: 1,
      today: false,
      updated: "2026-12-22T10:00:00Z",
      threadRoom: 40,
      channelId: 3,
      plan: { done: 2, total: 4 },
      live: { state: "running", alarm: false, run: { machine: "pc", thread: "r-12", worker: false, session: "r-12" } },
    },
  ],
  taskThreads: [{ room: 40, task: 12, key: "E-12", title: "Header polish", status: "working", replies: 1 }],
  sessions: [
    {
      id: "r-12",
      machine: "pc",
      place: "PC",
      title: "Header polish",
      project: "ui",
      status: "running",
      updatedAt: "2026-12-22T10:00:00Z",
      doing: null,
      account: null,
      accountName: null,
      cwd: null,
      branch: null,
      ask: null,
      last: null,
      statusLine: null,
      since: null,
      direct: false,
      model: null,
      effort: null,
      question: null,
      tasks: [12],
      room: 3,
      threadRoom: 40,
    },
    {
      id: "r-solo",
      machine: "pc",
      place: "PC",
      title: "Solo run",
      project: "ui",
      status: "running",
      updatedAt: "2026-12-22T10:00:00Z",
      doing: null,
      account: null,
      accountName: null,
      cwd: null,
      branch: null,
      ask: null,
      last: null,
      statusLine: null,
      since: null,
      direct: true,
      model: null,
      effort: null,
      question: null,
      tasks: [],
      room: 3,
    },
  ],
  mySessions: [],
} as unknown as OpenSecondState;

describe("openThread resolvers", () => {
  it("resolves task thread rooms and parent host rooms", () => {
    expect(resolveTaskThreadRoomId(state, 12)).toBe(40);
    expect(resolveTaskThreadRoomId(state, 999)).toBeNull();
    expect(resolveTaskHostRoomId(state, 12, 1)).toBe(3);
  });

  it("maps linked sessions to task:<id> and standalone sessions to session:<id>", () => {
    expect(resolveSessionTarget(state, "r-12", 1)).toEqual({ hostRoomId: 3, threadId: "task:12", taskId: 12 });
    expect(resolveSessionTarget(state, "r-solo", 1)).toEqual({ hostRoomId: 3, threadId: "session:r-solo", taskId: null });
  });

  it("recognizes bounded thread rooms and ignores ongoing channels", () => {
    expect(resolveRoomThreadTarget(state, 40, 1)).toEqual({ hostRoomId: 3, threadId: "task:12" });
    expect(resolveRoomThreadTarget(state, 41, 1)).toEqual({ hostRoomId: 3, threadId: "room:41" });
    expect(resolveRoomThreadTarget(state, 3, 1)).toBeNull();
  });

  it("synthesizes fallback ChannelThreadItem stubs for cross-room tasks, sessions, and bounded rooms", () => {
    expect(synthesizeActiveThread("task:999", 3, state)).toMatchObject({
      id: "task:999",
      kind: "task",
      taskId: 999,
      parentRoomId: 3,
    });
    expect(synthesizeActiveThread("session:r-solo", 3, state)).toMatchObject({
      id: "session:r-solo",
      kind: "session",
      sessionId: "r-solo",
      title: "Solo run",
    });
    expect(synthesizeActiveThread("room:41", 3, state)).toMatchObject({
      id: "room:41",
      kind: "discussion",
      roomId: 41,
      title: "Color chat",
    });
  });

  it("opens the unified ThreadPane in the host room and optionally expands full width", () => {
    const navigate = vi.fn();
    const store = {
      getState: () => ({
        route: { kind: "approvals" as const },
        activeRoom: 1,
        state,
        navigate,
      }),
    };
    const res = openThreadInPane(store, { kind: "task", taskId: 12, expanded: true });
    expect(res).toEqual({ hostRoomId: 3, threadId: "task:12" });
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().expanded).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:12");
    expect(navigate).toHaveBeenCalledWith({ kind: "room", roomId: 3 });
  });
});

describe("threadPaneHelpers", () => {
  it("resolves browser and Cloud VM Live Screen targets", () => {
    expect(resolveDesktopLiveScreen(null)).toBeNull();
    expect(resolveDesktopLiveScreen({ browser: { connected: true, control: "owner" } } as unknown as OpenSecondState)).toEqual({
      kind: "browser",
      label: "Live screen · yours",
    });
    expect(
      resolveDesktopLiveScreen({
        cloudVms: {
          total: 1,
          running: 1,
          displayAsleep: 0,
          hibernated: 0,
          waking: 0,
          zeroOpenPorts: true,
          vms: [
            { id: "vm-1", hostname: "work-vm", state: "running", hasDisplay: true, activeViewers: 0, zeroOpenPorts: true, updatedAt: "" },
          ],
        },
      } as unknown as OpenSecondState),
    ).toEqual({ kind: "cloudVm", vmId: "vm-1", hostname: "work-vm", label: "Live screen" });

    // Respects plugin enablement flags: disabled browser falls back to Cloud VM; disabled Cloud VM hides Cloud VM target.
    const bothState = {
      browser: { connected: true, control: "owner" },
      cloudVms: {
        total: 1,
        running: 1,
        displayAsleep: 0,
        hibernated: 0,
        waking: 0,
        zeroOpenPorts: true,
        vms: [
          { id: "vm-1", hostname: "work-vm", state: "running", hasDisplay: true, activeViewers: 0, zeroOpenPorts: true, updatedAt: "" },
        ],
      },
    } as unknown as OpenSecondState;
    expect(resolveDesktopLiveScreen(bothState, { browserEnabled: false, cloudVmEnabled: true })).toEqual({
      kind: "cloudVm",
      vmId: "vm-1",
      hostname: "work-vm",
      label: "Live screen",
    });
    expect(resolveDesktopLiveScreen(bothState, { browserEnabled: false, cloudVmEnabled: false })).toBeNull();
  });

  it("collects HTML preview, files, media, logs, and PR links", () => {
    const bundle = collectThreadOutputs(
      {
        id: 12,
        artifacts: [
          { id: 1, kind: "html", name: "report.html", url: "/api/artifacts/1", at: "2026-12-22T10:00:00Z" },
          { id: 2, kind: "image", name: "shot.png", url: "/api/artifacts/2", at: "2026-12-22T10:00:00Z" },
          { id: 3, kind: "file", name: "notes.md", url: "/api/artifacts/3", at: "2026-12-22T10:00:00Z" },
        ],
        links: [{ kind: "pr", ref: "https://github.com/opensecond/opensecond/pull/55", title: "PR #55" }],
      } as never,
      { id: "task:12", kind: "task", group: "working", title: "Test", subtitle: "", parentRoomId: 3, timeLabel: "", repliesCount: 0 },
    );
    expect(bundle.preview?.name).toBe("report.html");
    expect(bundle.media).toHaveLength(1);
    expect(bundle.files).toHaveLength(1);
    expect(bundle.prLinks).toHaveLength(1);
    expect(bundle.totalCount).toBe(4);
  });
});
