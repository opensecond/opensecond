// License: PolyForm-Noncommercial-1.0.0

import type { ChatFile, Machine, ThreadDetail } from "@opensecond/api-types";
import { describe, expect, it, vi } from "vitest";
import { CHUNK_UPLOAD_THRESHOLD_BYTES, memoryFileSliceSource, type FileSliceSource } from "../chunkedUpload";
import { ApiError } from "../errors";
import type { Query } from "../fetch";
import { createOpenSecondHttp, type EtagJsonResult, type OpenSecondHttp, type RequestOptions } from "../http";
import * as rootBarrel from "../index";
import { LOOKING_HEADER } from "../wire";
import {
  AUTH_PAIR_NEW_PATH,
  AUTH_PAIR_PATH,
  AUTH_PAIR_SEALED_ACCOUNT_PATH,
  AUTH_PAIR_SEALED_FINISH_PATH,
  AUTH_PAIR_SEALED_START_PATH,
  AUTH_PAIR_TIMEOUT_MS,
  AUTH_REFRESH_PATH,
  AUTH_REFRESH_TIMEOUT_MS,
  AUTH_STATUS_PATH,
  CONNECT_LINK_STATEMENT_PATH,
  SETUP_PATH,
  createAuthClient,
  type AuthHttp,
} from "./auth";
import {
  DEVICES_ENGINE_SETUP_TIMEOUT_MS,
  DEVICES_JOB_ACTION_TIMEOUT_MS,
  DEVICES_MAC_LOCK_TIMEOUT_MS,
  DEVICES_MAC_TIMEOUT_MS,
  DEVICES_PATH,
  JOBS_PATH,
  JOBS_STOP_PATH,
  LIVE_ACTIVITY_PATH,
  MACHINES_PATH,
  MAC_LOCK_PATH,
  MAC_PATH,
  RUNNERS_PATH,
  RUNNER_CODES_PATH,
  createDevicesClient,
  runnerPath,
  runnerSetupEngineJobPath,
  runnerSetupEnginePath,
  type DevicesHttp,
} from "./devices";
import {
  FILES_CHUNK_STATUS_TIMEOUT_MS,
  FILES_CHUNK_TIMEOUT_MS,
  FILES_DOWNLOAD_TIMEOUT_MS,
  FILES_PATH_PREFIX,
  FILES_TRANSCRIBE_TIMEOUT_MS,
  FILES_UPLOAD_TIMEOUT_MS,
  TRANSCRIBE_PATH,
  UPLOADS_CHUNKS_PATH,
  UPLOADS_PATH,
  artifactPath,
  artifactThumbPath,
  createFilesClient,
  uploadChunkStatusPath,
  uploadedFilePath,
  type FilesHttp,
} from "./files";
import * as endpointsBarrel from "./index";
import { NOTES_PATH, createNotesClient, type NotesHttp } from "./notes";
import {
  EXTERNAL_PLUGINS_PATH,
  EXTERNAL_PLUGIN_INSTALL_PATH,
  PLUGINS_PATH,
  createPluginsClient,
  externalPluginApprovePath,
  externalPluginPath,
  externalPluginProbePath,
  externalPluginProxyPath,
  type PluginsHttp,
} from "./plugins";
import {
  GOALS_COMPASS_PATH,
  SCOPES_UNSUPPORTED,
  createScopesClient,
  goalLinksPath,
  goalNudgeSnoozePath,
  goalPath,
  isUnsupportedScopeError,
  type ScopesHttp,
} from "./scopes";
import {
  BUILTIN_AI_PATH,
  BUILTIN_AI_TEST_PATH,
  EMBER_NAME_PATH,
  ENVIRONMENTS_CHECK_PATH,
  ENVIRONMENTS_PATH,
  FACTS_PATH,
  FACT_FORGET_PATH,
  INTAKE_PRIVACY_PATH,
  LITE_TOKEN_PATH,
  ONBOARDING_DISMISS_PATH,
  ONBOARDING_PATH,
  ONBOARDING_SEED_PATH,
  SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS,
  SETTINGS_ENV_CHECK_TIMEOUT_MS,
  SETTINGS_PATH,
  SETTINGS_REQUEST_TIMEOUT_MS,
  SWITCHES_PATH,
  THEME_PATH,
  USAGE_CHECK_PATH,
  WAITLISTS_PATH,
  createSettingsClient,
  onboardingStepOpenPath,
  onboardingStepPath,
  roomTargetPath,
  waitlistPath,
  type SettingsHttp,
} from "./settings";
import {
  CONNECT_PROBE_PATH,
  HEALTH_PATH,
  HEALTH_REQUEST_TIMEOUT_MS,
  LOOP_PATH,
  STATE_PATH,
  STATE_REQUEST_TIMEOUT_MS,
  SYNC_PATH,
  createStateClient,
  type StateHttp,
} from "./state";
import {
  SCHEDULED_PATH,
  TASKS_PARSE_PATH,
  TASKS_PATH,
  TASKS_QUERY_PATH,
  TASKS_REQUEST_TIMEOUT_MS,
  TASK_VIEWS_PATH,
  createTasksClient,
  taskMessagePath,
  taskPath,
  taskViewPath,
  type TasksHttp,
} from "./tasks";

interface FakeCall {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "SEND" | "JSON" | "GET_ETAG";
  path: string;
  query?: Query;
  body?: unknown;
  options?: unknown;
}

type CombinedFakeHttp = AuthHttp &
  SettingsHttp &
  StateHttp &
  DevicesHttp &
  NotesHttp &
  TasksHttp &
  ScopesHttp &
  PluginsHttp &
  FilesHttp &
  Pick<OpenSecondHttp, "put" | "patch" | "delete">;

function makeFakeHttp(
  responder: (call: FakeCall) => unknown = () => ({ ok: true }),
  extras?: { baseUrl?: string; openFileSlice?: FilesHttp["openFileSlice"] },
) {
  const calls: FakeCall[] = [];
  const record = <T>(call: FakeCall): Promise<T> => {
    calls.push(call);
    try {
      return Promise.resolve(responder(call) as T);
    } catch (error) {
      return Promise.reject(error instanceof Error ? error : new Error(String(error)));
    }
  };
  const http: CombinedFakeHttp = {
    baseUrl: extras?.baseUrl ?? "https://server.example.com",
    openFileSlice: extras?.openFileSlice,
    get: <T>(path: string, query?: Query, options?: Omit<RequestOptions, "query">) => record<T>({ method: "GET", path, query, options }),
    getWithEtag: <T>(path: string, query?: Query, options?: Omit<RequestOptions, "query" | "method">) =>
      record<EtagJsonResult<T>>({ method: "GET_ETAG", path, query, options }),
    post: <T>(path: string, json?: unknown, options?: Omit<RequestOptions, "json">) =>
      record<T>({ method: "POST", path, body: json, options }),
    put: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PUT", path, body: json, options }),
    patch: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PATCH", path, body: json, options }),
    delete: <T>(path: string, options?: Omit<RequestOptions, "method">) => record<T>({ method: "DELETE", path, options }),
    send: (path: string, options?: RequestOptions) => record<Response>({ method: "SEND", path, query: options?.query, options }),
    json: <T>(path: string, options?: RequestOptions) =>
      record<T>({ method: "JSON", path, query: options?.query, body: options?.body ?? options?.json, options }),
    fileUrl: (path: string) => `https://server.example.com${path}?token=tok-1c`,
    fileSource: (path: string) => ({ uri: `https://server.example.com${path}`, headers: { Authorization: "Bearer tok-1c" } }),
  };
  return { http, calls };
}

interface CapturedFetch {
  url: string;
  method: string;
  headers: Headers;
  rawBody: string | undefined;
  byteLength: number | undefined;
  signal: AbortSignal | null | undefined;
}

function makeWireHttp(
  handler: (req: CapturedFetch) => Response | Promise<Response>,
  extras?: { openFileSlice?: FilesHttp["openFileSlice"]; uploadFile?: Parameters<typeof createOpenSecondHttp>[0]["uploadFile"] },
) {
  const calls: CapturedFetch[] = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    const body = init.body;
    const req: CapturedFetch = {
      url,
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      rawBody: typeof body === "string" ? body : undefined,
      byteLength:
        body instanceof Uint8Array
          ? body.byteLength
          : body instanceof ArrayBuffer
            ? body.byteLength
            : typeof body === "string"
              ? body.length
              : undefined,
      signal: init.signal,
    };
    calls.push(req);
    return Promise.resolve(handler(req));
  });
  const http = createOpenSecondHttp({
    baseUrl: () => "https://server.example.com",
    fetch,
    auth: {
      accessToken: () => Promise.resolve("tok-wave1c"),
      currentAccess: () => "tok-wave1c",
      noteResponse: () => undefined,
    },
    openFileSlice: extras?.openFileSlice,
    uploadFile: extras?.uploadFile,
  });
  return { http, calls };
}

function jsonResponse(status: number, payload: unknown, headers?: Record<string, string>): Response {
  const initHeaders: Record<string, string> = { ...(headers ?? {}) };
  if (status !== 204 && status !== 304 && !("Content-Type" in initHeaders)) {
    initHeaders["Content-Type"] = "application/json";
  }
  return new Response(status === 204 || status === 304 ? null : JSON.stringify(payload), {
    status,
    headers: Object.keys(initHeaders).length > 0 ? initHeaders : undefined,
  });
}

const sampleFile: ChatFile = {
  name: "photo.png",
  url: "/uploads/photo-1.png",
  kind: "image",
  path: "/uploads/photo-1.png",
  width: 640,
  height: 480,
  thumbhash: "hash-abc",
};

const sampleNormalizedFile = {
  name: "photo.png",
  url: "/uploads/photo-1.png",
  kind: "image",
  path: "/uploads/photo-1.png",
  width: 640,
  height: 480,
  thumbhash: "hash-abc",
};

const sampleMachine: Machine = {
  id: "mac-1",
  name: "Studio Mac",
  state: "ok",
  status: "ok",
  warnings: [],
  sessions: [],
};

const sampleThreadDetail: ThreadDetail = {
  id: 42,
  handle: "thread-42",
  spaceId: 2,
  channelId: 5,
  title: "Updated title",
  status: "active",
  statusLabel: "Working",
  statusSummary: "In progress",
  activity: "idle",
  surface: "channel",
  threadGroup: "working",
  threadState: "ready",
  pinned: false,
  createdAt: "2026-12-28T00:00:00.000Z",
  updatedAt: "2026-12-28T01:00:00.000Z",
  work: {
    taskId: 7,
    key: "T-7",
    owner: "owner",
    taskStatus: "working",
    priority: 1,
    hard: false,
    today: true,
    tracked: true,
    ultra: false,
  },
};

describe("remaining REST endpoint clients (structural fake http)", () => {
  it("auth client routes all pairing, sealed pairing, refresh, setup, and link-statement calls", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const auth = createAuthClient(http);

    await auth.status();
    await auth.status(controller.signal);
    await auth.pair({ code: "ABCD-EFGH", name: "Laptop", model: "desktop" }, controller.signal);
    await auth.mintPairingCode(controller.signal);
    await auth.refresh({ refresh: "ref-1", install: "inst-1" });
    await auth.sealedPairStart({ shares: ["s1", "s2", "s3", "s4"] });
    await auth.sealedPairFinish({ slot: 0, confirm: "c1", name: "Laptop", model: "desktop" });
    await auth.sealedPairAccount({ accountToken: "acct-1", name: "Laptop", model: "desktop" });
    await auth.getSetup(controller.signal);
    await auth.linkStatement({ account: "owner@example.com", relayDomain: "relay.example.com" });

    expect(calls).toEqual([
      { method: "GET", path: AUTH_STATUS_PATH, query: undefined, options: undefined },
      { method: "GET", path: AUTH_STATUS_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: AUTH_PAIR_PATH,
        body: { code: "ABCD-EFGH", name: "Laptop", model: "desktop" },
        options: { signal: controller.signal, timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      },
      { method: "POST", path: AUTH_PAIR_NEW_PATH, body: {}, options: { signal: controller.signal } },
      {
        method: "POST",
        path: AUTH_REFRESH_PATH,
        body: { refresh: "ref-1", install: "inst-1" },
        options: { timeoutMs: AUTH_REFRESH_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: AUTH_PAIR_SEALED_START_PATH,
        body: { shares: ["s1", "s2", "s3", "s4"] },
        options: { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: AUTH_PAIR_SEALED_FINISH_PATH,
        body: { slot: 0, confirm: "c1", name: "Laptop", model: "desktop" },
        options: { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: AUTH_PAIR_SEALED_ACCOUNT_PATH,
        body: { accountToken: "acct-1", name: "Laptop", model: "desktop" },
        options: { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      },
      { method: "GET", path: SETUP_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: CONNECT_LINK_STATEMENT_PATH,
        body: { account: "owner@example.com", relayDomain: "relay.example.com" },
        options: undefined,
      },
    ]);
  });

  it("settings client covers settings, theme, ember, room target, privacy, switches, environments, onboarding, and facts", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const settings = createSettingsClient(http);

    await settings.apply({ showContextIndicator: true }, controller.signal);
    await settings.getTheme(controller.signal);
    await settings.setTheme({ preset: "ember" });
    await settings.previewTheme("#e0501e", controller.signal);
    await settings.getEmberName();
    await settings.renameEmber(null);
    await settings.getRoomTarget(7, controller.signal);
    await settings.setRoomTarget(7, { target: "auto" });
    await settings.getBuiltinAi();
    await settings.setBuiltinAi({ mode: "ember_lite" });
    await settings.testBuiltinAi();
    await settings.testBuiltinAi({ mode: "custom" }, controller.signal);
    await settings.getIntakePrivacy();
    await settings.setIntakePrivacy({ localOnlyRooms: [7] });
    await settings.putLiteToken("lite-1");
    await settings.getSwitches();
    await settings.setSwitch({ kind: "skill", name: "notes", on: true });
    await settings.getEnvironments(controller.signal);
    await settings.checkEnvironment({ id: "env-1", kind: "recheck" });
    await settings.checkUsage();
    await settings.listWaitlists();
    await settings.joinWaitlist("cloud vm/alpha");
    await settings.getOnboarding();
    await settings.seedOnboarding();
    await settings.applyOnboardingStep("first_task", "ack");
    await settings.openOnboardingStep("first_task");
    expect(onboardingStepPath("step/1")).toBe("/api/onboarding/steps/step%2F1");
    expect(onboardingStepOpenPath("step/1")).toBe("/api/onboarding/steps/step%2F1/open");
    await settings.dismissOnboarding();
    await settings.getFacts();
    await settings.getFacts({ spaceId: 3 }, controller.signal);
    await settings.getFactForgetPreview("health/sleep", controller.signal);

    expect(calls).toEqual([
      {
        method: "POST",
        path: SETTINGS_PATH,
        body: { showContextIndicator: true },
        options: { signal: controller.signal, timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: THEME_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: THEME_PATH, body: { preset: "ember" }, options: undefined },
      { method: "POST", path: THEME_PATH, body: { accent: "#e0501e", preview: true }, options: { signal: controller.signal } },
      { method: "GET", path: EMBER_NAME_PATH, query: undefined, options: undefined },
      { method: "POST", path: EMBER_NAME_PATH, body: { name: null }, options: undefined },
      { method: "GET", path: "/api/rooms/7/target", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/rooms/7/target", body: { target: "auto" }, options: undefined },
      { method: "GET", path: BUILTIN_AI_PATH, query: undefined, options: undefined },
      { method: "PUT", path: BUILTIN_AI_PATH, body: { mode: "ember_lite" }, options: undefined },
      { method: "POST", path: BUILTIN_AI_TEST_PATH, body: {}, options: { timeoutMs: SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS } },
      {
        method: "POST",
        path: BUILTIN_AI_TEST_PATH,
        body: { mode: "custom" },
        options: { signal: controller.signal, timeoutMs: SETTINGS_BUILTIN_AI_TEST_TIMEOUT_MS },
      },
      { method: "GET", path: INTAKE_PRIVACY_PATH, query: undefined, options: undefined },
      { method: "PUT", path: INTAKE_PRIVACY_PATH, body: { localOnlyRooms: [7] }, options: undefined },
      { method: "PUT", path: LITE_TOKEN_PATH, body: { token: "lite-1" }, options: undefined },
      { method: "GET", path: SWITCHES_PATH, query: undefined, options: undefined },
      {
        method: "POST",
        path: SWITCHES_PATH,
        body: { kind: "skill", name: "notes", on: true },
        options: { timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: ENVIRONMENTS_PATH,
        query: undefined,
        options: { signal: controller.signal, timeoutMs: SETTINGS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: ENVIRONMENTS_CHECK_PATH,
        body: { id: "env-1", kind: "recheck" },
        options: { timeoutMs: SETTINGS_ENV_CHECK_TIMEOUT_MS },
      },
      { method: "POST", path: USAGE_CHECK_PATH, body: {}, options: undefined },
      { method: "GET", path: WAITLISTS_PATH, query: undefined, options: undefined },
      { method: "PUT", path: "/api/waitlist/cloud%20vm%2Falpha", body: {}, options: undefined },
      { method: "GET", path: ONBOARDING_PATH, query: undefined, options: undefined },
      { method: "POST", path: ONBOARDING_SEED_PATH, body: {}, options: undefined },
      { method: "POST", path: "/api/onboarding/steps/first_task", body: { action: "ack" }, options: undefined },
      { method: "POST", path: "/api/onboarding/steps/first_task/open", body: {}, options: undefined },
      { method: "POST", path: ONBOARDING_DISMISS_PATH, body: {}, options: undefined },
      { method: "GET", path: FACTS_PATH, query: undefined, options: undefined },
      { method: "GET", path: FACTS_PATH, query: { spaceId: 3 }, options: { signal: controller.signal } },
      { method: "GET", path: FACT_FORGET_PATH, query: { id: "health/sleep" }, options: { signal: controller.signal } },
    ]);
  });

  it("state client handles state/sync ETags, looking header, health compatibility, loop, and connect probe", async () => {
    const controller = new AbortController();
    let healthPayload = { ok: true, lag: 3, apiVersion: 1, minApiVersion: 1 };
    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === HEALTH_PATH) return healthPayload;
      return { status: 200, etag: 'W/"v1"', data: { ok: true } };
    });
    const state = createStateClient(http);

    await state.getState();
    await state.getState({ room: 9, slim: true, looking: true, etag: 'W/"abc"', asAgent: " lead ", signal: controller.signal });
    await state.sync();
    await state.sync({
      since: 42,
      rooms: [1, 2, 5],
      limit: 100,
      roomsLimit: 10,
      messagesPerRoom: 25,
      includeSummaries: true,
      asAgent: "ops",
      etag: 'W/"s1"',
      signal: controller.signal,
    });
    await state.sync({ rooms: " 3,4 " });
    await state.health(controller.signal);
    expect((await state.checkHealthCompatibility()).compatibility).toBe("ok");
    healthPayload = { ok: true, lag: 2, apiVersion: 5, minApiVersion: 99 };
    expect((await state.checkHealthCompatibility()).compatibility).toBe("client_too_old");
    healthPayload = { ok: true, lag: 2, apiVersion: 0, minApiVersion: 1 };
    // apiVersion 0 falls back to unstated version 1 in compat.ts
    expect((await state.checkHealthCompatibility()).compatibility).toBe("ok");
    await state.loopReport(controller.signal);
    await state.probeConnect("nonce-1", "direct", controller.signal);

    expect(calls.slice(0, 6)).toEqual([
      { method: "GET_ETAG", path: STATE_PATH, query: undefined, options: { timeoutMs: STATE_REQUEST_TIMEOUT_MS } },
      {
        method: "GET_ETAG",
        path: STATE_PATH,
        query: { room: 9, slim: 1, asAgent: "lead" },
        options: {
          timeoutMs: STATE_REQUEST_TIMEOUT_MS,
          ifNoneMatch: 'W/"abc"',
          headers: { [LOOKING_HEADER]: "9" },
          signal: controller.signal,
        },
      },
      { method: "GET_ETAG", path: SYNC_PATH, query: undefined, options: { timeoutMs: STATE_REQUEST_TIMEOUT_MS } },
      {
        method: "GET_ETAG",
        path: SYNC_PATH,
        query: { since: 42, rooms: "1,2,5", limit: 100, roomsLimit: 10, messagesPerRoom: 25, includeSummaries: true, asAgent: "ops" },
        options: { timeoutMs: STATE_REQUEST_TIMEOUT_MS, ifNoneMatch: 'W/"s1"', signal: controller.signal },
      },
      {
        method: "GET_ETAG",
        path: SYNC_PATH,
        query: { rooms: "3,4" },
        options: { timeoutMs: STATE_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: HEALTH_PATH, query: undefined, options: { signal: controller.signal, timeoutMs: HEALTH_REQUEST_TIMEOUT_MS } },
    ]);
    expect(calls.slice(-2)).toEqual([
      { method: "GET", path: LOOP_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: CONNECT_PROBE_PATH, query: { nonce: "nonce-1", kind: "direct" }, options: { signal: controller.signal } },
    ]);
  });

  it("devices client covers push, live activity, revoke, machines normalization, mac, runners, engine setup, and jobs", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === MACHINES_PATH) return { machines: [sampleMachine] };
      return { ok: true };
    });
    const devices = createDevicesClient(http);

    await devices.registerPush({ token: "fcm-1", platform: "android" });
    await devices.registerLiveActivity({ token: "apns-1", activityKey: "task-7", env: "sandbox" });
    await devices.removeLiveActivity();
    await devices.removeLiveActivity("task-7");
    await devices.revokeDevice(12);
    const withHistory = await devices.listMachines();
    expect(withHistory.machines[0]?.history).toBeUndefined();
    const withoutHistory = await devices.listMachines({ history: false }, controller.signal);
    expect(withoutHistory.machines[0]?.history).toEqual([]);
    await devices.getMacStatus(controller.signal);
    await devices.lockMac();
    await devices.listRunners(controller.signal);
    await devices.createRunnerCode();
    await devices.createRunnerCode({ server: "https://server.example.com" });
    await devices.forgetRunner("Studio Mac/1");
    await devices.startEngineSetup("Studio Mac", "claude");
    await devices.startEngineSetup("Studio Mac", { engine: "codex" });
    await devices.getEngineSetup("Studio Mac", "job/9", controller.signal);
    await devices.listJobs();
    await devices.listJobs({ fresh: true }, controller.signal);
    await devices.stopJob("job-9");

    expect(calls).toEqual([
      { method: "POST", path: DEVICES_PATH, body: { token: "fcm-1", platform: "android" }, options: undefined },
      {
        method: "POST",
        path: LIVE_ACTIVITY_PATH,
        body: { token: "apns-1", activityKey: "task-7", env: "sandbox" },
        options: undefined,
      },
      { method: "DELETE", path: LIVE_ACTIVITY_PATH, options: undefined },
      { method: "DELETE", path: LIVE_ACTIVITY_PATH, options: { query: { activityKey: "task-7" } } },
      { method: "POST", path: SETTINGS_PATH, body: { authRevoke: 12 }, options: undefined },
      { method: "GET", path: MACHINES_PATH, query: undefined, options: undefined },
      { method: "GET", path: MACHINES_PATH, query: { history: 0 }, options: { signal: controller.signal } },
      { method: "GET", path: MAC_PATH, query: undefined, options: { signal: controller.signal, timeoutMs: DEVICES_MAC_TIMEOUT_MS } },
      { method: "POST", path: MAC_LOCK_PATH, body: {}, options: { timeoutMs: DEVICES_MAC_LOCK_TIMEOUT_MS } },
      { method: "GET", path: RUNNERS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: RUNNER_CODES_PATH, body: {}, options: undefined },
      { method: "POST", path: RUNNER_CODES_PATH, body: { server: "https://server.example.com" }, options: undefined },
      { method: "DELETE", path: "/api/runners/Studio%20Mac%2F1", options: undefined },
      {
        method: "POST",
        path: "/api/runners/Studio%20Mac/setup-engine",
        body: { engine: "claude" },
        options: { timeoutMs: DEVICES_ENGINE_SETUP_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/runners/Studio%20Mac/setup-engine",
        body: { engine: "codex" },
        options: { timeoutMs: DEVICES_ENGINE_SETUP_TIMEOUT_MS },
      },
      {
        method: "GET",
        path: "/api/runners/Studio%20Mac/setup-engine/job%2F9",
        query: undefined,
        options: { signal: controller.signal },
      },
      { method: "GET", path: JOBS_PATH, query: undefined, options: undefined },
      { method: "GET", path: JOBS_PATH, query: { fresh: 1 }, options: { signal: controller.signal } },
      { method: "POST", path: JOBS_STOP_PATH, body: { id: "job-9" }, options: { timeoutMs: DEVICES_JOB_ACTION_TIMEOUT_MS } },
    ]);
  });

  it("notes client lists and saves quick notes", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const notes = createNotesClient(http);

    await notes.list(controller.signal);
    await notes.save({ uid: "note-1", text: "Remember milk" });

    expect(calls).toEqual([
      { method: "GET", path: NOTES_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: NOTES_PATH, body: { uid: "note-1", text: "Remember milk" }, options: undefined },
    ]);
  });

  it("tasks client covers task CRUD, thread-first rename/message fallback, query/parse, views, and scheduled items", async () => {
    const controller = new AbortController();
    let threadStatus: number | null = null;
    const { http, calls } = makeFakeHttp((call) => {
      if (call.path === TASKS_PATH && call.method === "GET") return { tasks: [{ id: 7, key: "T-7", title: "Ship" }] };
      if (call.path === TASK_VIEWS_PATH && call.method === "GET") return { views: [{ id: 1, name: "Inbox" }] };
      if (call.path.startsWith("/api/threads/")) {
        if (threadStatus !== null) throw new ApiError(threadStatus, `HTTP ${threadStatus}`);
        if (call.method === "PATCH") return sampleThreadDetail;
        if (call.method === "POST") return { ok: true, delivery: "worker", sessionId: "s-1", queued: true };
      }
      return { ok: true };
    });
    const tasks = createTasksClient(http);

    expect(
      await tasks.list(
        {
          q: "ship",
          limit: 25,
          project: "none",
          closed: true,
          archived: true,
          area: 4,
          status: ["working", "waiting"],
          owner: "owner",
          spaceId: 2,
          channelId: 5,
        },
        controller.signal,
      ),
    ).toEqual([{ id: 7, key: "T-7", title: "Ship" }]);
    await tasks.create({ title: "New", body: "Details", spaceId: 2, channelId: 5 });
    await tasks.get(7, controller.signal);
    await tasks.patch(7, { spaceId: 3 });

    const renamedViaThread = await tasks.rename(7, "Updated title", 42);
    expect(renamedViaThread.id).toBe(7);
    expect(renamedViaThread.threadRoom).toBe(42);
    expect(renamedViaThread.title).toBe("Updated title");

    const msgViaThread = await tasks.message(7, { text: "Ping", files: [sampleFile] });
    expect(msgViaThread).toEqual({ ok: true, to: "worker", session: "s-1", queued: true });

    threadStatus = 404;
    await tasks.rename(7, "Fallback title");
    await tasks.message(7, { text: "Fallback msg" });

    threadStatus = 400;
    await expect(tasks.rename(7, "Bad")).rejects.toMatchObject({ status: 400 });
    await expect(tasks.message(7, { text: "Bad" })).rejects.toMatchObject({ status: 400 });

    await tasks.query({ limit: 10 }, controller.signal);
    await tasks.parse("urgent today", true, controller.signal);
    await tasks.parse("urgent today", false, controller.signal);
    expect(await tasks.listViews(controller.signal)).toEqual([{ id: 1, name: "Inbox" }]);
    await tasks.createView({ name: "Focus", filter: {} });
    await tasks.updateView("view/1", { name: "Renamed" });
    await tasks.deleteView(9);
    await tasks.listScheduled(controller.signal);

    expect(calls[0]).toEqual({
      method: "GET",
      path: TASKS_PATH,
      query: {
        q: "ship",
        limit: 25,
        project: "none",
        closed: 1,
        archived: 1,
        area: 4,
        status: "working,waiting",
        owner: "owner",
        spaceId: 2,
        channelId: 5,
      },
      options: { signal: controller.signal },
    });
    expect(calls[4]).toEqual({ method: "PATCH", path: "/api/threads/42", body: { title: "Updated title" }, options: undefined });
    expect(calls[5]).toEqual({
      method: "POST",
      path: "/api/threads/task%3A7/messages",
      body: { text: "Ping", files: [sampleNormalizedFile] },
      options: { timeoutMs: TASKS_REQUEST_TIMEOUT_MS },
    });
    expect(calls[7]).toEqual({ method: "PATCH", path: "/api/tasks/7", body: { title: "Fallback title" }, options: undefined });
    expect(calls[9]).toEqual({
      method: "POST",
      path: "/api/tasks/7/message",
      body: { text: "Fallback msg", files: [] },
      options: { timeoutMs: TASKS_REQUEST_TIMEOUT_MS },
    });
    expect(calls[12]).toEqual({ method: "POST", path: TASKS_QUERY_PATH, body: { limit: 10 }, options: { signal: controller.signal } });
    expect(calls[13]).toEqual({
      method: "POST",
      path: TASKS_PARSE_PATH,
      body: { text: "urgent today", quick: true },
      options: { signal: controller.signal },
    });
    expect(calls[14]).toEqual({
      method: "POST",
      path: TASKS_PARSE_PATH,
      body: { text: "urgent today", quick: false },
      options: { signal: controller.signal, timeoutMs: TASKS_REQUEST_TIMEOUT_MS },
    });
    expect(calls[17]).toEqual({ method: "PATCH", path: "/api/task-views/view%2F1", body: { name: "Renamed" }, options: undefined });
    expect(calls[18]).toEqual({ method: "DELETE", path: "/api/task-views/9", options: undefined });
    expect(calls[19]).toEqual({ method: "GET", path: SCHEDULED_PATH, query: undefined, options: { signal: controller.signal } });
  });

  it("scopes client covers channels, roster, group info, goals, and unsupported-route translation", async () => {
    const controller = new AbortController();
    let failWith: ApiError | null = null;
    const { http, calls } = makeFakeHttp(() => {
      if (failWith) throw failWith;
      return { ok: true };
    });
    const scopes = createScopesClient(http);

    await scopes.createChannel({ name: "eng", visibility: "public", agents: [] });
    await scopes.getScope(5, controller.signal);
    await scopes.setAgents(5, { agents: [] });
    await scopes.setRoster(5, { agents: [] });
    await scopes.inviteGuest(5, { agent: "guest-1" });
    await scopes.star(5);
    await scopes.unstar(5);
    await scopes.addExternal(5, { name: "Contractor", address: "owner@example.com" });
    await scopes.revokeExternal(11);
    await scopes.patchRoom(5, { groupBrief: null });
    await scopes.deleteRoom(5);
    await scopes.getGroupInfo(5, controller.signal);
    await scopes.addMembers(5, { members: [] });
    await scopes.updateMember(5, "agent/alpha", { mode: "mention" });
    await scopes.removeMember(5, "agent/alpha");
    await scopes.getMentionCandidates(5, "  ops  ", controller.signal);
    await scopes.getMentionCandidates(5, "   ");

    await scopes.getGoalsCompass(controller.signal);
    await scopes.patchGoal(3, { title: "Ship v1" });
    await scopes.getGoalLinks(3, controller.signal);
    await scopes.putGoalLinks(3, [{ targetKind: "space", targetId: "2" }]);
    await scopes.addGoalLink(3, { targetKind: "channel", targetId: "5" });
    await scopes.deleteGoalLink(3, { targetKind: "task", targetId: "7" });
    await scopes.snoozeGoalNudge(3);
    await scopes.snoozeGoalNudge(3, { until: "2027-01-04" });

    expect(calls.slice(0, 17).map((c) => `${c.method} ${c.path}`)).toEqual([
      "POST /api/channels",
      "GET /api/rooms/5/scope",
      "PUT /api/rooms/5/agents",
      "PUT /api/rooms/5/roster",
      "POST /api/rooms/5/guests",
      "PUT /api/rooms/5/star",
      "DELETE /api/rooms/5/star",
      "POST /api/rooms/5/external",
      "DELETE /api/external/11",
      "PATCH /api/rooms/5",
      "DELETE /api/rooms/5",
      "GET /api/rooms/5/info",
      "POST /api/rooms/5/members",
      "PATCH /api/rooms/5/members/agent%2Falpha",
      "DELETE /api/rooms/5/members/agent%2Falpha",
      "GET /api/rooms/5/mention-candidates",
      "GET /api/rooms/5/mention-candidates",
    ]);
    expect(calls[15]?.query).toEqual({ q: "ops" });
    expect(calls[16]?.query).toBeUndefined();
    expect(calls.slice(17)).toEqual([
      { method: "GET", path: GOALS_COMPASS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/goals/3", body: { title: "Ship v1" }, options: undefined },
      { method: "GET", path: "/api/goals/3/links", query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: "/api/goals/3/links", body: { links: [{ targetKind: "space", targetId: "2" }] }, options: undefined },
      { method: "POST", path: "/api/goals/3/links", body: { targetKind: "channel", targetId: "5" }, options: undefined },
      { method: "DELETE", path: "/api/goals/3/links", options: { query: { targetKind: "task", targetId: "7" } } },
      { method: "POST", path: "/api/goals/3/nudge/snooze", body: {}, options: undefined },
      { method: "POST", path: "/api/goals/3/nudge/snooze", body: { until: "2027-01-04" }, options: undefined },
    ]);

    failWith = new ApiError(405, "Method Not Allowed");
    await expect(scopes.getScope(5)).rejects.toMatchObject({ status: 405, message: SCOPES_UNSUPPORTED });
    failWith = new ApiError(404, "HTTP 404");
    await expect(scopes.getScope(5)).rejects.toMatchObject({ status: 404, message: SCOPES_UNSUPPORTED });
    failWith = new ApiError(404, "no such room");
    await expect(scopes.getScope(5)).rejects.toMatchObject({ status: 404, message: "no such room" });
    expect(isUnsupportedScopeError(new ApiError(404, "Not Found"))).toBe(true);
    expect(isUnsupportedScopeError(new ApiError(404, "no such room"))).toBe(false);
  });

  it("plugins client covers core plugin registry and external plugin lifecycle/proxy routes", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const plugins = createPluginsClient(http);

    await plugins.list(controller.signal);
    await plugins.listExternal(controller.signal);
    await plugins.installExternal({ endpointUrl: "http://localhost:4100", probeOnly: true });
    await plugins.approveExternal("ext/1", { capabilities: ["read"], enable: true });
    await plugins.updateExternal("ext/1", { enabled: false });
    await plugins.probeExternal("ext/1");
    await plugins.deleteExternal("ext/1");
    await plugins.proxyExternal("ext/1", { path: "/status", method: "GET" }, controller.signal);

    expect(calls).toEqual([
      { method: "GET", path: PLUGINS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: EXTERNAL_PLUGINS_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: EXTERNAL_PLUGIN_INSTALL_PATH,
        body: { endpointUrl: "http://localhost:4100", probeOnly: true },
        options: undefined,
      },
      {
        method: "POST",
        path: "/api/plugins/external/ext%2F1/approve",
        body: { capabilities: ["read"], enable: true },
        options: undefined,
      },
      { method: "PATCH", path: "/api/plugins/external/ext%2F1", body: { enabled: false }, options: undefined },
      { method: "POST", path: "/api/plugins/external/ext%2F1/probe", body: {}, options: undefined },
      { method: "DELETE", path: "/api/plugins/external/ext%2F1", options: undefined },
      {
        method: "POST",
        path: "/api/plugins/external/ext%2F1/proxy",
        body: { path: "/status", method: "GET" },
        options: { signal: controller.signal },
      },
    ]);
  });

  it("files client handles chunked upload negotiation, 404/405 caching, byte slicing, MIME inference, and downloads", async () => {
    const controller = new AbortController();
    const bigBytes = new Uint8Array(CHUNK_UPLOAD_THRESHOLD_BYTES + 10);
    bigBytes.fill(7);
    const closeSmall = vi.fn();
    const smallSource: FileSliceSource = {
      size: 64,
      readSlice: () => Promise.resolve(new Uint8Array(64)),
      close: closeSmall,
    };

    let chunkResponseStatus = 200;
    const { http, calls } = makeFakeHttp(
      (call) => {
        if (call.method === "SEND" && call.path === UPLOADS_CHUNKS_PATH) {
          if (chunkResponseStatus === 404 || chunkResponseStatus === 405) {
            return new Response(null, { status: chunkResponseStatus });
          }
          const offset = Number(call.query?.offset ?? 0);
          const complete = call.query?.complete === "true";
          const bodyLen =
            call.options && (call.options as RequestOptions).body instanceof Uint8Array
              ? ((call.options as RequestOptions).body as Uint8Array).byteLength
              : 0;
          return jsonResponse(200, {
            ok: true,
            uploadId: "up-1",
            receivedBytes: offset + bodyLen,
            ...(complete ? { file: sampleFile } : {}),
          });
        }
        if (call.method === "SEND" && call.path.startsWith("/uploads/")) {
          return new Response("hello world", { status: 200 });
        }
        if (call.method === "JSON" && call.path === TRANSCRIBE_PATH) {
          return { ok: true, text: "transcribed" };
        }
        if (call.method === "JSON" && call.path === UPLOADS_PATH) {
          return call.query?.name === "empty.bin" ? { ok: true } : { ok: true, file: sampleFile };
        }
        return { uploadId: "up-1", receivedBytes: 32 };
      },
      {
        openFileSlice: (uri) => Promise.resolve(uri.includes("big") ? memoryFileSliceSource(bigBytes) : smallSource),
      },
    );
    const files = createFilesClient(http);

    // Above threshold: chunked upload succeeds
    const progress: number[] = [];
    expect(
      await files.uploadFileUri("file://big.bin", "big.bin", (f) => progress.push(f), {
        chunkBytes: CHUNK_UPLOAD_THRESHOLD_BYTES,
        retryDelayMs: () => 0,
      }),
    ).toEqual(sampleFile);
    expect(progress.at(-1)).toBe(1);
    expect(calls.filter((c) => c.path === UPLOADS_CHUNKS_PATH)).toHaveLength(2);

    // Below threshold: closes slice and uses single-shot upload
    expect(await files.uploadFileUri("file://small.bin", "small.bin", undefined, { signal: controller.signal })).toEqual(sampleFile);
    expect(closeSmall).toHaveBeenCalledTimes(1);

    // Upload bytes with non-zero byteOffset slice
    const backing = new Uint8Array([1, 2, 3, 4, 5]);
    const sliced = backing.subarray(2, 5);
    expect(await files.uploadBytes(sliced, "slice.bin")).toEqual(sampleFile);
    const sliceBody = (calls.at(-1)?.options as RequestOptions).body as Uint8Array;
    expect([...sliceBody]).toEqual([3, 4, 5]);

    await expect(files.uploadBytes(new ArrayBuffer(4), "empty.bin")).rejects.toMatchObject({
      name: "ApiError",
      status: 200,
      message: "Upload not stored",
    });

    await files.getChunkStatus("up/1", controller.signal);
    expect(calls.at(-1)).toEqual({
      method: "GET",
      path: "/api/uploads/chunks/up%2F1",
      query: undefined,
      options: { signal: controller.signal, timeoutMs: FILES_CHUNK_STATUS_TIMEOUT_MS },
    });

    // Transcribe URI + MIME inference across extensions
    expect(await files.transcribeFileUri("file://voice.m4a", "voice.m4a", ["Ember", "Ops"], controller.signal)).toBe("transcribed");
    for (const [name, expectedMime] of [
      ["a.wav", "audio/wav"],
      ["a.mp3", "audio/mpeg"],
      ["a.m4a", "audio/mp4"],
      ["a.ogg", "audio/ogg"],
      ["a.webm", "audio/webm"],
    ] as const) {
      await files.transcribeBytes(new Uint8Array([1, 2]), name);
      expect((calls.at(-1)?.options as RequestOptions).contentType).toBe(expectedMime);
    }

    // Download bytes/text + URL/source helpers
    const buf = await files.fetchBytes(uploadedFilePath("a b.png"), { query: { w: 320, fmt: "webp" }, signal: controller.signal });
    expect(new TextDecoder().decode(buf)).toBe("hello world");
    expect(calls.at(-1)).toEqual({
      method: "SEND",
      path: "/uploads/a%20b.png",
      query: { w: 320, fmt: "webp" },
      options: { method: "GET", query: { w: 320, fmt: "webp" }, timeoutMs: FILES_DOWNLOAD_TIMEOUT_MS, signal: controller.signal },
    });
    expect(await files.fetchText(uploadedFilePath("note.txt"))).toBe("hello world");
    expect(files.fileUrl("/uploads/a.png")).toBe("https://server.example.com/uploads/a.png?token=tok-1c");
    expect(files.fileSource("/uploads/a.png")).toEqual({
      uri: "https://server.example.com/uploads/a.png",
      headers: { Authorization: "Bearer tok-1c" },
    });

    // 404 on chunks falls back and caches unsupported origin so next big upload skips chunk negotiation
    chunkResponseStatus = 404;
    const chunksBefore = calls.filter((c) => c.path === UPLOADS_CHUNKS_PATH).length;
    await files.uploadFileUri("file://big.bin", "big.bin");
    expect(calls.filter((c) => c.path === UPLOADS_CHUNKS_PATH).length).toBe(chunksBefore + 1);
    await files.uploadFileUri("file://big.bin", "big.bin");
    expect(calls.filter((c) => c.path === UPLOADS_CHUNKS_PATH).length).toBe(chunksBefore + 1);
  });
});

describe("remaining REST endpoint clients (OpenSecondHttp end-to-end wire)", () => {
  it("sends headers, encodes URLs/queries, handles 304 Not Modified, 204 No Content, and chunked uploads over OpenSecondHttp", async () => {
    const chunkBytes = new Uint8Array(CHUNK_UPLOAD_THRESHOLD_BYTES + 16);
    chunkBytes.fill(42);
    const receivedChunks: Array<{ offset: number; len: number; complete: boolean }> = [];
    const { http, calls } = makeWireHttp(
      (req) => {
        if (req.url.includes("/api/state")) {
          return req.headers.get("If-None-Match") === 'W/"etag-1"'
            ? jsonResponse(304, null, { ETag: 'W/"etag-1"' })
            : jsonResponse(200, { room: 3 }, { ETag: 'W/"etag-1"' });
        }
        if (req.url.includes("/api/sync")) {
          return jsonResponse(304, null, { ETag: 'W/"sync-9"' });
        }
        if (req.method === "DELETE") {
          return jsonResponse(204, null);
        }
        if (req.url.includes("/api/uploads/chunks") && req.method === "POST") {
          const parsed = new URL(req.url);
          const offset = Number(parsed.searchParams.get("offset") ?? 0);
          const complete = parsed.searchParams.get("complete") === "true";
          const len = req.byteLength ?? 0;
          receivedChunks.push({ offset, len, complete });
          return jsonResponse(200, {
            ok: true,
            uploadId: "sess-1",
            receivedBytes: offset + len,
            ...(complete ? { file: sampleFile } : {}),
          });
        }
        if (req.url.includes("/api/uploads/chunks/sess-1")) {
          return jsonResponse(200, { uploadId: "sess-1", receivedBytes: CHUNK_UPLOAD_THRESHOLD_BYTES });
        }
        return jsonResponse(200, { ok: true });
      },
      {
        openFileSlice: () => Promise.resolve(memoryFileSliceSource(chunkBytes)),
      },
    );

    const state = createStateClient(http);
    const devices = createDevicesClient(http);
    const tasks = createTasksClient(http);
    const plugins = createPluginsClient(http);
    const files = createFilesClient(http);

    const notModState = await state.getState({ room: 3, slim: true, looking: true, etag: 'W/"etag-1"' });
    expect(notModState).toEqual({ status: 304, etag: 'W/"etag-1"' });
    const notModSync = await state.sync({ since: 5, rooms: [1, 3], etag: 'W/"sync-9"' });
    expect(notModSync).toEqual({ status: 304, etag: 'W/"sync-9"' });

    expect(await tasks.deleteView("saved view")).toBeUndefined();
    expect(await devices.forgetRunner("Studio Mac")).toBeUndefined();
    expect(await plugins.deleteExternal("ext plugin")).toBeUndefined();
    expect(await files.uploadFileUri("file://big.bin", "big.bin", undefined, { chunkBytes: CHUNK_UPLOAD_THRESHOLD_BYTES })).toEqual(
      sampleFile,
    );

    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer tok-wave1c");
    expect(calls[0]?.headers.get("If-None-Match")).toBe('W/"etag-1"');
    expect(calls[0]?.headers.get(LOOKING_HEADER)).toBe("3");
    expect(calls[0]?.url).toBe("https://server.example.com/api/state?room=3&slim=1");
    expect(calls[1]?.url).toBe("https://server.example.com/api/sync?since=5&rooms=1%2C3");
    expect(calls[2]?.url).toBe("https://server.example.com/api/task-views/saved%20view");
    expect(calls[3]?.url).toBe("https://server.example.com/api/runners/Studio%20Mac");
    expect(calls[4]?.url).toBe("https://server.example.com/api/plugins/external/ext%20plugin");
    expect(receivedChunks).toEqual([
      { offset: 0, len: CHUNK_UPLOAD_THRESHOLD_BYTES, complete: false },
      { offset: CHUNK_UPLOAD_THRESHOLD_BYTES, len: 16, complete: true },
    ]);
  });

  it("propagates ApiError statuses, { ok: false } bodies, fetchBytes error details, and AbortSignal cancellations", async () => {
    const controller = new AbortController();
    const { http } = makeWireHttp((req) => {
      if (req.signal?.aborted) {
        return Promise.reject(new DOMException("Aborted", "AbortError"));
      }
      if (req.url.includes("/api/notes")) return jsonResponse(400, { error: "note too long" });
      if (req.url.includes("/api/auth/pair")) return jsonResponse(401, { ok: false, error: "bad code" });
      if (req.url.includes("/api/plugins/external/ext-1/proxy")) return jsonResponse(403, { error: "capability denied" });
      if (req.url.includes("/api/uploads/missing")) return jsonResponse(404, { error: "missing blob" });
      if (req.url.includes("/api/theme")) return jsonResponse(200, { ok: false, error: "invalid accent" });
      return jsonResponse(409, { error: "conflict" });
    });

    const auth = createAuthClient(http);
    const settings = createSettingsClient(http);
    const notes = createNotesClient(http);
    const plugins = createPluginsClient(http);
    const files = createFilesClient(http);

    await expect(notes.save({ uid: "n1", text: "x" })).rejects.toMatchObject({ name: "ApiError", status: 400, message: "note too long" });
    await expect(auth.pair({ code: "0000" })).rejects.toMatchObject({ name: "ApiError", status: 401, message: "bad code" });
    await expect(plugins.proxyExternal("ext-1", { path: "/run" })).rejects.toMatchObject({
      name: "ApiError",
      status: 403,
      message: "capability denied",
    });
    await expect(files.fetchBytes("/api/uploads/missing")).rejects.toMatchObject({
      name: "ApiError",
      status: 404,
      message: "missing blob",
    });
    await expect(settings.setTheme({ accent: "nope" })).rejects.toMatchObject({
      name: "ApiError",
      status: 200,
      message: "invalid accent",
    });

    controller.abort(new Error("caller canceled"));
    await expect(notes.list(controller.signal)).rejects.toThrow("Aborted");
  });

  it("re-exports all 9 factories, constants, and path helpers cleanly from endpoints barrel and package root", () => {
    expect(endpointsBarrel.createAuthClient).toBe(createAuthClient);
    expect(endpointsBarrel.createSettingsClient).toBe(createSettingsClient);
    expect(endpointsBarrel.createStateClient).toBe(createStateClient);
    expect(endpointsBarrel.createDevicesClient).toBe(createDevicesClient);
    expect(endpointsBarrel.createNotesClient).toBe(createNotesClient);
    expect(endpointsBarrel.createTasksClient).toBe(createTasksClient);
    expect(endpointsBarrel.createScopesClient).toBe(createScopesClient);
    expect(endpointsBarrel.createPluginsClient).toBe(createPluginsClient);
    expect(endpointsBarrel.createFilesClient).toBe(createFilesClient);

    expect(rootBarrel.createAuthClient).toBe(createAuthClient);
    expect(rootBarrel.createSettingsClient).toBe(createSettingsClient);
    expect(rootBarrel.createStateClient).toBe(createStateClient);
    expect(rootBarrel.createDevicesClient).toBe(createDevicesClient);
    expect(rootBarrel.createNotesClient).toBe(createNotesClient);
    expect(rootBarrel.createTasksClient).toBe(createTasksClient);
    expect(rootBarrel.createScopesClient).toBe(createScopesClient);
    expect(rootBarrel.createPluginsClient).toBe(createPluginsClient);
    expect(rootBarrel.createFilesClient).toBe(createFilesClient);

    expect(rootBarrel.AUTH_STATUS_PATH).toBe("/api/auth/status");
    expect(rootBarrel.SETTINGS_PATH).toBe("/api/settings");
    expect(rootBarrel.HEALTH_PATH).toBe("/health");
    expect(rootBarrel.STATE_PATH).toBe("/api/state");
    expect(rootBarrel.SYNC_PATH).toBe("/api/sync");
    expect(rootBarrel.DEVICES_PATH).toBe("/api/devices");
    expect(rootBarrel.MACHINES_PATH).toBe("/api/machines");
    expect(rootBarrel.NOTES_PATH).toBe("/api/notes");
    expect(rootBarrel.TASKS_PATH).toBe("/api/tasks");
    expect(rootBarrel.TASK_VIEWS_PATH).toBe("/api/task-views");
    expect(rootBarrel.GOALS_COMPASS_PATH).toBe("/api/goals/compass");
    expect(rootBarrel.PLUGINS_PATH).toBe("/api/plugins");
    expect(rootBarrel.EXTERNAL_PLUGINS_PATH).toBe("/api/plugins/external");
    expect(rootBarrel.UPLOADS_PATH).toBe("/api/uploads");
    expect(rootBarrel.UPLOADS_CHUNKS_PATH).toBe("/api/uploads/chunks");
    expect(rootBarrel.FILES_PATH_PREFIX).toBe(FILES_PATH_PREFIX);
    expect(rootBarrel.FILES_PATH_PREFIX).toBe("/uploads/");
    expect(rootBarrel.TRANSCRIBE_PATH).toBe("/api/transcribe");
    expect(rootBarrel.roomTargetPath(3)).toBe(roomTargetPath(3));
    expect(rootBarrel.waitlistPath("a")).toBe(waitlistPath("a"));
    expect(rootBarrel.onboardingStepPath("s1")).toBe(onboardingStepPath("s1"));
    expect(rootBarrel.onboardingStepOpenPath("s1")).toBe(onboardingStepOpenPath("s1"));
    expect(rootBarrel.runnerPath("r1")).toBe(runnerPath("r1"));
    expect(rootBarrel.runnerSetupEnginePath("m1")).toBe(runnerSetupEnginePath("m1"));
    expect(rootBarrel.runnerSetupEngineJobPath("m1", "j1")).toBe(runnerSetupEngineJobPath("m1", "j1"));
    expect(rootBarrel.taskPath(7)).toBe(taskPath(7));
    expect(rootBarrel.taskMessagePath(7)).toBe(taskMessagePath(7));
    expect(rootBarrel.taskViewPath(7)).toBe(taskViewPath(7));
    expect(rootBarrel.goalPath(3)).toBe(goalPath(3));
    expect(rootBarrel.goalLinksPath(3)).toBe(goalLinksPath(3));
    expect(rootBarrel.goalNudgeSnoozePath(3)).toBe(goalNudgeSnoozePath(3));
    expect(rootBarrel.externalPluginPath("p1")).toBe(externalPluginPath("p1"));
    expect(rootBarrel.externalPluginApprovePath("p1")).toBe(externalPluginApprovePath("p1"));
    expect(rootBarrel.externalPluginProbePath("p1")).toBe(externalPluginProbePath("p1"));
    expect(rootBarrel.externalPluginProxyPath("p1")).toBe(externalPluginProxyPath("p1"));
    expect(rootBarrel.uploadChunkStatusPath("u1")).toBe(uploadChunkStatusPath("u1"));
    expect(rootBarrel.uploadedFilePath("f.png")).toBe(uploadedFilePath("f.png"));
    expect(rootBarrel.artifactPath(9)).toBe(artifactPath(9));
    expect(rootBarrel.artifactThumbPath(9)).toBe(artifactThumbPath(9));
    expect(rootBarrel.FILES_CHUNK_TIMEOUT_MS).toBe(FILES_CHUNK_TIMEOUT_MS);
    expect(rootBarrel.FILES_TRANSCRIBE_TIMEOUT_MS).toBe(FILES_TRANSCRIBE_TIMEOUT_MS);
    expect(rootBarrel.FILES_UPLOAD_TIMEOUT_MS).toBe(FILES_UPLOAD_TIMEOUT_MS);
  });
});
