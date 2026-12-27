// License: PolyForm-Noncommercial-1.0.0

import type {
  Approval,
  ApprovalReply,
  ApprovalsPage,
  CheckDuplicateResponse,
  CreateOpsReportResponse,
  EnsureIssuesChannelResponse,
  OpsConfigResponse,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  RoomNotificationPage,
  SpaceComputeView,
  SpaceView,
  SpacesPage,
  TrackIssueReply,
  UpdateOpsReportStatusResponse,
} from "@opensecond/api-types";
import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../errors";
import type { Query } from "../fetch";
import { createOpenSecondHttp, type OpenSecondHttp, type RequestOptions } from "../http";
import * as rootBarrel from "../index";
import * as endpointsBarrel from "./index";
import { createApprovalsClient, type ApprovalsHttp } from "./approvals";
import { ISSUES_TRACK_TIMEOUT_MS, createIssuesClient, type IssuesHttp } from "./issues";
import { createOpsClient, type OpsHttp } from "./ops";
import { createRoomNotificationsClient, type RoomNotificationsHttp } from "./roomNotifications";
import { createSpacesClient, type SpacesHttp } from "./spaces";

interface FakeCall {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  query?: Query;
  body?: unknown;
  options?: unknown;
}

type FullHttpSurface = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

function makeFakeHttp(responder: (call: FakeCall) => unknown = () => ({ ok: true })) {
  const calls: FakeCall[] = [];
  const record = <T>(call: FakeCall): Promise<T> => {
    calls.push(call);
    return Promise.resolve(responder(call) as T);
  };
  const http: FullHttpSurface & OpsHttp & IssuesHttp & ApprovalsHttp & SpacesHttp & RoomNotificationsHttp = {
    get: <T>(path: string, query?: Query, options?: Omit<RequestOptions, "query">) => record<T>({ method: "GET", path, query, options }),
    post: <T>(path: string, json?: unknown, options?: Omit<RequestOptions, "json">) =>
      record<T>({ method: "POST", path, body: json, options }),
    put: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PUT", path, body: json, options }),
    patch: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PATCH", path, body: json, options }),
    delete: <T>(path: string, options?: Omit<RequestOptions, "method">) => record<T>({ method: "DELETE", path, options }),
  };
  return { http, calls };
}

interface CapturedFetch {
  url: string;
  method: string;
  headers: Headers;
  rawBody: string | undefined;
}

function makeWireHttp(handler: (req: CapturedFetch) => Response) {
  const calls: CapturedFetch[] = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    const req: CapturedFetch = {
      url,
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      rawBody: typeof init.body === "string" ? init.body : undefined,
    };
    calls.push(req);
    return Promise.resolve(handler(req));
  });
  const http = createOpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch,
    auth: {
      accessToken: () => Promise.resolve("tok-wave3a"),
      currentAccess: () => "tok-wave3a",
      noteResponse: () => undefined,
    },
  });
  return { http, calls };
}

function jsonResponse(status: number, payload: unknown): Response {
  return new Response(status === 204 ? null : JSON.stringify(payload), {
    status,
    headers: status === 204 ? undefined : { "Content-Type": "application/json" },
  });
}

const sampleApproval: Approval = {
  id: 7,
  agent: "client-a",
  agentName: "Example helper",
  kind: "post",
  target: "example blog",
  summary: "The launch post",
  text: "We shipped it.",
  payloadHash: "ab".repeat(32),
  approver: "owner",
  waitsOnOwner: true,
  state: "pending",
  createdAt: "2026-12-27T10:00:00.000Z",
};

const sampleSpace: SpaceView = {
  id: 2,
  name: "Work",
  kind: "shared",
  personal: false,
  createdAt: "2026-12-27T10:00:00.000Z",
};

const sampleCompute: SpaceComputeView = {
  spaceId: 2,
  explicitGrants: true,
  grants: [{ device: "server", instanceId: "work" }],
  effectiveGrants: [{ device: "server", instanceId: "work" }],
  workerPolicies: {},
};

const sampleNotificationPage: RoomNotificationPage = {
  room: 5,
  notifications: {
    mode: "important",
    priority: "time_sensitive",
    sound: "chime",
    preview: "room_only",
    customTitle: "Ops",
    icon: { kind: "badge", glyph: "!", color: "#E0501E" },
  },
  effectiveMode: "important",
  updatedAt: "2026-12-27T11:00:00.000Z",
};

describe("shared REST endpoint clients (structural fake http)", () => {
  it("ops client sends expected verbs, paths, queries, signals, and payloads", async () => {
    const configRes: OpsConfigResponse = { configured: true, targetRoomId: 9, targetRoomName: "ops" };
    const previewRes: OpsReportPreviewResponse = {
      contextCount: 1,
      previewDigest: "cd".repeat(32),
      source: {
        messageId: 42,
        roomId: 3,
        roomName: "general",
        roomKind: "ongoing",
        spaceId: 1,
        spaceName: "Personal",
        authorKind: "assistant",
        authorLabel: "Assistant",
        deepLink: "opensecond://room/3/msg/42",
        excerpt: "redacted",
        messageAt: "2026-12-27T10:00:00.000Z",
      },
      targetRoomId: 9,
      targetRoomName: "ops",
    };
    const listRes: OpsReportListResponse = { reports: [] };
    const createRes = { ok: true, reportId: 11, alreadyReported: false } as CreateOpsReportResponse;
    const updateRes = { ok: true, reportId: 11, status: "investigating" } as UpdateOpsReportStatusResponse;

    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === "/api/plugins/ops/config") return configRes;
      if (call.path === "/api/plugins/ops/preview/42") return previewRes;
      if (call.path === "/api/plugins/ops/reports" && call.method === "GET") return listRes;
      if (call.path === "/api/plugins/ops/reports" && call.method === "POST") return createRes;
      return updateRes;
    });

    const ops = createOpsClient(http);
    const controller = new AbortController();

    expect(await ops.config()).toEqual(configRes);
    expect(await ops.config(controller.signal)).toEqual(configRes);
    expect(await ops.setConfig({ targetRoomId: 9 })).toEqual(configRes);
    expect(await ops.preview(42)).toEqual(previewRes);
    expect(await ops.preview(42, controller.signal)).toEqual(previewRes);
    expect(await ops.listReports()).toEqual(listRes);
    expect(await ops.listReports({})).toEqual(listRes);
    expect(await ops.listReports({ limit: 20 })).toEqual(listRes);
    expect(await ops.listReports({ messageId: 42 })).toEqual(listRes);
    expect(await ops.listReports({ limit: 20, messageId: 42 }, controller.signal)).toEqual(listRes);
    expect(await ops.createReport({ messageId: 42, note: "Timeout", includeContext: true, previewDigest: "cd".repeat(32) })).toEqual(
      createRes,
    );
    expect(await ops.updateStatus(11, { status: "investigating", pickedUpBy: "ops" })).toEqual(updateRes);

    expect(calls).toEqual([
      { method: "GET", path: "/api/plugins/ops/config", query: undefined, options: undefined },
      { method: "GET", path: "/api/plugins/ops/config", query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: "/api/plugins/ops/config", body: { targetRoomId: 9 }, options: undefined },
      { method: "GET", path: "/api/plugins/ops/preview/42", query: undefined, options: undefined },
      { method: "GET", path: "/api/plugins/ops/preview/42", query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: "/api/plugins/ops/reports", query: undefined, options: undefined },
      { method: "GET", path: "/api/plugins/ops/reports", query: undefined, options: undefined },
      { method: "GET", path: "/api/plugins/ops/reports", query: { limit: 20 }, options: undefined },
      { method: "GET", path: "/api/plugins/ops/reports", query: { messageId: 42 }, options: undefined },
      { method: "GET", path: "/api/plugins/ops/reports", query: { limit: 20, messageId: 42 }, options: { signal: controller.signal } },
      {
        method: "POST",
        path: "/api/plugins/ops/reports",
        body: { messageId: 42, note: "Timeout", includeContext: true, previewDigest: "cd".repeat(32) },
        options: undefined,
      },
      {
        method: "PATCH",
        path: "/api/plugins/ops/reports/11",
        body: { status: "investigating", pickedUpBy: "ops" },
        options: undefined,
      },
    ]);
  });

  it("issues client uses expected routes, signal handling, and 30 s mutation timeouts", async () => {
    const channelRes: EnsureIssuesChannelResponse = { created: true, name: "issues", room: 21, spaceId: 2 };
    const dupRes: CheckDuplicateResponse = { duplicates: [] };
    const trackRes: TrackIssueReply = { ok: true, key: "T-12", room: 21, task: 12 };

    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === "/api/issues/channel") return channelRes;
      if (call.path === "/api/issues/check-duplicate") return dupRes;
      return trackRes;
    });

    const issues = createIssuesClient(http);
    const controller = new AbortController();

    expect(await issues.ensureChannel()).toEqual(channelRes);
    expect(await issues.ensureChannel({ spaceId: 2 })).toEqual(channelRes);
    expect(await issues.checkDuplicate({ text: "Login fails", spaceId: 2 })).toEqual(dupRes);
    expect(await issues.checkDuplicate({ text: "Login fails" }, controller.signal)).toEqual(dupRes);
    expect(await issues.track({ messageId: 88, text: "Login fails", spaceId: 2, forceNew: false })).toEqual(trackRes);
    expect(await issues.resolveDuplicate({ messageId: 88, action: "merge" })).toEqual(trackRes);

    expect(ISSUES_TRACK_TIMEOUT_MS).toBe(30_000);
    expect(calls).toEqual([
      { method: "POST", path: "/api/issues/channel", body: {}, options: undefined },
      { method: "POST", path: "/api/issues/channel", body: { spaceId: 2 }, options: undefined },
      { method: "POST", path: "/api/issues/check-duplicate", body: { text: "Login fails", spaceId: 2 }, options: undefined },
      {
        method: "POST",
        path: "/api/issues/check-duplicate",
        body: { text: "Login fails" },
        options: { signal: controller.signal },
      },
      {
        method: "POST",
        path: "/api/issues/track",
        body: { messageId: 88, text: "Login fails", spaceId: 2, forceNew: false },
        options: { timeoutMs: 30_000 },
      },
      {
        method: "POST",
        path: "/api/issues/resolve-duplicate",
        body: { messageId: 88, action: "merge" },
        options: { timeoutMs: 30_000 },
      },
    ]);
  });

  it("approvals client supports listPage, list, get, decide, and withdraw with response unwrapping and destructuring safety", async () => {
    const pageRes: ApprovalsPage = { approvals: [sampleApproval] };
    const replyRes: ApprovalReply = { approval: sampleApproval };

    const { http, calls } = makeFakeHttp((call) => (call.path === "/api/approvals" ? pageRes : replyRes));
    const { listPage, list, get, decide, withdraw } = createApprovalsClient(http);
    const controller = new AbortController();
    const hash = "ab".repeat(32);

    expect(await listPage()).toEqual(pageRes);
    expect(await listPage({ state: "pending" }, controller.signal)).toEqual(pageRes);
    expect(await list()).toEqual([sampleApproval]);
    expect(await list({ state: "pending", agent: "client-a" }, controller.signal)).toEqual([sampleApproval]);
    expect(await get(7)).toEqual(sampleApproval);
    expect(await get(7, controller.signal)).toEqual(sampleApproval);
    expect(await decide(7, "approve", hash)).toEqual(sampleApproval);
    expect(await decide(7, "reject", hash, "")).toEqual(sampleApproval);
    expect(await decide(7, "reject", hash, "Not this week")).toEqual(sampleApproval);
    expect(await withdraw(7)).toEqual(sampleApproval);
    expect(await withdraw(7, "")).toEqual(sampleApproval);
    expect(await withdraw(7, "Asked twice")).toEqual(sampleApproval);

    expect(calls).toEqual([
      { method: "GET", path: "/api/approvals", query: undefined, options: undefined },
      { method: "GET", path: "/api/approvals", query: { state: "pending" }, options: { signal: controller.signal } },
      { method: "GET", path: "/api/approvals", query: undefined, options: undefined },
      {
        method: "GET",
        path: "/api/approvals",
        query: { state: "pending", agent: "client-a" },
        options: { signal: controller.signal },
      },
      { method: "GET", path: "/api/approvals/7", query: undefined, options: undefined },
      { method: "GET", path: "/api/approvals/7", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/approvals/7/decision", body: { decision: "approve", payloadHash: hash }, options: undefined },
      { method: "POST", path: "/api/approvals/7/decision", body: { decision: "reject", payloadHash: hash }, options: undefined },
      {
        method: "POST",
        path: "/api/approvals/7/decision",
        body: { decision: "reject", payloadHash: hash, reason: "Not this week" },
        options: undefined,
      },
      { method: "POST", path: "/api/approvals/7/withdraw", body: {}, options: undefined },
      { method: "POST", path: "/api/approvals/7/withdraw", body: {}, options: undefined },
      { method: "POST", path: "/api/approvals/7/withdraw", body: { reason: "Asked twice" }, options: undefined },
    ]);
  });

  it("spaces client covers all 6 canonical /api/spaces* endpoints", async () => {
    const pageRes: SpacesPage = { spaces: [sampleSpace] };
    const { http, calls } = makeFakeHttp((call) => {
      if (call.method === "GET" && call.path === "/api/spaces") return pageRes;
      if (call.method === "DELETE") return undefined;
      if (call.path.endsWith("/compute")) return sampleCompute;
      return sampleSpace;
    });

    const spaces = createSpacesClient(http);
    const controller = new AbortController();

    expect(await spaces.list()).toEqual(pageRes);
    expect(await spaces.list(controller.signal)).toEqual(pageRes);
    expect(await spaces.create({ name: "Work", slug: "work" })).toEqual(sampleSpace);
    expect(await spaces.patch(2, { name: "Engineering", description: "" })).toEqual(sampleSpace);
    expect(await spaces.delete(2)).toBeUndefined();
    expect(await spaces.getCompute(2)).toEqual(sampleCompute);
    expect(await spaces.getCompute(2, controller.signal)).toEqual(sampleCompute);
    expect(await spaces.setCompute(2, { grants: [{ device: "server", instanceId: "work" }], workerPolicies: {} })).toEqual(sampleCompute);

    expect(calls).toEqual([
      { method: "GET", path: "/api/spaces", query: undefined, options: undefined },
      { method: "GET", path: "/api/spaces", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/spaces", body: { name: "Work", slug: "work" }, options: undefined },
      { method: "PATCH", path: "/api/spaces/2", body: { name: "Engineering", description: "" }, options: undefined },
      { method: "DELETE", path: "/api/spaces/2", options: undefined },
      { method: "GET", path: "/api/spaces/2/compute", query: undefined, options: undefined },
      { method: "GET", path: "/api/spaces/2/compute", query: undefined, options: { signal: controller.signal } },
      {
        method: "PUT",
        path: "/api/spaces/2/compute",
        body: { grants: [{ device: "server", instanceId: "work" }], workerPolicies: {} },
        options: undefined,
      },
    ]);
  });

  it("roomNotifications client gets and patches /api/rooms/{id}/notifications preserving null clears", async () => {
    const { http, calls } = makeFakeHttp(() => sampleNotificationPage);
    const roomNotifications = createRoomNotificationsClient(http);
    const controller = new AbortController();
    const clearPatch = { mode: "all" as const, mutedUntil: null, customTitle: null, icon: null };

    expect(await roomNotifications.get(5)).toEqual(sampleNotificationPage);
    expect(await roomNotifications.get(5, controller.signal)).toEqual(sampleNotificationPage);
    expect(await roomNotifications.patch(5, clearPatch)).toEqual(sampleNotificationPage);

    expect(calls).toEqual([
      { method: "GET", path: "/api/rooms/5/notifications", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/5/notifications", query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/rooms/5/notifications", body: clearPatch, options: undefined },
    ]);
  });
});

describe("shared REST endpoint clients (OpenSecondHttp end-to-end wire)", () => {
  it("encodes query params, omits empty query strings, handles 204 deletes, and preserves null JSON fields", async () => {
    const { http, calls } = makeWireHttp((req) => {
      if (req.method === "DELETE" && req.url.endsWith("/api/spaces/3")) return jsonResponse(204, null);
      if (req.url.includes("/api/approvals")) return jsonResponse(200, { approvals: [sampleApproval] });
      if (req.url.includes("/api/plugins/ops/reports")) return jsonResponse(200, { reports: [] });
      return jsonResponse(200, sampleNotificationPage);
    });

    const approvals = createApprovalsClient(http);
    const ops = createOpsClient(http);
    const spaces = createSpacesClient(http);
    const roomNotifications = createRoomNotificationsClient(http);

    await approvals.list();
    await approvals.list({ agent: "a&b" });
    await ops.listReports({ limit: 10, messageId: 55 });
    expect(await spaces.delete(3)).toBeUndefined();
    await roomNotifications.patch(5, { mode: "all", mutedUntil: null, customTitle: null, icon: null });

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET https://home.example.com/api/approvals",
      "GET https://home.example.com/api/approvals?agent=a%26b",
      "GET https://home.example.com/api/plugins/ops/reports?limit=10&messageId=55",
      "DELETE https://home.example.com/api/spaces/3",
      "PATCH https://home.example.com/api/rooms/5/notifications",
    ]);
    expect(JSON.parse(calls[4]?.rawBody ?? "{}")).toEqual({
      mode: "all",
      mutedUntil: null,
      customTitle: null,
      icon: null,
    });
  });

  it("propagates 409 and 404 ApiError responses without swallowing them", async () => {
    const { http } = makeWireHttp((req) => {
      if (req.url.endsWith("/api/approvals/7/decision")) {
        return jsonResponse(409, { error: "the payload changed" });
      }
      return jsonResponse(404, { error: "HTTP 404" });
    });

    const approvals = createApprovalsClient(http);
    const spaces = createSpacesClient(http);

    await expect(approvals.decide(7, "approve", "00".repeat(32))).rejects.toMatchObject({
      name: "ApiError",
      status: 409,
      message: "the payload changed",
    });

    let spaceErr: unknown;
    try {
      await spaces.list();
    } catch (err) {
      spaceErr = err;
    }
    expect(spaceErr).toBeInstanceOf(ApiError);
    expect(spaceErr).toMatchObject({ status: 404, message: "HTTP 404" });
  });

  it("re-exports all factories and constants from both endpoints barrel and package root", () => {
    expect(endpointsBarrel.createOpsClient).toBe(createOpsClient);
    expect(endpointsBarrel.createIssuesClient).toBe(createIssuesClient);
    expect(endpointsBarrel.createApprovalsClient).toBe(createApprovalsClient);
    expect(endpointsBarrel.createSpacesClient).toBe(createSpacesClient);
    expect(endpointsBarrel.createRoomNotificationsClient).toBe(createRoomNotificationsClient);

    expect(rootBarrel.createOpsClient).toBe(createOpsClient);
    expect(rootBarrel.createIssuesClient).toBe(createIssuesClient);
    expect(rootBarrel.createApprovalsClient).toBe(createApprovalsClient);
    expect(rootBarrel.createSpacesClient).toBe(createSpacesClient);
    expect(rootBarrel.createRoomNotificationsClient).toBe(createRoomNotificationsClient);
    expect(rootBarrel.ISSUES_TRACK_TIMEOUT_MS).toBe(30_000);
    expect(rootBarrel.OPS_CONFIG_PATH).toBe("/api/plugins/ops/config");
    expect(rootBarrel.OPS_REPORTS_PATH).toBe("/api/plugins/ops/reports");
    expect(rootBarrel.ISSUES_CHANNEL_PATH).toBe("/api/issues/channel");
    expect(rootBarrel.ISSUES_CHECK_DUPLICATE_PATH).toBe("/api/issues/check-duplicate");
    expect(rootBarrel.ISSUES_TRACK_PATH).toBe("/api/issues/track");
    expect(rootBarrel.ISSUES_RESOLVE_DUPLICATE_PATH).toBe("/api/issues/resolve-duplicate");
    expect(rootBarrel.APPROVALS_PATH).toBe("/api/approvals");
    expect(rootBarrel.SPACES_PATH).toBe("/api/spaces");
  });
});
