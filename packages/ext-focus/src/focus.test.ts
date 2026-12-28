import type {
  FocusConfigUpdate,
  FocusConfigView,
  FocusExtractionStatusView,
  FocusFrameActionRequest,
  FocusRoomStateResponse,
  FocusStepMutationRequest,
  FocusSummaryResponse,
} from "@opensecond/api-types";
import { HOST_HTTP_TOKEN, ManifestValidationError, createClientKernel } from "@opensecond/client-kernel";
import type { HostHttpClient, HostHttpOptions } from "@opensecond/client-kernel/host";
import { describe, expect, it, vi } from "vitest";
import {
  FOCUS_PLUGIN_ID,
  FOCUS_ROOM_STORE_CONTRIBUTION_ID,
  FOCUS_ROUTE_ID,
  FOCUS_WORK_STRIP_CONTRIBUTION_POINT,
  builtinAiLinkLabel,
  builtinAiPlace,
  createFocusClient,
  createFocusExtension,
  createFocusManifest,
  createFocusRoomStore,
  extractEventRoomId,
  focusExplainer,
  focusHealthLine,
  focusOn,
  focusStatusLine,
  isStepDone,
  modeLabel,
  previewFocusState,
  readingMode,
  readingNotice,
  toggleUpdate,
  turnOnFocus,
  type RoomFocusStateProvider,
} from "./index";

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeStatus(over: Partial<FocusExtractionStatusView> = {}): FocusExtractionStatusView {
  return {
    enabled: true,
    mode: "auto_lite",
    configuredMode: "auto_lite",
    label: "Ember Lite",
    perceiveReady: false,
    structuredConfigured: false,
    abstainedTurns: 0,
    ...over,
  };
}

function makeRoomState(roomId: number, activeFrameId: string | null = `frame-${roomId}`): FocusRoomStateResponse {
  return {
    roomId,
    scopeId: `room:${roomId}`,
    activeFrameId,
    stack: activeFrameId ? [activeFrameId] : [],
    returnStack: [],
    edges: [],
    candidates: [],
    recentSignals: [],
    frames: [],
    steps: [],
    extraction: makeStatus(),
    updatedAt: 1,
  };
}

function makeSummary(): FocusSummaryResponse {
  return {
    activeFrames: 1,
    extraction: makeStatus(),
    initialized: true,
    routedTurns: 0,
    scopes: [],
    signalsScored: 0,
    taskFrontiers: [],
    taskSyncs: 0,
    totalCandidates: 0,
    totalFrames: 1,
  };
}

interface RecordedCall {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  body?: unknown;
  options?: HostHttpOptions;
}

function createMockHttp(handlers: {
  get?: (path: string, options?: HostHttpOptions) => Promise<unknown>;
  post?: (path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>;
  put?: (path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>;
  patch?: (path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>;
  delete?: (path: string, options?: HostHttpOptions) => Promise<unknown>;
}): { http: HostHttpClient; calls: RecordedCall[] } {
  const calls: RecordedCall[] = [];
  const http: HostHttpClient = {
    get<T>(path: string, options?: HostHttpOptions): Promise<T> {
      calls.push({ method: "GET", path, options });
      return (handlers.get ? handlers.get(path, options) : Promise.reject(new Error(`Unexpected GET ${path}`))) as Promise<T>;
    },
    post<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      calls.push({ method: "POST", path, body, options });
      return (handlers.post ? handlers.post(path, body, options) : Promise.reject(new Error(`Unexpected POST ${path}`))) as Promise<T>;
    },
    put<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      calls.push({ method: "PUT", path, body, options });
      return (handlers.put ? handlers.put(path, body, options) : Promise.reject(new Error(`Unexpected PUT ${path}`))) as Promise<T>;
    },
    patch<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      calls.push({ method: "PATCH", path, body, options });
      return (handlers.patch ? handlers.patch(path, body, options) : Promise.reject(new Error(`Unexpected PATCH ${path}`))) as Promise<T>;
    },
    delete<T>(path: string, options?: HostHttpOptions): Promise<T> {
      calls.push({ method: "DELETE", path, options });
      return (handlers.delete ? handlers.delete(path, options) : Promise.reject(new Error(`Unexpected DELETE ${path}`))) as Promise<T>;
    },
  };
  return { http, calls };
}

describe("createFocusManifest", () => {
  it("builds a valid default manifest", () => {
    const manifest = createFocusManifest();
    expect(manifest.id).toBe(FOCUS_PLUGIN_ID);
    expect(manifest.name).toBe("Focus");
    expect(manifest.version).toBe("0.1.0");
    expect(manifest.serverManaged).toBe(false);
    expect(manifest.defaultEnabled).toBe(true);
    expect(manifest.capabilities).toEqual(["ui_slots", "lifecycle", "services", "events", "routes", "commands"]);
    expect(FOCUS_WORK_STRIP_CONTRIBUTION_POINT).toBe("work_strip.room_focus");
    expect(FOCUS_ROUTE_ID).toBe("Focus");
  });

  it("merges overrides and deduplicates capabilities while validating invariants", () => {
    const manifest = createFocusManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "events", "events", "routes", "commands"],
      uiSlots: [{ slot: "right_rail", slotId: "focus-stack-rail", title: "Focus", priority: 10 }],
      routes: [{ routeId: FOCUS_ROUTE_ID, title: "Focus" }],
      commands: [{ id: "focus.open", title: "Open Focus" }],
      serverManaged: true,
      defaultEnabled: false,
    });
    expect(manifest.platforms).toEqual(["desktop"]);
    expect(manifest.capabilities).toEqual(["ui_slots", "events", "routes", "commands"]);
    expect(manifest.serverManaged).toBe(true);
    expect(manifest.defaultEnabled).toBe(false);

    expect(() =>
      createFocusManifest({
        capabilities: ["lifecycle"],
        uiSlots: [{ slot: "right_rail", slotId: "focus-stack-rail", title: "Focus", priority: 10 }],
      }),
    ).toThrow(ManifestValidationError);
  });
});

describe("createFocusClient", () => {
  it("calls the exact paths, query parameters, HTTP methods, bodies, and signals", async () => {
    const controller = new AbortController();
    const room1 = makeRoomState(1);
    const room7 = makeRoomState(7);
    const summary = makeSummary();
    const config: FocusConfigView = { enabled: true, status: makeStatus() };
    const updatedConfig: FocusConfigView = { enabled: false, status: makeStatus({ enabled: false, label: "Off" }) };

    const { http, calls } = createMockHttp({
      get: (path, options) => {
        if (path === "/api/plugins/focus/state") {
          return Promise.resolve(options?.query?.room === 7 ? room7 : room1);
        }
        if (path === "/api/plugins/focus/summary") return Promise.resolve(summary);
        if (path === "/api/plugins/focus/config") return Promise.resolve(config);
        return Promise.reject(new Error(`Unexpected GET ${path}`));
      },
      put: () => Promise.resolve(updatedConfig),
      post: (path) => Promise.resolve(path.endsWith("/frames") ? room7 : room1),
    });

    const client = createFocusClient(http);
    const configUpdate: FocusConfigUpdate = { enabled: false };
    const frameReq: FocusFrameActionRequest = { action: "activate", roomId: 7, frameId: "frame-7" };
    const stepReq: FocusStepMutationRequest = { action: "update", roomId: 1, stepId: "s0", status: "done" };

    expect(await client.getState()).toBe(room1);
    expect(await client.getState(7, controller.signal)).toBe(room7);
    expect(await client.getSummary(controller.signal)).toBe(summary);
    expect(await client.getConfig()).toBe(config);
    expect(await client.getConfig(controller.signal)).toBe(config);
    expect(await client.setConfig(configUpdate)).toBe(updatedConfig);
    expect(await client.mutateFrame(frameReq)).toBe(room7);
    expect(await client.mutateStep(stepReq)).toBe(room1);

    expect(calls).toEqual([
      { method: "GET", path: "/api/plugins/focus/state", options: { query: { room: 1 } } },
      { method: "GET", path: "/api/plugins/focus/state", options: { query: { room: 7 }, signal: controller.signal } },
      { method: "GET", path: "/api/plugins/focus/summary", options: { signal: controller.signal } },
      { method: "GET", path: "/api/plugins/focus/config", options: undefined },
      { method: "GET", path: "/api/plugins/focus/config", options: { signal: controller.signal } },
      { method: "PUT", path: "/api/plugins/focus/config", body: configUpdate, options: undefined },
      { method: "POST", path: "/api/plugins/focus/frames", body: frameReq, options: undefined },
      { method: "POST", path: "/api/plugins/focus/steps", body: stepReq, options: undefined },
    ]);
  });
});

describe("focus model helpers", () => {
  it("exposes copy, switch helpers, and Privacy link target", () => {
    expect(focusExplainer).toHaveLength(2);
    expect(turnOnFocus).toBe("Turn on Focus");
    expect(toggleUpdate(true)).toEqual({ enabled: true });
    expect(toggleUpdate(false)).toEqual({ enabled: false });
    expect(builtinAiLinkLabel).toBe("Uses Built-in AI & Privacy settings →");
    expect(builtinAiPlace).toEqual({ group: "privacy", focus: "builtin-ai" });
    expect(focusOn({ enabled: true, status: makeStatus() })).toBe(true);
    expect(focusOn({ enabled: false, status: makeStatus() })).toBe(false);
    expect(focusOn({ enabled: true, status: makeStatus({ enabled: false }) })).toBe(false);
    expect(focusOn({ enabled: true, status: makeStatus({ enabled: undefined }) })).toBe(true);
  });

  it("maps reading modes and formats status lines including null/undefined configuredMode", () => {
    expect(readingMode("llm_structured")).toBe("custom_endpoint");
    expect(modeLabel("llm_structured")).toBe("Your own model");
    expect(focusStatusLine(makeStatus())).toEqual({ text: "Using Ember Lite", tone: "done", hint: null });
    expect(
      focusStatusLine(makeStatus({ mode: "perceive_local", configuredMode: "perceive_local", label: "Local on this device" })),
    ).toEqual({ text: "Using Local on this device", tone: "done", hint: null });
    expect(
      focusStatusLine(makeStatus({ mode: "manual_and_tasks_only", configuredMode: "manual_and_tasks_only", label: "Manual only" })),
    ).toEqual({ text: "Manual only · task plans and pins", tone: "muted", hint: null });
    expect(focusStatusLine(makeStatus({ enabled: false, label: "Off" }))).toEqual({ text: "Off", tone: "muted", hint: null });
    expect(focusStatusLine(makeStatus({ mode: "manual_and_tasks_only", label: "Manual only", hint: "Sign in to use Ember Lite" }))).toEqual(
      { text: "Manual only · task plans and pins", tone: "warning", hint: "Sign in to use Ember Lite" },
    );
    expect(focusStatusLine(makeStatus({ mode: "llm_structured", configuredMode: undefined, label: "" }))).toEqual({
      text: "Using Your own model",
      tone: "done",
      hint: null,
    });
    expect(focusStatusLine(makeStatus({ mode: "llm_structured", configuredMode: null, label: "" }))).toEqual({
      text: "Using Your own model",
      tone: "done",
      hint: null,
    });
    expect(focusStatusLine(makeStatus({ mode: "perceive_local", configuredMode: "auto_lite", label: "Local", hint: "Fallback" }))).toEqual({
      text: "Using Local",
      tone: "warning",
      hint: "Fallback",
    });

    for (const mode of ["auto_lite", "perceive_local", "custom_endpoint", "manual_and_tasks_only"] as const) {
      expect(modeLabel(mode)).not.toMatch(/\bhuts?\b/i);
    }
    expect(builtinAiLinkLabel).not.toMatch(/\bhuts?\b/i);
  });

  it("formats health lines and reading notices", () => {
    expect(focusHealthLine({ abstainedTurns: 0 })).toBeNull();
    expect(focusHealthLine({ abstainedTurns: 1 })).toBe("Passed over 1 message");
    expect(focusHealthLine({ abstainedTurns: 3, lastAbstainReason: " too short " })).toBe("Passed over 3 messages · last: too short");

    const signedOut = makeStatus({
      mode: "manual_and_tasks_only",
      label: "Manual only",
      hint: "Sign in to enable automatic Focus with Ember Lite",
    });
    expect(readingNotice(signedOut, true)).toEqual({
      title: "Sign in to turn on automatic Focus via Ember Lite",
      line: "Until then, Focus follows task plans and anything you pin.",
      action: { label: "Sign in", to: "Account" },
    });
    expect(readingNotice(signedOut, false)?.action).toEqual({ label: "Built-in AI settings", to: builtinAiPlace });
    expect(readingNotice({ ...signedOut, configuredMode: "custom_endpoint", hint: "Add endpoint" }, true)).toEqual({
      title: "Add endpoint",
      line: "Until then, Focus follows task plans and anything you pin.",
      action: { label: "Built-in AI settings", to: builtinAiPlace },
    });
    expect(readingNotice(makeStatus(), true)).toBeNull();
    expect(readingNotice({ ...signedOut, enabled: false }, true)).toBeNull();
    expect(readingNotice({ ...signedOut, mode: "perceive_local" }, true)).toBeNull();
    expect(readingNotice({ ...signedOut, hint: "   " }, true)).toBeNull();
  });

  it("identifies terminal steps, builds preview state, and extracts finite roomIds", () => {
    expect(isStepDone({ status: "done" })).toBe(true);
    expect(isStepDone({ status: "skipped" })).toBe(true);
    expect(isStepDone({ status: "doing" })).toBe(false);
    expect(isStepDone({ status: "todo" })).toBe(false);
    expect(isStepDone({ status: "blocked" })).toBe(false);

    const preview = previewFocusState(42);
    expect(preview.roomId).toBe(42);
    expect(preview.scopeId).toBe("room:42");
    expect(preview.activeFrameId).toBe("p");
    expect(preview.frames).toHaveLength(1);
    expect(preview.steps.filter(isStepDone)).toHaveLength(2);
    expect(preview.extraction.enabled).toBe(true);

    expect(extractEventRoomId({ topic: "state", payload: { roomId: 9 } })).toBe(9);
    expect(extractEventRoomId({ topic: "state", payload: { roomId: Number.NaN } })).toBeUndefined();
    expect(extractEventRoomId({ topic: "state", payload: { roomId: Infinity } })).toBeUndefined();
    expect(extractEventRoomId({ topic: "state", payload: { roomId: "9" } })).toBeUndefined();
    expect(extractEventRoomId({ topic: "state", payload: null })).toBeUndefined();
    expect(extractEventRoomId({ topic: "state", payload: [1, 2] })).toBeUndefined();
    expect(extractEventRoomId({ topic: "state" })).toBeUndefined();
  });
});

describe("createFocusRoomStore", () => {
  it("deduplicates concurrent in-flight fetches per room while allowing parallel rooms", async () => {
    const r1 = createDeferred<FocusRoomStateResponse>();
    const r2 = createDeferred<FocusRoomStateResponse>();
    const { http, calls } = createMockHttp({
      get: (_path, options) => (options?.query?.room === 1 ? r1.promise : r2.promise),
    });

    const store = createFocusRoomStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    const p1a = store.refreshRoom(1);
    const p1b = store.refreshRoom(1);
    const p2 = store.refreshRoom(2);
    store.ensureRoomLoaded(1);

    expect(p1a).toBe(p1b);
    expect(calls).toHaveLength(2);

    const state1 = makeRoomState(1);
    const state2 = makeRoomState(2);
    r1.resolve(state1);
    r2.resolve(state2);

    expect(await p1a).toBe(state1);
    expect(await p2).toBe(state2);
    expect(store.getRoomState(1)).toBe(state1);
    expect(store.getRoomState(2)).toBe(state2);
    expect(store.getLoadedRoomIds?.()).toEqual([1, 2]);
    expect(listener).toHaveBeenCalledTimes(2);

    store.ensureRoomLoaded(1);
    expect(calls).toHaveLength(2);

    unsub();
    store.publishRoomState(1, makeRoomState(1, "next"));
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("emits only when state changes and prevents stale fetches from overwriting publishRoomState", async () => {
    const deferred = createDeferred<FocusRoomStateResponse>();
    const { http } = createMockHttp({ get: () => deferred.promise });

    const store = createFocusRoomStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    const initial = makeRoomState(5, "a");
    store.publishRoomState(5, initial);
    store.publishRoomState(5, initial);
    store.publishRoomState(99, null);
    expect(listener).toHaveBeenCalledTimes(1);

    const fetchPromise = store.refreshRoom(5);
    const published = makeRoomState(5, "published");
    store.publishRoomState(5, published);
    expect(listener).toHaveBeenCalledTimes(2);

    deferred.resolve(makeRoomState(5, "stale"));
    expect(await fetchPromise).toBe(published);
    expect(store.getRoomState(5)).toBe(published);
    expect(listener).toHaveBeenCalledTimes(2);

    store.publishRoomState(5, null);
    expect(store.getRoomState(5)).toBeNull();
    expect(listener).toHaveBeenCalledTimes(3);
  });

  it("invalidates stale in-flight fetches on reset without clobbering post-reset requests", async () => {
    const stale = createDeferred<FocusRoomStateResponse>();
    const fresh = createDeferred<FocusRoomStateResponse>();
    let count = 0;
    const { http } = createMockHttp({
      get: () => {
        count += 1;
        return count === 1 ? stale.promise : fresh.promise;
      },
    });

    const store = createFocusRoomStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    const stalePromise = store.refreshRoom(3);
    store.reset();
    expect(listener).toHaveBeenCalledTimes(1);

    const freshPromise = store.refreshRoom(3);
    stale.resolve(makeRoomState(3, "stale"));
    expect(await stalePromise).toBeNull();
    expect(store.getRoomState(3)).toBeNull();

    // Ensure stale .finally() did not clear the newer in-flight promise.
    expect(store.refreshRoom(3)).toBe(freshPromise);

    const freshState = makeRoomState(3, "fresh");
    fresh.resolve(freshState);
    expect(await freshPromise).toBe(freshState);
    expect(store.getRoomState(3)).toBe(freshState);
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("seeds preview state without HTTP calls and avoids redundant notifications", async () => {
    const { http, calls } = createMockHttp({});
    const store = createFocusRoomStore(() => http, { preview: () => true });
    const listener = vi.fn();
    store.subscribe(listener);

    store.ensureRoomLoaded(12);
    const seeded = store.getRoomState(12);
    expect(seeded?.roomId).toBe(12);
    expect(await store.refreshRoom(12)).toBe(seeded);
    expect(calls).toHaveLength(0);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("handles missing HTTP client and failed requests gracefully", async () => {
    const storeNoHttp = createFocusRoomStore(() => undefined);
    expect(await storeNoHttp.refreshRoom(1)).toBeNull();
    storeNoHttp.ensureRoomLoaded(1);
    expect(storeNoHttp.getRoomState(1)).toBeNull();

    let shouldFail = false;
    const good = makeRoomState(4, "ok");
    const { http } = createMockHttp({
      get: () => (shouldFail ? Promise.reject(new Error("offline")) : Promise.resolve(good)),
    });
    const store = createFocusRoomStore(() => http);
    expect(await store.refreshRoom(4)).toBe(good);
    shouldFail = true;
    expect(await store.refreshRoom(4)).toBe(good);
    store.reset();
    expect(await store.refreshRoom(4)).toBeNull();
  });

  it("refreshes all loaded rooms concurrently via refreshAllLoaded", async () => {
    const fetched: number[] = [];
    const { http } = createMockHttp({
      get: (_path, options) => {
        const room = Number(options?.query?.room);
        fetched.push(room);
        return Promise.resolve(makeRoomState(room, `updated-${room}`));
      },
    });
    const store = createFocusRoomStore(() => http);
    store.publishRoomState(1, makeRoomState(1, "old-1"));
    store.publishRoomState(8, makeRoomState(8, "old-8"));

    await store.refreshAllLoaded?.();
    expect(fetched.sort((a, b) => a - b)).toEqual([1, 8]);
    expect(store.getRoomState(1)?.activeFrameId).toBe("updated-1");
    expect(store.getRoomState(8)?.activeFrameId).toBe("updated-8");
  });
});

describe("createFocusExtension + createClientKernel", () => {
  it("wires contributions, slots, route, commands, live events, lifecycle resets, and full unregistration", async () => {
    const fetchedRooms: number[] = [];
    const { http } = createMockHttp({
      get: (_path, options) => {
        const room = Number(options?.query?.room);
        fetchedRooms.push(room);
        return Promise.resolve(makeRoomState(room, `frame-${room}-${fetchedRooms.length}`));
      },
    });

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const events: string[] = [];
    const onCommand = vi.fn();

    const plugin = createFocusExtension({
      manifest: {
        uiSlots: [{ slot: "right_rail", slotId: "focus-stack-rail", title: "Focus", priority: 10 }],
        routes: [{ routeId: FOCUS_ROUTE_ID, title: "Focus" }],
        commands: [{ id: "focus.open", title: "Open Focus" }],
      },
      slots: [{ slotId: "focus-stack-rail", loader: () => Promise.resolve({ default: "rail-component" }) }],
      routeLoader: () => Promise.resolve({ default: "focus-route" }),
      commands: [{ id: "focus.open", handler: onCommand }],
      onForeground: () => {
        events.push("foreground");
      },
      onServerChange: () => {
        const store = kernel.resolveContributions<RoomFocusStateProvider>(FOCUS_WORK_STRIP_CONTRIBUTION_POINT)[0]?.value;
        events.push(`server_change:${store?.getRoomState(1) === null ? "cleared" : "stale"}`);
      },
      onSignOut: () => {
        const store = kernel.resolveContributions<RoomFocusStateProvider>(FOCUS_WORK_STRIP_CONTRIBUTION_POINT)[0]?.value;
        events.push(`sign_out:${store?.getRoomState(2) === null ? "cleared" : "stale"}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);

    const contributions = kernel.resolveContributions<RoomFocusStateProvider>(FOCUS_WORK_STRIP_CONTRIBUTION_POINT);
    expect(contributions).toHaveLength(1);
    expect(contributions[0]?.id).toBe(FOCUS_ROOM_STORE_CONTRIBUTION_ID);
    expect(contributions[0]?.priority).toBe(100);
    const store = contributions[0]!.value;

    expect(kernel.resolveSlots("right_rail").map((s) => s.declaration.slotId)).toEqual(["focus-stack-rail"]);
    expect(await kernel.resolveRoute<string>(FOCUS_ROUTE_ID)?.loader()).toEqual({ default: "focus-route" });
    expect(await kernel.executeCommand("focus.open", { roomId: 1 })).toBe(true);
    expect(onCommand).toHaveBeenCalledWith({ roomId: 1 });

    // Non-focus plugin events are ignored.
    expect(kernel.emitEvent({ pluginId: "health", topic: "updated", payload: { roomId: 9 } })).toBe(0);
    expect(fetchedRooms).toEqual([]);

    // Room-scoped Focus event refreshes only that room.
    expect(kernel.emitEvent({ pluginId: FOCUS_PLUGIN_ID, topic: "updated", payload: { roomId: 1 } })).toBe(1);
    await vi.waitFor(() => {
      expect(store.getRoomState(1)).not.toBeNull();
    });
    expect(fetchedRooms).toEqual([1]);

    // Global Focus event refreshes only loaded rooms.
    store.publishRoomState(2, makeRoomState(2, "seed-2"));
    fetchedRooms.length = 0;
    expect(kernel.emitEvent({ pluginId: FOCUS_PLUGIN_ID, topic: "reset" })).toBe(1);
    await vi.waitFor(() => {
      expect(fetchedRooms).toHaveLength(2);
    });
    expect(fetchedRooms.sort((a, b) => a - b)).toEqual([1, 2]);

    await kernel.dispatchLifecycle({ type: "foreground" });
    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "a", serverId: "b" });
    expect(store.getRoomState(1)).toBeNull();

    store.publishRoomState(2, makeRoomState(2, "seed-again"));
    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "b" });
    expect(store.getRoomState(2)).toBeNull();
    expect(events).toEqual(["foreground", "server_change:cleared", "sign_out:cleared"]);

    // Unregistering cleans up every surface and stops event delivery.
    fetchedRooms.length = 0;
    expect(kernel.unregisterPlugin(FOCUS_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveContributions(FOCUS_WORK_STRIP_CONTRIBUTION_POINT)).toHaveLength(0);
    expect(kernel.resolveSlots("right_rail")).toHaveLength(0);
    expect(kernel.resolveRoute(FOCUS_ROUTE_ID)).toBeUndefined();
    expect(kernel.listCommands()).toHaveLength(0);
    expect(await kernel.executeCommand("focus.open")).toBe(false);
    expect(kernel.emitEvent({ pluginId: FOCUS_PLUGIN_ID, topic: "updated", payload: { roomId: 1 } })).toBe(0);
    expect(fetchedRooms).toEqual([]);
  });

  it("skips route registration when manifest omits FOCUS_ROUTE_ID and preserves injected store on unregister", async () => {
    const refreshRoom = vi.fn(() => Promise.resolve(null));
    const reset = vi.fn();
    const customStore: RoomFocusStateProvider = {
      subscribe: () => () => undefined,
      getRoomState: () => null,
      publishRoomState: () => undefined,
      refreshRoom,
      ensureRoomLoaded: () => undefined,
      reset,
      getLoadedRoomIds: () => [4, 6],
    };

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin(
      createFocusExtension({
        store: customStore,
        routeLoader: () => Promise.resolve({ default: "unused-route" }),
      }),
    );

    expect(kernel.resolveRoute(FOCUS_ROUTE_ID)).toBeUndefined();
    expect(kernel.emitEvent({ pluginId: FOCUS_PLUGIN_ID, topic: "global" })).toBe(1);
    await Promise.resolve();
    expect(refreshRoom).toHaveBeenCalledWith(4);
    expect(refreshRoom).toHaveBeenCalledWith(6);

    expect(kernel.unregisterPlugin(FOCUS_PLUGIN_ID)).toBe(true);
    expect(reset).not.toHaveBeenCalled();
  });
});
