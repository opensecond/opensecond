import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  THREAD_GROUP_RANK,
  classifyThreadGroup,
  compareThreadGroups,
  formatThreadReplyCount,
  formatThreadStatusLabel,
  isThreadActiveGroup,
  summarizeThreadCounts,
  type ThreadGroupKey,
} from "./threadViewModel";

describe("threadViewModel", () => {
  it("re-exports thread helpers from the package barrel", () => {
    expect(clientSync.THREAD_GROUP_RANK).toBe(THREAD_GROUP_RANK);
    expect(clientSync.classifyThreadGroup).toBe(classifyThreadGroup);
    expect(clientSync.isThreadActiveGroup).toBe(isThreadActiveGroup);
    expect(clientSync.compareThreadGroups).toBe(compareThreadGroups);
    expect(clientSync.formatThreadReplyCount).toBe(formatThreadReplyCount);
    expect(clientSync.formatThreadStatusLabel).toBe(formatThreadStatusLabel);
    expect(clientSync.summarizeThreadCounts).toBe(summarizeThreadCounts);
  });

  it("orders thread groups by attention rank", () => {
    const groups: ThreadGroupKey[] = ["resolved", "idle", "working", "paused", "waiting"];
    expect([...groups].sort(compareThreadGroups)).toEqual(["waiting", "working", "paused", "idle", "resolved"]);
    expect(THREAD_GROUP_RANK).toEqual({ waiting: 0, working: 1, paused: 2, idle: 3, resolved: 4 });
  });

  it("classifies string and structured thread states consistently", () => {
    expect(classifyThreadGroup(null)).toBe("idle");
    expect(classifyThreadGroup(undefined)).toBe("idle");
    expect(classifyThreadGroup("waiting")).toBe("waiting");
    expect(classifyThreadGroup("needs_you")).toBe("waiting");
    expect(classifyThreadGroup("asking")).toBe("waiting");
    expect(classifyThreadGroup("running")).toBe("working");
    expect(classifyThreadGroup("active")).toBe("working");
    expect(classifyThreadGroup("queued")).toBe("working");
    expect(classifyThreadGroup("parked")).toBe("paused");
    expect(classifyThreadGroup("done")).toBe("resolved");
    expect(classifyThreadGroup("canceled")).toBe("resolved");
    expect(classifyThreadGroup("failed")).toBe("resolved");
    expect(classifyThreadGroup("unknown")).toBe("idle");

    expect(classifyThreadGroup({ threadGroup: "paused", status: "running", hasDecision: true })).toBe("paused");
    expect(classifyThreadGroup({ status: "working", live: null })).toBe("paused");
    expect(classifyThreadGroup({ status: "working", live: "starting" })).toBe("paused");
    expect(classifyThreadGroup({ status: "working", live: "running" })).toBe("working");
    expect(classifyThreadGroup({ status: "working" })).toBe("working");
    expect(classifyThreadGroup({ hasDecision: true, busy: true })).toBe("waiting");
    expect(classifyThreadGroup({ needs: 2 })).toBe("waiting");
    expect(classifyThreadGroup({ busy: true })).toBe("working");
    expect(classifyThreadGroup({ section: "archived" })).toBe("resolved");
    expect(classifyThreadGroup({ section: "needs_you" })).toBe("waiting");
    expect(classifyThreadGroup({ section: "running" })).toBe("working");
  });

  it("identifies active thread groups", () => {
    expect(isThreadActiveGroup("waiting")).toBe(true);
    expect(isThreadActiveGroup("working")).toBe(true);
    expect(isThreadActiveGroup("paused")).toBe(false);
    expect(isThreadActiveGroup("idle")).toBe(false);
    expect(isThreadActiveGroup("resolved")).toBe(false);
  });

  it("formats reply counts cleanly", () => {
    expect(formatThreadReplyCount(0)).toBe("0 replies");
    expect(formatThreadReplyCount(1)).toBe("1 reply");
    expect(formatThreadReplyCount(4)).toBe("4 replies");
    expect(formatThreadReplyCount(2.9)).toBe("2 replies");
    expect(formatThreadReplyCount(-3)).toBe("0 replies");
    expect(formatThreadReplyCount(Number.NaN)).toBe("0 replies");
  });

  it("formats status labels with canonical override support", () => {
    expect(formatThreadStatusLabel("waiting")).toBe("Waiting for you");
    expect(formatThreadStatusLabel("working")).toBe("Working");
    expect(formatThreadStatusLabel("paused")).toBe("Paused");
    expect(formatThreadStatusLabel("idle")).toBe("Idle");
    expect(formatThreadStatusLabel("resolved")).toBe("Done");
    expect(formatThreadStatusLabel({ group: "working", statusLabel: "In CI · 5/7" })).toBe("In CI · 5/7");
    expect(formatThreadStatusLabel({ group: "waiting", statusLabel: "   " })).toBe("Waiting for you");
    expect(formatThreadStatusLabel({ status: "done" })).toBe("Done");
  });

  it("summarizes thread counts across mixed thread representations", () => {
    expect(summarizeThreadCounts([])).toEqual({
      waiting: 0,
      working: 0,
      paused: 0,
      idle: 0,
      resolved: 0,
      activeCount: 0,
      totalCount: 0,
    });

    expect(
      summarizeThreadCounts([
        "waiting",
        { group: "working" },
        { status: "working", live: null },
        { status: "queued" },
        { status: "done" },
        { needs: 1 },
        {},
      ]),
    ).toEqual({
      waiting: 2,
      working: 2,
      paused: 1,
      idle: 1,
      resolved: 1,
      activeCount: 4,
      totalCount: 7,
    });
  });
});
