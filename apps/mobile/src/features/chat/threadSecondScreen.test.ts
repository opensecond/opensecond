import { describe, expect, it } from "vitest";
import type { Approval, Issue, OpenSecondState, TaskPage, ThreadDetail, ThreadMeta } from "@/api";
import { buildThreadPillSummary, resolveThreadLiveScreen, threadDetailToTaskPage, threadWaitingApproval } from "./threadSecondScreen";

const thread: ThreadMeta = { room: 40, task: 12, parent: 2, parentName: "Launch", anchor: 9, running: true };

describe("resolveThreadLiveScreen", () => {
  it("returns browser target when handoff is active or browser.active is true", () => {
    expect(resolveThreadLiveScreen(undefined, "Take over login")).toEqual({ kind: "browser", label: "Browser · handoff" });
    expect(resolveThreadLiveScreen({ browser: { connected: true } } as unknown as OpenSecondState, null)).toEqual({
      kind: "browser",
      label: "Live screen",
    });
  });

  it("returns cloudVm target for active live-screen session or running display VM", () => {
    const withSession = {
      liveScreen: {
        activeSessions: 1,
        totalViewers: 1,
        ownerInControlCount: 0,
        sessions: [{ id: "s1", vmId: "vm-1", sidecarState: "running", controlState: "observing", activeViewerCount: 1, updatedAt: "" }],
      },
      cloudVms: {
        total: 1,
        running: 1,
        displayAsleep: 0,
        hibernated: 0,
        waking: 0,
        zeroOpenPorts: true,
        vms: [
          { id: "vm-1", hostname: "dev-box", state: "running", hasDisplay: true, activeViewers: 1, zeroOpenPorts: true, updatedAt: "" },
        ],
      },
    } as unknown as OpenSecondState;
    expect(resolveThreadLiveScreen(withSession, null)).toEqual({
      kind: "cloudVm",
      vmId: "vm-1",
      hostname: "dev-box",
      label: "Live screen",
    });

    const withVmOnly = {
      cloudVms: {
        total: 1,
        running: 1,
        displayAsleep: 0,
        hibernated: 0,
        waking: 0,
        zeroOpenPorts: true,
        vms: [
          { id: "vm-2", hostname: "cloud-vm", state: "running", hasDisplay: true, activeViewers: 0, zeroOpenPorts: true, updatedAt: "" },
        ],
      },
    } as unknown as OpenSecondState;
    expect(resolveThreadLiveScreen(withVmOnly, null)).toEqual({
      kind: "cloudVm",
      vmId: "vm-2",
      hostname: "cloud-vm",
      label: "Live screen",
    });
    expect(resolveThreadLiveScreen(undefined, null)).toBeNull();
  });

  it("hides browser and cloudVm targets when their respective plugins are disabled", () => {
    const both = {
      browser: { connected: true },
      cloudVms: {
        total: 1,
        running: 1,
        displayAsleep: 0,
        hibernated: 0,
        waking: 0,
        zeroOpenPorts: true,
        vms: [
          { id: "vm-2", hostname: "cloud-vm", state: "running", hasDisplay: true, activeViewers: 0, zeroOpenPorts: true, updatedAt: "" },
        ],
      },
    } as unknown as OpenSecondState;

    expect(resolveThreadLiveScreen(both, "Sign in", { browserEnabled: false, cloudVmEnabled: true })).toEqual({
      kind: "cloudVm",
      vmId: "vm-2",
      hostname: "cloud-vm",
      label: "Live screen",
    });
    expect(resolveThreadLiveScreen(both, "Sign in", { browserEnabled: false, cloudVmEnabled: false })).toBeNull();
    expect(resolveThreadLiveScreen(both, null, { browserEnabled: true, cloudVmEnabled: false })).toEqual({
      kind: "browser",
      label: "Live screen",
    });
  });
});

describe("threadWaitingApproval", () => {
  it("matches pending approvals waiting on the owner by task or room agent, oldest first", () => {
    const approvals = [
      { id: 2, state: "pending", waitsOnOwner: true, task: 12, agent: "main", createdAt: "2026-12-22T12:00:00Z" },
      { id: 1, state: "pending", waitsOnOwner: true, task: null, agent: "launch", createdAt: "2026-12-22T10:00:00Z" },
      { id: 3, state: "approved", waitsOnOwner: true, task: 12, agent: "launch", createdAt: "2026-12-22T09:00:00Z" },
      { id: 4, state: "pending", waitsOnOwner: false, task: 12, agent: "launch", createdAt: "2026-12-22T08:00:00Z" },
    ] as unknown as Approval[];
    const agents = [{ id: "launch", room: 40 }];
    expect(threadWaitingApproval(approvals, thread, agents)?.id).toBe(1);
  });
});

describe("buildThreadPillSummary", () => {
  it("computes plan counts, outputs count, waiting decision, and live screen target together", () => {
    const issue = {
      id: 12,
      key: "E-12",
      title: "Launch page",
      status: "waiting",
      updated: "2026-12-22T10:00:00Z",
      plan: { done: 2, total: 5 },
      decision: { question: "Ship now?", options: ["Ship", "Wait"], recommend: 0 },
      artifacts: [
        { id: 1, kind: "html", name: "preview.html", url: "/api/artifacts/1", at: "2026-12-22T10:00:00Z" },
        { id: 2, kind: "image", name: "hero.png", url: "/api/artifacts/2", at: "2026-12-22T10:00:00Z" },
        { id: 3, kind: "file", name: "run.log", url: "/api/artifacts/3", at: "2026-12-22T10:00:00Z" },
      ],
    } as unknown as Issue;
    const fullTask = {
      ...issue,
      links: [{ kind: "pr", ref: "https://github.com/opensecond/opensecond/pull/101", title: "PR #101" }],
      fullPlan: {
        summary: { done: 2, total: 5 },
        steps: [
          { id: 1, title: "Draft copy", state: "done", updated: "2026-12-22T09:00:00Z" },
          { id: 2, title: "Build page", state: "done", updated: "2026-12-22T09:10:00Z" },
          { id: 3, title: "Review", state: "doing", updated: "2026-12-22T09:20:00Z" },
        ],
      },
    } as unknown as TaskPage;
    const data = { browser: { connected: true } } as unknown as OpenSecondState;

    const summary = buildThreadPillSummary({ thread, issue, fullTask, data, handoff: null });
    expect(summary.state).toBe("waiting");
    expect(summary.planDone).toBe(2);
    expect(summary.planTotal).toBe(3);
    expect(summary.showPlan).toBe(true);
    expect(summary.outputsCount).toBe(3);
    expect(summary.outputs).toHaveLength(1);
    expect(summary.media).toHaveLength(1);
    expect(summary.logs).toHaveLength(1);
    expect(summary.prLinks).toHaveLength(1);
    expect(summary.waitingDecision?.question).toBe("Ship now?");
    expect(summary.liveScreen).toEqual({ kind: "browser", label: "Live screen" });
  });

  it("hydrates canonical ThreadDetail into pill summary and TaskPage metadata", () => {
    const detail = {
      id: 40,
      handle: "thread-40",
      title: "Canonical thread",
      spaceId: 1,
      channelId: 2,
      status: "needs_you",
      activity: "waiting_input",
      threadGroup: "waiting",
      threadState: "waiting",
      surface: "needs_you",
      statusLabel: "Needs you",
      statusSummary: "Waiting on your choice",
      unread: 0,
      replies: 2,
      createdAt: "2026-12-22T09:00:00Z",
      updatedAt: "2026-12-22T10:00:00Z",
      messages: [],
      earlier: false,
      work: {
        taskId: 12,
        key: "E-12",
        brief: "Ship it cleanly",
        owner: "assistant",
        priority: 1,
        taskStatus: "waiting",
        decision: { question: "Pick target?", options: ["Prod", "Stage"] },
      },
      plan: {
        summary: { done: 1, total: 2 },
        steps: [
          { id: 1, title: "Draft", state: "done", updated: "2026-12-22T09:10:00Z" },
          { id: 2, title: "Deploy", state: "doing", updated: "2026-12-22T09:20:00Z" },
        ],
      },
      links: [{ kind: "pr", ref: "https://github.com/opensecond/opensecond/pull/102", title: "PR #102" }],
      approvals: [{ id: 9, state: "pending", waitsOnOwner: true, task: 12, agent: "main", createdAt: "2026-12-22T10:00:00Z" }],
    } as unknown as ThreadDetail;

    const page = threadDetailToTaskPage(detail);
    expect(page.id).toBe(12);
    expect(page.body).toBe("Ship it cleanly");
    expect(page.live?.threadStatus).toBe("needs_you");
    expect(page.live?.executionActivity).toBe("waiting_input");

    const summary = buildThreadPillSummary({ thread, detail, handoff: null });
    expect(summary.state).toBe("waiting");
    expect(summary.planDone).toBe(1);
    expect(summary.planTotal).toBe(2);
    expect(summary.prLinks).toHaveLength(1);
    expect(summary.waitingDecision?.question).toBe("Pick target?");
    expect(summary.waitingApproval?.id).toBe(9);
  });
});
