// License: PolyForm-Noncommercial-1.0.0

import type {
  Agent,
  AgentInfoUpdateRequest,
  Approver,
  ChatFile,
  PoolWrite,
  ProviderPreferences,
  RunnerSession,
  SessionHead,
} from "@opensecond/api-types";
import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../errors";
import type { Query } from "../fetch";
import { createOpenSecondHttp, type OpenSecondHttp, type RequestOptions } from "../http";
import * as rootBarrel from "../index";
import { LITE_TOKEN_HEADER, SESSION_TASK_ROUTE } from "../wire";
import {
  AGENTS_PATH,
  APPROVERS_PATH,
  TRUSTED_REQUESTERS_PATH,
  agentBrainPath,
  agentDmPath,
  agentGroupsPath,
  agentInfoPath,
  agentPath,
  agentPoliciesPath,
  agentSupervisionActionPath,
  agentSupervisionPath,
  approverPath,
  createAgentsClient,
  type AgentsHttp,
} from "./agents";
import {
  CHANNELS_PATH,
  CHAT_HISTORY_PATH,
  CHAT_REQUEST_TIMEOUT_MS,
  CHAT_SEEN_PATH,
  CHAT_TALK_PATH,
  createChatClient,
  externalConnectionPath,
  fileForSend,
  messageBranchPath,
  messagePinPath,
  messageTracePath,
  roomAgentsPath,
  roomCardPath,
  roomExternalPath,
  roomGuestsPath,
  roomInfoPath,
  roomLinkPath,
  roomLinksPath,
  roomMemberPath,
  roomMembersPath,
  roomMentionCandidatesPath,
  roomPath,
  roomProposalPath,
  roomRosterPath,
  roomScopePath,
  roomSessionResetPath,
  roomStarPath,
  roomSteerPath,
  type ChatHttp,
} from "./chat";
import * as endpointsBarrel from "./index";
import {
  ACP_REGISTRY_PATH,
  COMPUTE_POLICIES_PATH,
  COMPUTE_PREVIEW_PATH,
  POOLS_PATH,
  POOL_FAILOVER_HISTORY_PATH,
  PROVIDERS_PATH,
  PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS,
  PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS,
  PROVIDER_PREFERENCES_PATH,
  computePolicyPath,
  createProvidersClient,
  poolPath,
  providerPath,
  providerRegistryInstallPath,
  providerRegistryUpdatePath,
  type ProvidersHttp,
} from "./providers";
import {
  RUNNER_BRANCHES_PATH,
  RUNNER_FOLDERS_PATH,
  RUNNER_SESSIONS_PATH,
  SESSIONS_REQUEST_TIMEOUT_MS,
  SESSIONS_START_TIMEOUT_MS,
  createSessionsClient,
  runnerSessionInterruptPath,
  runnerSessionPath,
  runnerSessionSendPath,
  runnerSessionSettingsPath,
  runnerSessionStopPath,
  runnerSessionTaskPath,
  runnerSessionTrackPath,
  runnerSessionTranscriptPath,
  type SessionsHttp,
} from "./sessions";
import {
  THREADS_PATH,
  THREADS_SEND_TIMEOUT_MS,
  createThreadsClient,
  isUnsupportedThreadRoute,
  threadAssignPath,
  threadCancelDelegationPath,
  threadDelegationsPath,
  threadMessagesPath,
  threadPath,
  threadSendNowPath,
  threadWorkPath,
  type ThreadsHttp,
} from "./threads";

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
  const http: FullHttpSurface & ChatHttp & ThreadsHttp & AgentsHttp & ProvidersHttp & SessionsHttp = {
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
  signal: AbortSignal | null | undefined;
}

function makeWireHttp(handler: (req: CapturedFetch) => Response | Promise<Response>) {
  const calls: CapturedFetch[] = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    const req: CapturedFetch = {
      url,
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      rawBody: typeof init.body === "string" ? init.body : undefined,
      signal: init.signal,
    };
    calls.push(req);
    return Promise.resolve(handler(req));
  });
  const http = createOpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch,
    auth: {
      accessToken: () => Promise.resolve("tok-wave1c"),
      currentAccess: () => "tok-wave1c",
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

const rawImageFile: ChatFile = {
  name: "shot.png",
  url: "/uploads/shot.png",
  kind: "image",
  width: 1200,
  height: 800,
  thumbhash: "abc123",
};

const normalizedImageFile = {
  name: "shot.png",
  url: "/uploads/shot.png",
  kind: "image",
  path: "",
  width: 1200,
  height: 800,
  thumbhash: "abc123",
};

const sampleApprover: Approver = {
  id: "ops/lead 1",
  name: "Ops Lead",
  webhookUrl: "https://example.com/approve",
};

const sampleAgent = { id: "theo", name: "Theo" } as unknown as Agent;
const sampleSession = { id: "r-1" } as unknown as RunnerSession;
const sampleSessionHead = { id: "r-1", title: "Fix tests", status: "idle" } as unknown as SessionHead;
const samplePoolWrite: PoolWrite = {
  label: "Home Claude",
  continuationFamily: "claude",
  driver: "claude",
  device: "Home (PC)",
  enabled: true,
  defaultCooldownSecs: 3600,
  relinkOnFailover: true,
  members: [{ instanceId: "personal", device: "Home (PC)", order: 0, enabled: true }],
};
const samplePrefs: ProviderPreferences = {
  favorites: [],
  hiddenModels: [],
  modelOrder: {},
};
const samplePolicyWrite = {
  id: "fast",
  label: "Fast",
  allowCrossProviderHandoff: false,
  tiers: [],
};
const sampleDefaultPolicyWrite = {
  id: "default",
  label: "Default",
  allowCrossProviderHandoff: true,
  tiers: [],
};
const sampleComputePreview = {
  spaceId: 2,
  actor: { kind: "team_lead" as const, agentId: "theo" },
};

describe("core chat endpoint client", () => {
  it("builds exact encoded paths and normalizes files with fileForSend", () => {
    expect(messagePinPath(42)).toBe("/api/messages/42/pin");
    expect(messageTracePath(42)).toBe("/api/messages/42/trace");
    expect(messageBranchPath(42)).toBe("/api/messages/42/branch");
    expect(roomPath(12)).toBe("/api/rooms/12");
    expect(roomInfoPath(12)).toBe("/api/rooms/12/info");
    expect(roomMembersPath(12)).toBe("/api/rooms/12/members");
    expect(roomMemberPath(12, "eli/guest")).toBe("/api/rooms/12/members/eli%2Fguest");
    expect(roomMentionCandidatesPath(12)).toBe("/api/rooms/12/mention-candidates");
    expect(roomProposalPath(12, 9, "start")).toBe("/api/rooms/12/proposals/9/start");
    expect(roomProposalPath(12, 9, "dismiss")).toBe("/api/rooms/12/proposals/9/dismiss");
    expect(roomSteerPath(12)).toBe("/api/rooms/12/steer");
    expect(roomCardPath(12)).toBe("/api/rooms/12/card");
    expect(roomLinksPath(12)).toBe("/api/rooms/12/links");
    expect(roomLinkPath(12, 5)).toBe("/api/rooms/12/links/5");
    expect(roomScopePath(12)).toBe("/api/rooms/12/scope");
    expect(roomAgentsPath(12)).toBe("/api/rooms/12/agents");
    expect(roomRosterPath(12)).toBe("/api/rooms/12/roster");
    expect(roomGuestsPath(12)).toBe("/api/rooms/12/guests");
    expect(roomStarPath(12)).toBe("/api/rooms/12/star");
    expect(roomExternalPath(12)).toBe("/api/rooms/12/external");
    expect(roomSessionResetPath(12)).toBe("/api/rooms/12/session/reset");
    expect(externalConnectionPath(77)).toBe("/api/external/77");

    expect(fileForSend(rawImageFile)).toEqual(normalizedImageFile);
    expect(
      fileForSend({
        name: "doc.pdf",
        url: "/uploads/doc.pdf",
        kind: "file",
        path: "uploads/doc.pdf",
        width: 0,
        height: -5,
        thumbhash: "",
      }),
    ).toEqual({
      name: "doc.pdf",
      url: "/uploads/doc.pdf",
      kind: "file",
      path: "uploads/doc.pdf",
    });
    expect(
      fileForSend({
        name: "bad.png",
        url: "/uploads/bad.png",
        kind: "image",
        path: "uploads/bad.png",
        width: Number.NaN,
        height: Number.POSITIVE_INFINITY,
      }),
    ).toEqual({
      name: "bad.png",
      url: "/uploads/bad.png",
      kind: "image",
      path: "uploads/bad.png",
    });
  });

  it("sends chat history, talk, seen, message, proposal, and steer requests with expected options", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    let token: string | null = "lite-secret";
    const chat = createChatClient(http, { liteToken: () => token });

    await chat.history(12, { before: 100 });
    await chat.history(12, { after: 0 }, controller.signal);
    await chat.talk({ text: "Hello", room: 12, files: [rawImageFile] });
    token = null;
    await chat.talk({ text: "Again", room: 12 }, controller.signal);
    await chat.seen(12);
    await chat.pinMessage(55);
    await chat.unpinMessage(55);
    await chat.messageTrace(55);
    await chat.messageTrace(55, controller.signal);
    await chat.branchMessage(55, { title: "Follow up" });
    await chat.settleProposal(12, 9, "start");
    await chat.settleProposal(12, 9, "dismiss");
    await chat.steerThread(12, { text: "Switch approach", files: [rawImageFile] });

    expect(calls).toEqual([
      { method: "GET", path: CHAT_HISTORY_PATH, query: { room: 12, before: 100 }, options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS } },
      {
        method: "GET",
        path: CHAT_HISTORY_PATH,
        query: { room: 12, after: 0 },
        options: { signal: controller.signal, timeoutMs: CHAT_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: CHAT_TALK_PATH,
        body: { text: "Hello", room: 12, files: [normalizedImageFile] },
        options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS, headers: { [LITE_TOKEN_HEADER]: "lite-secret" } },
      },
      {
        method: "POST",
        path: CHAT_TALK_PATH,
        body: { text: "Again", room: 12, files: [] },
        options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS, signal: controller.signal },
      },
      { method: "POST", path: CHAT_SEEN_PATH, body: { room: 12 }, options: undefined },
      { method: "POST", path: "/api/messages/55/pin", body: {}, options: undefined },
      { method: "DELETE", path: "/api/messages/55/pin", options: undefined },
      { method: "GET", path: "/api/messages/55/trace", query: undefined, options: undefined },
      { method: "GET", path: "/api/messages/55/trace", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/messages/55/branch", body: { title: "Follow up" }, options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS } },
      { method: "POST", path: "/api/rooms/12/proposals/9/start", body: {}, options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS } },
      { method: "POST", path: "/api/rooms/12/proposals/9/dismiss", body: {}, options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS } },
      {
        method: "POST",
        path: "/api/rooms/12/steer",
        body: { text: "Switch approach", files: [normalizedImageFile] },
        options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS },
      },
    ]);
  });

  it("ignores errors thrown by liteToken getter on talk", async () => {
    const { http, calls } = makeFakeHttp();
    const chat = createChatClient(http, {
      liteToken: () => {
        throw new Error("storage locked");
      },
    });

    await chat.talk({ text: "Still sends", room: 3 });

    expect(calls).toEqual([
      {
        method: "POST",
        path: CHAT_TALK_PATH,
        body: { text: "Still sends", room: 3, files: [] },
        options: { timeoutMs: CHAT_REQUEST_TIMEOUT_MS },
      },
    ]);
  });

  it("covers room, group info, members, mention candidates, node cards/links, scopes, and reset", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const chat = createChatClient(http);

    await chat.patchRoom(12, { groupBrief: null, name: "Launch" });
    await chat.deleteRoom(12);
    await chat.getGroupInfo(12);
    await chat.getGroupInfo(12, controller.signal);
    await chat.addGroupMembers(12, { members: [{ agentId: "eli", mode: "listen", sharePastMessages: false }] });
    await chat.updateGroupMember(12, "eli/guest", { mode: "mention", isLead: false, sharePastMessages: true });
    await chat.removeGroupMember(12, "eli/guest");
    await chat.getMentionCandidates(12);
    await chat.getMentionCandidates(12, "   ");
    await chat.getMentionCandidates(12, "  maya  ", controller.signal);
    await chat.roomCard(12);
    await chat.roomCard(12, controller.signal);
    await chat.setRoomCard(12, { summary: "Card" });
    await chat.roomLinks(12);
    await chat.roomLinks(12, controller.signal);
    await chat.setRoomLink(12, { to: 14, kind: "related" });
    await chat.dropRoomLink(12, 8);
    await chat.createChannel({ name: "eng", spaceId: 2, visibility: "private", agents: [] });
    await chat.roomScope(12);
    await chat.roomScope(12, controller.signal);
    await chat.setRoomAgents(12, { agents: [] });
    await chat.setRoomRoster(12, { agents: [] });
    await chat.inviteRoomGuest(12, { agent: "eli" });
    await chat.starRoom(12, true);
    await chat.starRoom(12, false);
    await chat.addExternalConnection(12, { address: "vendor@example.com", name: "Vendor", role: "guest" });
    await chat.removeExternalConnection(77);
    expect(await chat.resetRoomSession(12)).toBeUndefined();

    expect(calls).toEqual([
      { method: "PATCH", path: "/api/rooms/12", body: { groupBrief: null, name: "Launch" }, options: undefined },
      { method: "DELETE", path: "/api/rooms/12", options: undefined },
      { method: "GET", path: "/api/rooms/12/info", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/info", query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: "/api/rooms/12/members",
        body: { members: [{ agentId: "eli", mode: "listen", sharePastMessages: false }] },
        options: undefined,
      },
      {
        method: "PATCH",
        path: "/api/rooms/12/members/eli%2Fguest",
        body: { mode: "mention", isLead: false, sharePastMessages: true },
        options: undefined,
      },
      { method: "DELETE", path: "/api/rooms/12/members/eli%2Fguest", options: undefined },
      { method: "GET", path: "/api/rooms/12/mention-candidates", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/mention-candidates", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/mention-candidates", query: { q: "maya" }, options: { signal: controller.signal } },
      { method: "GET", path: "/api/rooms/12/card", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/card", query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: "/api/rooms/12/card", body: { summary: "Card" }, options: undefined },
      { method: "GET", path: "/api/rooms/12/links", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/links", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/rooms/12/links", body: { to: 14, kind: "related" }, options: undefined },
      { method: "DELETE", path: "/api/rooms/12/links/8", options: undefined },
      { method: "POST", path: CHANNELS_PATH, body: { name: "eng", spaceId: 2, visibility: "private", agents: [] }, options: undefined },
      { method: "GET", path: "/api/rooms/12/scope", query: undefined, options: undefined },
      { method: "GET", path: "/api/rooms/12/scope", query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: "/api/rooms/12/agents", body: { agents: [] }, options: undefined },
      { method: "PUT", path: "/api/rooms/12/roster", body: { agents: [] }, options: undefined },
      { method: "POST", path: "/api/rooms/12/guests", body: { agent: "eli" }, options: undefined },
      { method: "PUT", path: "/api/rooms/12/star", body: {}, options: undefined },
      { method: "DELETE", path: "/api/rooms/12/star", options: undefined },
      {
        method: "POST",
        path: "/api/rooms/12/external",
        body: { address: "vendor@example.com", name: "Vendor", role: "guest" },
        options: undefined,
      },
      { method: "DELETE", path: "/api/external/77", options: undefined },
      { method: "POST", path: "/api/rooms/12/session/reset", body: {}, options: undefined },
    ]);
  });
});

describe("core threads endpoint client", () => {
  it("builds exact encoded thread paths, validates refs, and detects unsupported routes", () => {
    expect(threadPath(42)).toBe("/api/threads/42");
    expect(threadPath("task:15")).toBe("/api/threads/task%3A15");
    expect(threadMessagesPath("task:15")).toBe("/api/threads/task%3A15/messages");
    expect(threadSendNowPath(42)).toBe("/api/threads/42/send-now");
    expect(threadWorkPath(42)).toBe("/api/threads/42/work");
    expect(threadAssignPath(42)).toBe("/api/threads/42/assign");
    expect(threadDelegationsPath(42)).toBe("/api/threads/42/delegations");
    expect(threadCancelDelegationPath(42)).toBe("/api/threads/42/delegation/cancel");
    expect(() => threadPath("")).toThrow(RangeError);
    expect(() => threadPath(0)).toThrow(RangeError);

    expect(isUnsupportedThreadRoute(new ApiError(404, "Not found"))).toBe(true);
    expect(isUnsupportedThreadRoute(new ApiError(405, "Method Not Allowed"))).toBe(true);
    expect(isUnsupportedThreadRoute(new ApiError(501, "Not Implemented"))).toBe(true);
    expect(isUnsupportedThreadRoute(new ApiError(400, "Bad Request"))).toBe(false);
    expect(isUnsupportedThreadRoute(new ApiError(500, "Internal Error"))).toBe(false);
    expect(isUnsupportedThreadRoute(new Error("boom"))).toBe(false);
  });

  it("covers all thread endpoints including query filtering, file normalization, defaults, and steer", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const threads = createThreadsClient(http);

    await threads.list();
    await threads.list({ includeArchived: false });
    await threads.list(
      { spaceId: 2, channelId: 9, status: "active", activity: "thinking", q: "ship", includeArchived: true, limit: 25 },
      controller.signal,
    );
    await threads.create({ title: "New thread", spaceId: 2 });
    await threads.create({ title: "With file", spaceId: 2, files: [rawImageFile] });
    await threads.get("task:15");
    await threads.get("task:15", controller.signal);
    await threads.update(15, { title: "Renamed" });
    await threads.sendMessage("task:15", { text: "Keep going" });
    await threads.sendMessage("task:15", { text: "See shot", files: [rawImageFile], sendNow: true });
    await threads.sendNow(15);
    await threads.sendNow(15, { messageId: 99 });
    await threads.updateWork(15, { priority: 2 });
    await threads.assign(15, { assigneeKind: "agent", assigneeAgentId: "theo" });
    await threads.listDelegations(15);
    await threads.listDelegations(15, controller.signal);
    await threads.cancelDelegation(15);
    await threads.cancelDelegation(15, { mode: "single" });
    await threads.steer(15, { text: "Pivot", files: [rawImageFile] });

    expect(calls).toEqual([
      { method: "GET", path: THREADS_PATH, query: undefined, options: undefined },
      { method: "GET", path: THREADS_PATH, query: undefined, options: undefined },
      {
        method: "GET",
        path: THREADS_PATH,
        query: { spaceId: 2, channelId: 9, status: "active", activity: "thinking", q: "ship", includeArchived: true, limit: 25 },
        options: { signal: controller.signal },
      },
      { method: "POST", path: THREADS_PATH, body: { title: "New thread", spaceId: 2 }, options: { timeoutMs: THREADS_SEND_TIMEOUT_MS } },
      {
        method: "POST",
        path: THREADS_PATH,
        body: { title: "With file", spaceId: 2, files: [normalizedImageFile] },
        options: { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      },
      { method: "GET", path: "/api/threads/task%3A15", query: undefined, options: undefined },
      { method: "GET", path: "/api/threads/task%3A15", query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/threads/15", body: { title: "Renamed" }, options: undefined },
      {
        method: "POST",
        path: "/api/threads/task%3A15/messages",
        body: { text: "Keep going" },
        options: { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/threads/task%3A15/messages",
        body: { text: "See shot", files: [normalizedImageFile], sendNow: true },
        options: { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      },
      { method: "POST", path: "/api/threads/15/send-now", body: {}, options: { timeoutMs: THREADS_SEND_TIMEOUT_MS } },
      { method: "POST", path: "/api/threads/15/send-now", body: { messageId: 99 }, options: { timeoutMs: THREADS_SEND_TIMEOUT_MS } },
      { method: "PATCH", path: "/api/threads/15/work", body: { priority: 2 }, options: undefined },
      { method: "POST", path: "/api/threads/15/assign", body: { assigneeKind: "agent", assigneeAgentId: "theo" }, options: undefined },
      { method: "GET", path: "/api/threads/15/delegations", query: undefined, options: undefined },
      { method: "GET", path: "/api/threads/15/delegations", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/threads/15/delegation/cancel", body: { mode: "cascade" }, options: undefined },
      { method: "POST", path: "/api/threads/15/delegation/cancel", body: { mode: "single" }, options: undefined },
      {
        method: "POST",
        path: "/api/rooms/15/steer",
        body: { text: "Pivot", files: [normalizedImageFile] },
        options: { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      },
    ]);
  });
});

describe("core agents endpoint client", () => {
  it("builds exact encoded agent and approver paths", () => {
    expect(agentPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201");
    expect(agentDmPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/dm");
    expect(agentPoliciesPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/policies");
    expect(agentSupervisionPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/supervision");
    expect(agentSupervisionActionPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/supervision/action");
    expect(agentBrainPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/brain");
    expect(agentInfoPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/info");
    expect(agentGroupsPath("ops/lead 1")).toBe("/api/agents/ops%2Flead%201/groups");
    expect(approverPath("ops/lead 1")).toBe("/api/approvers/ops%2Flead%201");
  });

  it("covers all agent, approver, and trusted-requester endpoints preserving false booleans and nulls", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === AGENTS_PATH && call.method === "GET") return { agents: [sampleAgent] };
      if (call.path === APPROVERS_PATH && call.method === "GET") return { approvers: [sampleApprover] };
      if (call.path === approverPath("ops/lead 1") && call.method === "DELETE") return { approvers: [] };
      return { ok: true };
    });
    const agents = createAgentsClient(http);
    const infoPatch: AgentInfoUpdateRequest = { role: "Staff Architect", monthlyLimitCents: null, notifications: "important" };

    expect(await agents.listPage()).toEqual({ agents: [sampleAgent] });
    expect(await agents.list()).toEqual([sampleAgent]);
    expect(
      await agents.list({ space: 2, principalKind: "internal_specialist", includeGuests: true, includeDisabled: false }, controller.signal),
    ).toEqual([sampleAgent]);
    await agents.create({ id: "theo", name: "Theo", role: "Architect", principal: "owner", persona: "Be sharp." });
    await agents.get("ops/lead 1");
    await agents.get("ops/lead 1", controller.signal);
    await agents.update("ops/lead 1", { name: "Lead" });
    await agents.delete("ops/lead 1");
    await agents.getDm("ops/lead 1");
    await agents.getDm("ops/lead 1", controller.signal);
    await agents.openDm("ops/lead 1");
    await agents.openDm("ops/lead 1", { message: "Hi" });
    await agents.replacePolicies("ops/lead 1", { policies: [] });
    await agents.updateSupervision("ops/lead 1", { escalationPolicy: "one_hop" });
    await agents.supervisionAction("ops/lead 1", { action: "pause" });
    await agents.getBrain("ops/lead 1");
    await agents.getBrain("ops/lead 1", controller.signal);
    await agents.setBrain("ops/lead 1", {});
    await agents.getInfo("ops/lead 1");
    await agents.getInfo("ops/lead 1", controller.signal);
    await agents.updateInfo("ops/lead 1", infoPatch);
    await agents.addToGroup("ops/lead 1", { room: 12, mode: "listen", sharePastMessages: true });
    expect(await agents.listApprovers()).toEqual([sampleApprover]);
    expect(await agents.listApprovers(controller.signal)).toEqual([sampleApprover]);
    await agents.createApprover(sampleApprover);
    await agents.updateApprover("ops/lead 1", { name: "Lead 2" });
    expect(await agents.deleteApprover("ops/lead 1")).toEqual([]);
    await agents.getTrustedRequesters();
    await agents.getTrustedRequesters(controller.signal);
    await agents.replaceTrustedRequesters({ requesters: [] });

    expect(calls).toEqual([
      { method: "GET", path: AGENTS_PATH, query: undefined, options: undefined },
      { method: "GET", path: AGENTS_PATH, query: undefined, options: undefined },
      {
        method: "GET",
        path: AGENTS_PATH,
        query: { space: 2, principalKind: "internal_specialist", includeGuests: true, includeDisabled: false },
        options: { signal: controller.signal },
      },
      {
        method: "POST",
        path: AGENTS_PATH,
        body: { id: "theo", name: "Theo", role: "Architect", principal: "owner", persona: "Be sharp." },
        options: undefined,
      },
      { method: "GET", path: "/api/agents/ops%2Flead%201", query: undefined, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201", query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/agents/ops%2Flead%201", body: { name: "Lead" }, options: undefined },
      { method: "DELETE", path: "/api/agents/ops%2Flead%201", options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/dm", query: undefined, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/dm", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/agents/ops%2Flead%201/dm", body: {}, options: undefined },
      { method: "POST", path: "/api/agents/ops%2Flead%201/dm", body: { message: "Hi" }, options: undefined },
      { method: "PUT", path: "/api/agents/ops%2Flead%201/policies", body: { policies: [] }, options: undefined },
      { method: "PATCH", path: "/api/agents/ops%2Flead%201/supervision", body: { escalationPolicy: "one_hop" }, options: undefined },
      { method: "POST", path: "/api/agents/ops%2Flead%201/supervision/action", body: { action: "pause" }, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/brain", query: undefined, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/brain", query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: "/api/agents/ops%2Flead%201/brain", body: {}, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/info", query: undefined, options: undefined },
      { method: "GET", path: "/api/agents/ops%2Flead%201/info", query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/agents/ops%2Flead%201/info", body: infoPatch, options: undefined },
      {
        method: "POST",
        path: "/api/agents/ops%2Flead%201/groups",
        body: { room: 12, mode: "listen", sharePastMessages: true },
        options: undefined,
      },
      { method: "GET", path: APPROVERS_PATH, query: undefined, options: undefined },
      { method: "GET", path: APPROVERS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: APPROVERS_PATH, body: sampleApprover, options: undefined },
      { method: "PATCH", path: "/api/approvers/ops%2Flead%201", body: { name: "Lead 2" }, options: undefined },
      { method: "DELETE", path: "/api/approvers/ops%2Flead%201", options: undefined },
      { method: "GET", path: TRUSTED_REQUESTERS_PATH, query: undefined, options: undefined },
      { method: "GET", path: TRUSTED_REQUESTERS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: TRUSTED_REQUESTERS_PATH, body: { requesters: [] }, options: undefined },
    ]);
  });
});

describe("core providers endpoint client", () => {
  it("builds exact encoded provider, registry, pool, and compute policy paths", () => {
    expect(providerPath("Home (PC)", "team/1")).toBe("/api/providers/Home%20(PC)/team%2F1");
    expect(providerRegistryInstallPath("Home (PC)")).toBe("/api/providers/Home%20(PC)/registry");
    expect(providerRegistryUpdatePath("Home (PC)", "amp-acp")).toBe("/api/providers/Home%20(PC)/amp-acp/update");
    expect(poolPath("primary/claude")).toBe("/api/pools/primary%2Fclaude");
    expect(computePolicyPath("policy/default")).toBe("/api/compute/policies/policy%2Fdefault");
  });

  it("covers all providers, ACP Registry, preferences, pools, failover history, and compute policy endpoints", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const providers = createProvidersClient(http);

    await providers.list();
    await providers.list(controller.signal);
    await providers.create({ device: "Home (PC)", id: "work", driver: "http", label: "Work" });
    await providers.patch("Home (PC)", "work", { enabled: false });
    await providers.write("Home (PC)", "work", { label: "Work 2" });
    expect(await providers.delete("Home (PC)", "work")).toBeUndefined();
    await providers.searchRegistry();
    await providers.searchRegistry({ q: "   ", device: "  ", refresh: false });
    await providers.searchRegistry({ q: "  amp ", device: " Home (PC) ", limit: 25, refresh: true }, controller.signal);
    await providers.installRegistry("Home (PC)", { agentId: "amp-acp", version: "0.13.0", sandbox: "auto" });
    await providers.updateRegistry("Home (PC)", "amp-acp", { version: "0.14.0", sandbox: "bwrap", approvalId: 77 });
    await providers.getPreferences();
    await providers.getPreferences(controller.signal);
    await providers.savePreferences(samplePrefs);
    await providers.listPools();
    await providers.listPools(controller.signal);
    await providers.getPool("primary/claude");
    await providers.getPool("primary/claude", controller.signal);
    await providers.createPool(samplePoolWrite);
    await providers.updatePool("primary/claude", samplePoolWrite);
    expect(await providers.deletePool("primary/claude")).toBeUndefined();
    await providers.getFailoverHistory();
    await providers.getFailoverHistory({ pool: "  ", instance: "", device: " " });
    await providers.getFailoverHistory(
      { pool: " home ", instance: " p1 ", device: " mac ", room: 4, limit: 20, before: 50 },
      controller.signal,
    );
    await providers.listComputePolicies();
    await providers.listComputePolicies(controller.signal);
    await providers.createComputePolicy(samplePolicyWrite);
    await providers.upsertComputePolicy("policy/default", sampleDefaultPolicyWrite);
    expect(await providers.deleteComputePolicy("policy/default")).toBeUndefined();
    await providers.previewCompute(sampleComputePreview);
    await providers.previewCompute(sampleComputePreview, controller.signal);

    expect(calls).toEqual([
      { method: "GET", path: PROVIDERS_PATH, query: undefined, options: undefined },
      { method: "GET", path: PROVIDERS_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: PROVIDERS_PATH,
        body: { device: "Home (PC)", id: "work", driver: "http", label: "Work" },
        options: undefined,
      },
      { method: "PATCH", path: "/api/providers/Home%20(PC)/work", body: { enabled: false }, options: undefined },
      { method: "PUT", path: "/api/providers/Home%20(PC)/work", body: { label: "Work 2" }, options: undefined },
      { method: "DELETE", path: "/api/providers/Home%20(PC)/work", options: undefined },
      { method: "GET", path: ACP_REGISTRY_PATH, query: undefined, options: { timeoutMs: PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS } },
      { method: "GET", path: ACP_REGISTRY_PATH, query: undefined, options: { timeoutMs: PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS } },
      {
        method: "GET",
        path: ACP_REGISTRY_PATH,
        query: { q: "amp", device: "Home (PC)", limit: 25, refresh: true },
        options: { signal: controller.signal, timeoutMs: PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/providers/Home%20(PC)/registry",
        body: { agentId: "amp-acp", version: "0.13.0", sandbox: "auto" },
        options: { timeoutMs: PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/providers/Home%20(PC)/amp-acp/update",
        body: { version: "0.14.0", sandbox: "bwrap", approvalId: 77 },
        options: { timeoutMs: PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS },
      },
      { method: "GET", path: PROVIDER_PREFERENCES_PATH, query: undefined, options: undefined },
      { method: "GET", path: PROVIDER_PREFERENCES_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: PROVIDER_PREFERENCES_PATH, body: samplePrefs, options: undefined },
      { method: "GET", path: POOLS_PATH, query: undefined, options: undefined },
      { method: "GET", path: POOLS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: "/api/pools/primary%2Fclaude", query: undefined, options: undefined },
      { method: "GET", path: "/api/pools/primary%2Fclaude", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: POOLS_PATH, body: samplePoolWrite, options: undefined },
      { method: "PUT", path: "/api/pools/primary%2Fclaude", body: samplePoolWrite, options: undefined },
      { method: "DELETE", path: "/api/pools/primary%2Fclaude", options: undefined },
      { method: "GET", path: POOL_FAILOVER_HISTORY_PATH, query: undefined, options: undefined },
      { method: "GET", path: POOL_FAILOVER_HISTORY_PATH, query: undefined, options: undefined },
      {
        method: "GET",
        path: POOL_FAILOVER_HISTORY_PATH,
        query: { pool: "home", instance: "p1", device: "mac", room: 4, limit: 20, before: 50 },
        options: { signal: controller.signal },
      },
      { method: "GET", path: COMPUTE_POLICIES_PATH, query: undefined, options: undefined },
      { method: "GET", path: COMPUTE_POLICIES_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: COMPUTE_POLICIES_PATH, body: samplePolicyWrite, options: undefined },
      {
        method: "PUT",
        path: "/api/compute/policies/policy%2Fdefault",
        body: sampleDefaultPolicyWrite,
        options: undefined,
      },
      { method: "DELETE", path: "/api/compute/policies/policy%2Fdefault", options: undefined },
      { method: "POST", path: COMPUTE_PREVIEW_PATH, body: sampleComputePreview, options: undefined },
      { method: "POST", path: COMPUTE_PREVIEW_PATH, body: sampleComputePreview, options: { signal: controller.signal } },
    ]);
  });
});

describe("core sessions endpoint client", () => {
  it("builds exact encoded runner session paths using SESSION_TASK_ROUTE", () => {
    expect(runnerSessionPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc");
    expect(runnerSessionTranscriptPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/transcript");
    expect(runnerSessionSendPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/send");
    expect(runnerSessionInterruptPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/interrupt");
    expect(runnerSessionStopPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/stop");
    expect(runnerSessionSettingsPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/settings");
    expect(runnerSessionTaskPath("r-1/abc")).toBe(`/api/runner/sessions/r-1%2Fabc/${SESSION_TASK_ROUTE}`);
    expect(runnerSessionTrackPath("r-1/abc")).toBe("/api/runner/sessions/r-1%2Fabc/track");
  });

  it("covers all runner session, folder, branch, and external thread activity endpoints", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === RUNNER_SESSIONS_PATH && call.method === "GET") return { sessions: [sampleSession] };
      if (call.path.endsWith("/settings")) return { ok: true, session: sampleSessionHead };
      return { ok: true };
    });
    const sessions = createSessionsClient(http);

    expect(await sessions.list()).toEqual([sampleSession]);
    expect(await sessions.list({ direct: false })).toEqual([sampleSession]);
    expect(await sessions.list({ task: 9, room: 12, direct: true }, controller.signal)).toEqual([sampleSession]);
    await sessions.start({ machine: "mac", cwd: "/repo", text: "Go" });
    await sessions.start({ machine: "mac", cwd: "/repo", text: "With file", files: [rawImageFile] });
    await sessions.transcript("r-1/abc", { after: 0 });
    await sessions.transcript("r-1/abc", { after: 20, limit: 100, agent: "sub-1" }, controller.signal);
    await sessions.send("r-1/abc", "Status?");
    await sessions.send("r-1/abc", "Screenshot", [rawImageFile]);
    await sessions.interrupt("r-1/abc");
    await sessions.stop("r-1/abc");
    expect(await sessions.settings("r-1/abc", { model: "sonnet", effort: "high" })).toEqual({ ok: true, session: sampleSessionHead });
    await sessions.moveToTask("r-1/abc", 44);
    await sessions.track("r-1/abc", { title: "Tracked" });
    await sessions.folders("mac");
    await sessions.folders("mac", "/repo", controller.signal);
    await sessions.branches("mac", "/repo");
    await sessions.branches("mac", "/repo", controller.signal);
    await sessions.externalThreadActivity("mac", "thread-9");
    await sessions.externalThreadActivity("mac", "thread-9", controller.signal);

    expect(calls).toEqual([
      { method: "GET", path: RUNNER_SESSIONS_PATH, query: undefined, options: undefined },
      { method: "GET", path: RUNNER_SESSIONS_PATH, query: undefined, options: undefined },
      { method: "GET", path: RUNNER_SESSIONS_PATH, query: { task: 9, room: 12, direct: 1 }, options: { signal: controller.signal } },
      {
        method: "POST",
        path: RUNNER_SESSIONS_PATH,
        body: { machine: "mac", cwd: "/repo", text: "Go", files: [] },
        options: { timeoutMs: SESSIONS_START_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: RUNNER_SESSIONS_PATH,
        body: { machine: "mac", cwd: "/repo", text: "With file", files: [normalizedImageFile] },
        options: { timeoutMs: SESSIONS_START_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: "/api/runner/sessions/r-1%2Fabc/transcript",
        query: { after: 0 },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: "/api/runner/sessions/r-1%2Fabc/transcript",
        query: { after: 20, limit: 100, agent: "sub-1" },
        options: { signal: controller.signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/runner/sessions/r-1%2Fabc/send",
        body: { text: "Status?", files: [] },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/runner/sessions/r-1%2Fabc/send",
        body: { text: "Screenshot", files: [normalizedImageFile] },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      { method: "POST", path: "/api/runner/sessions/r-1%2Fabc/interrupt", body: {}, options: undefined },
      { method: "POST", path: "/api/runner/sessions/r-1%2Fabc/stop", body: {}, options: undefined },
      {
        method: "POST",
        path: "/api/runner/sessions/r-1%2Fabc/settings",
        body: { model: "sonnet", effort: "high" },
        options: undefined,
      },
      { method: "POST", path: "/api/runner/sessions/r-1%2Fabc/task", body: { task: 44 }, options: undefined },
      {
        method: "POST",
        path: "/api/runner/sessions/r-1%2Fabc/track",
        body: { title: "Tracked" },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: RUNNER_FOLDERS_PATH, query: { machine: "mac" }, options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS } },
      {
        method: "GET",
        path: RUNNER_FOLDERS_PATH,
        query: { machine: "mac", path: "/repo" },
        options: { signal: controller.signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: RUNNER_BRANCHES_PATH,
        query: { machine: "mac", cwd: "/repo" },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: RUNNER_BRANCHES_PATH,
        query: { machine: "mac", cwd: "/repo" },
        options: { signal: controller.signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: "/api/t3/activity",
        query: { machine: "mac", thread: "thread-9" },
        options: { timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: "/api/t3/activity",
        query: { machine: "mac", thread: "thread-9" },
        options: { signal: controller.signal, timeoutMs: SESSIONS_REQUEST_TIMEOUT_MS },
      },
    ]);
  });
});

describe("core REST endpoint clients (OpenSecondHttp end-to-end wire)", () => {
  it("encodes URLs and queries, sends liteToken header, handles 204 deletes, and preserves null JSON fields", async () => {
    const { http, calls } = makeWireHttp((req) => {
      if (req.method === "DELETE") return jsonResponse(204, null);
      if (req.url.includes("/api/agents")) return jsonResponse(200, { agents: [sampleAgent] });
      if (req.url.includes("/api/runner/sessions")) return jsonResponse(200, { sessions: [sampleSession] });
      return jsonResponse(200, { ok: true });
    });

    const chat = createChatClient(http, { liteToken: () => "tok-lite" });
    const threads = createThreadsClient(http);
    const agents = createAgentsClient(http);
    const providers = createProvidersClient(http);
    const sessions = createSessionsClient(http);

    await chat.talk({ text: "Hi", room: 5, files: [rawImageFile] });
    await chat.patchRoom(5, { groupBrief: null });
    await threads.get("task:15");
    await agents.list({ space: 2, includeDisabled: false });
    await providers.searchRegistry({ q: "a&b", device: "Home (PC)", refresh: true });
    expect(await providers.delete("Home (PC)", "work")).toBeUndefined();
    expect(await providers.deletePool("home-pool")).toBeUndefined();
    expect(await providers.deleteComputePolicy("default")).toBeUndefined();
    await sessions.list({ task: 9, direct: true });

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "POST https://home.example.com/api/talk",
      "PATCH https://home.example.com/api/rooms/5",
      "GET https://home.example.com/api/threads/task%3A15",
      "GET https://home.example.com/api/agents?space=2&includeDisabled=false",
      "GET https://home.example.com/api/acp-registry?q=a%26b&device=Home+%28PC%29&refresh=true",
      "DELETE https://home.example.com/api/providers/Home%20(PC)/work",
      "DELETE https://home.example.com/api/pools/home-pool",
      "DELETE https://home.example.com/api/compute/policies/default",
      "GET https://home.example.com/api/runner/sessions?task=9&direct=1",
    ]);
    expect(calls[0]?.headers.get(LITE_TOKEN_HEADER)).toBe("tok-lite");
    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer tok-wave1c");
    expect(JSON.parse(calls[0]?.rawBody ?? "{}")).toEqual({ text: "Hi", room: 5, files: [normalizedImageFile] });
    expect(JSON.parse(calls[1]?.rawBody ?? "{}")).toEqual({ groupBrief: null });
  });

  it("propagates ApiError and AbortSignal cancellations cleanly", async () => {
    const controller = new AbortController();
    const { http } = makeWireHttp((req) => {
      if (req.signal?.aborted) {
        return Promise.reject(new DOMException("Aborted", "AbortError"));
      }
      if (req.url.includes("/api/threads/task%3A99")) {
        return jsonResponse(404, { error: "HTTP 404" });
      }
      return jsonResponse(409, { error: "conflict" });
    });

    const threads = createThreadsClient(http);
    const providers = createProvidersClient(http);

    let threadErr: unknown;
    try {
      await threads.get("task:99");
    } catch (err) {
      threadErr = err;
    }
    expect(threadErr).toBeInstanceOf(ApiError);
    expect(isUnsupportedThreadRoute(threadErr)).toBe(true);

    await expect(providers.create({ device: "mac", id: "dup", driver: "claude", label: "Dup" })).rejects.toMatchObject({
      name: "ApiError",
      status: 409,
      message: "conflict",
    });

    controller.abort(new Error("caller canceled"));
    await expect(threads.list({}, controller.signal)).rejects.toThrow("Aborted");
  });

  it("re-exports all 5 factories, path helpers, and constants from both endpoints barrel and package root", () => {
    expect(endpointsBarrel.createChatClient).toBe(createChatClient);
    expect(endpointsBarrel.createThreadsClient).toBe(createThreadsClient);
    expect(endpointsBarrel.createAgentsClient).toBe(createAgentsClient);
    expect(endpointsBarrel.createProvidersClient).toBe(createProvidersClient);
    expect(endpointsBarrel.createSessionsClient).toBe(createSessionsClient);
    expect(endpointsBarrel.threadPath).toBe(threadPath);
    expect(endpointsBarrel.roomSteerPath).toBe(roomSteerPath);

    expect(rootBarrel.createChatClient).toBe(createChatClient);
    expect(rootBarrel.createThreadsClient).toBe(createThreadsClient);
    expect(rootBarrel.createAgentsClient).toBe(createAgentsClient);
    expect(rootBarrel.createProvidersClient).toBe(createProvidersClient);
    expect(rootBarrel.createSessionsClient).toBe(createSessionsClient);
    expect(rootBarrel.threadPath).toBe(endpointsBarrel.threadPath);
    expect(rootBarrel.roomSteerPath).toBe(roomSteerPath);
    expect(rootBarrel.fileForSend).toBe(fileForSend);
    expect(rootBarrel.isUnsupportedThreadRoute).toBe(isUnsupportedThreadRoute);
    expect(rootBarrel.CHAT_HISTORY_PATH).toBe("/api/history");
    expect(rootBarrel.CHAT_TALK_PATH).toBe("/api/talk");
    expect(rootBarrel.CHAT_SEEN_PATH).toBe("/api/seen");
    expect(rootBarrel.THREADS_PATH).toBe("/api/threads");
    expect(rootBarrel.AGENTS_PATH).toBe("/api/agents");
    expect(rootBarrel.APPROVERS_PATH).toBe("/api/approvers");
    expect(rootBarrel.TRUSTED_REQUESTERS_PATH).toBe("/api/trusted-requesters");
    expect(rootBarrel.PROVIDERS_PATH).toBe("/api/providers");
    expect(rootBarrel.ACP_REGISTRY_PATH).toBe("/api/acp-registry");
    expect(rootBarrel.PROVIDER_PREFERENCES_PATH).toBe("/api/providers/preferences");
    expect(rootBarrel.POOLS_PATH).toBe("/api/pools");
    expect(rootBarrel.POOL_FAILOVER_HISTORY_PATH).toBe("/api/pools/failover-history");
    expect(rootBarrel.RUNNER_SESSIONS_PATH).toBe("/api/runner/sessions");
    expect(rootBarrel.RUNNER_FOLDERS_PATH).toBe("/api/runner/folders");
    expect(rootBarrel.RUNNER_BRANCHES_PATH).toBe("/api/runner/branches");
  });
});
