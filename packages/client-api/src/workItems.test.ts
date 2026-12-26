// License: PolyForm-Noncommercial-1.0.0

import { describe, expect, it, vi } from "vitest";
import {
  ApiError,
  BUILDS_PROVENANCE_PATH,
  CALLER_SCOPE_HEADER,
  ISSUES_BOARD_PATH,
  WORK_ITEM_ERROR_CODES,
  createOpenSecondHttp,
  createWorkItemsClient,
  isWorkItemRefusalError,
  threadWorkAcceptPath,
  threadWorkAssignmentPath,
  threadWorkAssignmentsPath,
  threadWorkCheckPath,
  threadWorkChecksPath,
  threadWorkLinkPrPath,
  threadWorkRelationPath,
  threadWorkRelationsPath,
  threadWorkRevertBeforeShipPath,
  threadWorkStagePath,
} from "./index";

interface CapturedRequest {
  url: string;
  method: string;
  headers: Headers;
  body: unknown;
}

function makeMockHttp(status = 200, payload: unknown = { ok: true }) {
  const calls: CapturedRequest[] = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    const rawBody = typeof init.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
    calls.push({
      url,
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      body: rawBody,
    });
    return Promise.resolve(
      new Response(JSON.stringify(payload), {
        status,
        headers: { "Content-Type": "application/json" },
      }),
    );
  });
  const http = createOpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch,
    auth: {
      accessToken: () => Promise.resolve("tok-123"),
      currentAccess: () => "tok-123",
      noteResponse: () => undefined,
    },
  });
  return { http, calls, fetch };
}

describe("work-item lifecycle API client", () => {
  it("builds exact routes for all work-item endpoints", () => {
    expect(ISSUES_BOARD_PATH).toBe("/api/issues/board");
    expect(threadWorkStagePath(42)).toBe("/api/threads/42/work/stage");
    expect(threadWorkAcceptPath("thread-42")).toBe("/api/threads/thread-42/work/accept");
    expect(threadWorkChecksPath(42)).toBe("/api/threads/42/work/checks");
    expect(threadWorkCheckPath(42, 7)).toBe("/api/threads/42/work/checks/7");
    expect(threadWorkAssignmentsPath(42)).toBe("/api/threads/42/work/assignments");
    expect(threadWorkAssignmentPath(42, 8)).toBe("/api/threads/42/work/assignments/8");
    expect(threadWorkRelationsPath(42)).toBe("/api/threads/42/work/relations");
    expect(threadWorkRelationPath(42, 9)).toBe("/api/threads/42/work/relations/9");
    expect(threadWorkRevertBeforeShipPath(42)).toBe("/api/threads/42/work/revert-before-ship");
    expect(threadWorkLinkPrPath(42)).toBe("/api/threads/42/work/evidence/link-pr");
    expect(BUILDS_PROVENANCE_PATH).toBe("/api/builds/provenance");
  });

  it("calls all 14 lifecycle endpoints with expected methods, paths, queries, headers, and payloads", async () => {
    const { http, calls } = makeMockHttp(200, { ok: true });
    const client = createWorkItemsClient(http);
    const controller = new AbortController();
    const opts = { callerScope: 5, signal: controller.signal, timeoutMs: 12_000 };

    await client.getBoard({ spaceId: 2, includeBacklog: true, doneWindowDays: 30 }, opts);
    await client.getThread("task:99", opts);
    await client.transitionStage(10, { stage: "in_review", reason: "Ready", manualClose: false }, opts);
    await client.accept(10, undefined, opts);
    await client.addCheck(10, { kind: "owner_accepted", label: "Owner sign-off", required: true }, opts);
    await client.updateCheck(10, 7, { status: "waived", waiveReason: "Covered by smoke test" }, opts);
    await client.deleteCheck(10, 7, opts);
    await client.upsertAssignment(10, { principalKind: "agent", agentId: "agent-1", role: "reviewer" }, opts);
    await client.removeAssignment(10, 8, opts);
    await client.addRelation(10, { toThreadId: 22, kind: "depends_on", note: "Wait for API" }, opts);
    await client.removeRelation(10, 9, opts);
    await client.revertBeforeShip(10, undefined, opts);
    await client.linkPr(10, { repo: "org/repo", number: 212 }, opts);
    await client.recordBuildProvenance(
      {
        platform: "ios",
        repo: "org/repo",
        buildNumber: "10034",
        version: "1.9.1",
        commitSha: "1111111111111111111111111111111111111111",
        commitShas: ["2222222222222222222222222222222222222222"],
        releaseTag: "v1.9.1-ios",
        publishedAt: "2026-12-26T12:00:00Z",
      },
      opts,
    );

    expect(calls).toHaveLength(14);

    const expected: Array<[string, string, unknown]> = [
      ["GET", "https://home.example.com/api/issues/board?spaceId=2&includeBacklog=true&doneWindowDays=30", undefined],
      ["GET", "https://home.example.com/api/threads/task%3A99", undefined],
      ["POST", "https://home.example.com/api/threads/10/work/stage", { stage: "in_review", reason: "Ready", manualClose: false }],
      ["POST", "https://home.example.com/api/threads/10/work/accept", {}],
      ["POST", "https://home.example.com/api/threads/10/work/checks", { kind: "owner_accepted", label: "Owner sign-off", required: true }],
      ["PATCH", "https://home.example.com/api/threads/10/work/checks/7", { status: "waived", waiveReason: "Covered by smoke test" }],
      ["DELETE", "https://home.example.com/api/threads/10/work/checks/7", undefined],
      [
        "POST",
        "https://home.example.com/api/threads/10/work/assignments",
        { principalKind: "agent", agentId: "agent-1", role: "reviewer" },
      ],
      ["DELETE", "https://home.example.com/api/threads/10/work/assignments/8", undefined],
      ["POST", "https://home.example.com/api/threads/10/work/relations", { toThreadId: 22, kind: "depends_on", note: "Wait for API" }],
      ["DELETE", "https://home.example.com/api/threads/10/work/relations/9", undefined],
      ["POST", "https://home.example.com/api/threads/10/work/revert-before-ship", {}],
      ["POST", "https://home.example.com/api/threads/10/work/evidence/link-pr", { repo: "org/repo", number: 212 }],
      [
        "POST",
        "https://home.example.com/api/builds/provenance",
        {
          platform: "ios",
          repo: "org/repo",
          buildNumber: "10034",
          version: "1.9.1",
          commitSha: "1111111111111111111111111111111111111111",
          commitShas: ["2222222222222222222222222222222222222222"],
          releaseTag: "v1.9.1-ios",
          publishedAt: "2026-12-26T12:00:00Z",
        },
      ],
    ];

    expected.forEach(([method, url, body], index) => {
      const call = calls[index];
      expect(call?.method).toBe(method);
      expect(call?.url).toBe(url);
      expect(call?.body).toEqual(body);
      expect(call?.headers.get("Authorization")).toBe("Bearer tok-123");
      expect(call?.headers.get(CALLER_SCOPE_HEADER)).toBe("5");
    });
  });

  it("rejects invalid threadRef, checkId, assignmentId, relationId, and callerScope before issuing fetch", () => {
    const { http, fetch } = makeMockHttp();
    const client = createWorkItemsClient(http);

    expect(() => client.getThread("")).toThrow(RangeError);
    expect(() => client.getThread("   ")).toThrow(RangeError);
    expect(() => client.getThread(0)).toThrow(RangeError);
    expect(() => client.getThread(-3)).toThrow(RangeError);
    expect(() => client.getThread(1.5)).toThrow(RangeError);
    expect(() => client.updateCheck(1, 0, { required: false })).toThrow(RangeError);
    expect(() => client.removeAssignment(1, -2)).toThrow(RangeError);
    expect(() => client.removeRelation(1, Number.NaN)).toThrow(RangeError);
    expect(() => client.getBoard({}, { callerScope: 0 })).toThrow(RangeError);
    expect(fetch).not.toHaveBeenCalled();
  });

  it("surfaces structured 409/403 refusal codes through isWorkItemRefusalError", async () => {
    for (const code of Object.values(WORK_ITEM_ERROR_CODES)) {
      const status = code === "owner_required" || code === "lead_or_owner_required" ? 403 : 409;
      const { http } = makeMockHttp(status, { error: "refused", code });
      const client = createWorkItemsClient(http);
      let caught: unknown;
      try {
        await client.transitionStage(10, { stage: "done" });
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ApiError);
      expect(isWorkItemRefusalError(caught)).toBe(true);
      expect(isWorkItemRefusalError(caught, code)).toBe(true);
      expect(isWorkItemRefusalError(caught, code === "unmet_checks" ? "owner_required" : "unmet_checks")).toBe(false);
    }

    expect(isWorkItemRefusalError(new ApiError(409, "other", { error: "other", code: "stale_fence" }))).toBe(false);
    expect(isWorkItemRefusalError(new Error("plain"))).toBe(false);
  });
});
