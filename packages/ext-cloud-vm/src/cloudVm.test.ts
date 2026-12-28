import type { CloudVmActionResponse, CloudVmSnapshot, CloudVmState, CloudVmsPage } from "@opensecond/api-types";
import {
  HOST_HTTP_TOKEN,
  ManifestValidationError,
  createClientKernel,
  validateClientManifest,
  type HostHttpClient,
  type HostHttpOptions,
} from "@opensecond/client-kernel";
import { describe, expect, it, vi } from "vitest";
import {
  CLOUD_VM_PLUGIN_ID,
  LIVE_SCREEN_ROUTE_ID,
  canSleepCloudVm,
  canWakeCloudVm,
  createCloudVmClient,
  createCloudVmExtension,
  createCloudVmManifest,
  createCloudVmStore,
  formatCloudVmStatus,
  formatCloudVmSummary,
  formatScreenControlBadge,
  isCloudVmAwake,
  isCloudVmTransitioning,
  summarizeCloudVmCounts,
} from "./index";

function makeVm(overrides?: Partial<CloudVmSnapshot>): CloudVmSnapshot {
  return {
    id: "vm-01",
    hostname: "cloud-vm-01",
    state: "running",
    openInboundPorts: [],
    zeroOpenPorts: true,
    sshDisabled: true,
    relayEndpoint: "wss://relay.opensecond.example/v1/uplink",
    encryptionMode: "luks2_local_keyfile",
    hasDisplay: true,
    displayBind: "127.0.0.1:8080",
    activeTasks: 0,
    activeViewers: 1,
    isBilledCompute: true,
    canHibernate: true,
    displayIdleTimeoutSecs: 120,
    trueIdleTimeoutSecs: 900,
    cloudInitBytes: 2048,
    createdAt: "2026-12-28T10:00:00.000Z",
    updatedAt: "2026-12-28T10:00:00.000Z",
    ...overrides,
  };
}

function makeActionResponse(previous: CloudVmState, current: CloudVmState): CloudVmActionResponse {
  return {
    vm: makeVm({ state: current }),
    transition: { previous, current, stateChanged: previous !== current, commands: [], notices: [] },
  };
}

function makeMockHttp() {
  const get = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const post = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const put = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const patch = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const del = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const http: HostHttpClient = {
    get: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? get(path) : get(path, options)) as Promise<T>,
    post: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? post(path, body) : post(path, body, options)) as Promise<T>,
    put: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? put(path, body) : put(path, body, options)) as Promise<T>,
    patch: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? patch(path, body) : patch(path, body, options)) as Promise<T>,
    delete: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? del(path) : del(path, options)) as Promise<T>,
  };
  return { http, get, post, put, patch, del };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

describe("manifest", () => {
  it("produces a valid default Cloud VM manifest and merges overrides without mutating defaults", () => {
    const manifest = createCloudVmManifest();
    expect(manifest).toEqual({
      id: "cloud-vm",
      name: "Cloud VM",
      version: "0.1.0",
      description: "Cloud VM controls, sleep/wake lifecycle status, and live screen viewing.",
      capabilities: ["ui_slots", "lifecycle", "services", "events", "routes"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createCloudVmManifest({
      platforms: ["mobile"],
      capabilities: ["ui_slots", "events", "events", "routes"],
      routes: [{ routeId: LIVE_SCREEN_ROUTE_ID, title: "Live Screen", presentation: "screen" }],
      defaultEnabled: false,
      serverManaged: true,
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "events", "routes"]);
    expect(customized.platforms).toEqual(["mobile"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(createCloudVmManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events", "routes"]);

    expect(() =>
      createCloudVmManifest({
        capabilities: ["lifecycle"],
        routes: [{ routeId: LIVE_SCREEN_ROUTE_ID, title: "Live Screen" }],
      }),
    ).toThrow(ManifestValidationError);
  });
});

describe("api", () => {
  it("calls list, wake, and sleep with URI-encoded ids, default empty objects, and AbortSignal", async () => {
    const page: CloudVmsPage = { vms: [makeVm()] };
    const woke = makeActionResponse("hibernated", "running");
    const slept = makeActionResponse("running", "hibernated");
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(page);
    post.mockResolvedValueOnce(woke).mockResolvedValueOnce(woke).mockResolvedValueOnce(slept).mockResolvedValueOnce(slept);

    const client = createCloudVmClient(http);
    const controller = new AbortController();

    await expect(client.list()).resolves.toEqual(page);
    await expect(client.list(controller.signal)).resolves.toEqual(page);
    await expect(client.wake("vm/alpha 1")).resolves.toEqual(woke);
    await expect(client.wake("vm-01", { reason: "knock_to_wake", completeImmediately: true })).resolves.toEqual(woke);
    await expect(client.sleep("vm/alpha 1")).resolves.toEqual(slept);
    await expect(client.sleep("vm-01", { mode: "hibernate", completeImmediately: false })).resolves.toEqual(slept);

    expect(get).toHaveBeenNthCalledWith(1, "/api/cloud/vms");
    expect(get).toHaveBeenNthCalledWith(2, "/api/cloud/vms", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/cloud/vms/vm%2Falpha%201/wake", {});
    expect(post).toHaveBeenNthCalledWith(2, "/api/cloud/vms/vm-01/wake", { reason: "knock_to_wake", completeImmediately: true });
    expect(post).toHaveBeenNthCalledWith(3, "/api/cloud/vms/vm%2Falpha%201/sleep", {});
    expect(post).toHaveBeenNthCalledWith(4, "/api/cloud/vms/vm-01/sleep", { mode: "hibernate", completeImmediately: false });
  });
});

describe("model", () => {
  it("formats all 8 CloudVmState values and lifecycle predicates", () => {
    expect(formatCloudVmStatus("running")).toEqual({ label: "Running", tone: "done" });
    expect(formatCloudVmStatus("display_asleep")).toEqual({ label: "Idle", tone: "warning" });
    expect(formatCloudVmStatus("hibernating")).toEqual({ label: "Sleeping", tone: "muted" });
    expect(formatCloudVmStatus("hibernated")).toEqual({ label: "Sleeping", tone: "muted" });
    expect(formatCloudVmStatus("waking")).toEqual({ label: "Waking", tone: "warning" });
    expect(formatCloudVmStatus("provisioning")).toEqual({ label: "Waking", tone: "warning" });
    expect(formatCloudVmStatus("stopping")).toEqual({ label: "Stopped", tone: "danger" });
    expect(formatCloudVmStatus("destroyed")).toEqual({ label: "Stopped", tone: "danger" });

    expect(canWakeCloudVm("hibernated")).toBe(true);
    expect(canWakeCloudVm("hibernating")).toBe(true);
    expect(canWakeCloudVm("display_asleep")).toBe(true);
    expect(canWakeCloudVm("running")).toBe(false);
    expect(canWakeCloudVm("destroyed")).toBe(false);

    expect(canSleepCloudVm("running")).toBe(true);
    expect(canSleepCloudVm("display_asleep")).toBe(true);
    expect(canSleepCloudVm("hibernated")).toBe(false);

    expect(isCloudVmAwake("running")).toBe(true);
    expect(isCloudVmAwake("display_asleep")).toBe(true);
    expect(isCloudVmAwake("hibernated")).toBe(false);

    expect(isCloudVmTransitioning("provisioning")).toBe(true);
    expect(isCloudVmTransitioning("waking")).toBe(true);
    expect(isCloudVmTransitioning("hibernating")).toBe(true);
    expect(isCloudVmTransitioning("stopping")).toBe(true);
    expect(isCloudVmTransitioning("running")).toBe(false);
    expect(isCloudVmTransitioning("hibernated")).toBe(false);
    expect(isCloudVmTransitioning("destroyed")).toBe(false);
  });

  it("formats screen control badges, counts, and one-line summaries", () => {
    expect(formatScreenControlBadge("owner_in_control")).toEqual({ label: "Owner in control", tone: "done" });
    expect(formatScreenControlBadge("agent_in_control")).toEqual({ label: "Observing · agent active", tone: "warning" });
    expect(formatScreenControlBadge("observing")).toEqual({ label: "Observing", tone: "muted" });

    expect(formatCloudVmSummary([])).toBe("No cloud VMs");

    const vms = [
      makeVm({ id: "1", state: "running", isBilledCompute: true, activeViewers: 2 }),
      makeVm({ id: "2", state: "display_asleep", isBilledCompute: true, activeViewers: 0 }),
      makeVm({ id: "3", state: "waking", isBilledCompute: true, activeViewers: 0 }),
      makeVm({ id: "4", state: "hibernated", isBilledCompute: false, activeViewers: 0 }),
      makeVm({ id: "5", state: "hibernating", isBilledCompute: false, activeViewers: 0 }),
      makeVm({ id: "6", state: "destroyed", isBilledCompute: false, activeViewers: 0 }),
    ];

    expect(summarizeCloudVmCounts(vms)).toEqual({
      total: 6,
      running: 1,
      idle: 1,
      sleeping: 2,
      waking: 1,
      stopped: 1,
      billed: 3,
      activeViewers: 2,
    });
    expect(formatCloudVmSummary(vms)).toBe("1 running · 1 idle · 1 waking · 2 sleeping · 1 stopped");
  });
});

describe("store", () => {
  it("deduplicates concurrent refreshes and marks empty responses as loaded", async () => {
    const first = deferred<CloudVmsPage>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise);

    const store = createCloudVmStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(true);

    const p1 = store.refresh();
    const p2 = store.refresh(http);
    expect(p1).toBe(p2);
    expect(store.shouldFetch(http)).toBe(false);
    expect(get).toHaveBeenCalledTimes(1);

    first.resolve({ vms: [] });
    await p1;

    expect(store.getSnapshot()).toEqual({ vms: [], loaded: true, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createCloudVmStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: null });
  });

  it("ignores stale responses after switching clients or calling upsertVm", async () => {
    const clientADeferred = deferred<CloudVmsPage>();
    const clientBDeferred = deferred<CloudVmsPage>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createCloudVmStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const localVm = makeVm({ id: "vm-02", state: "hibernated" });
    store.upsertVm(localVm);
    const updatedVm = makeVm({ id: "vm-02", state: "running" });
    store.upsertVm(updatedVm);
    const extraVm = makeVm({ id: "vm-01", state: "display_asleep" });
    store.upsertVm(extraVm);

    clientBDeferred.resolve({ vms: [makeVm({ id: "vm-stale-b" })] });
    await refreshB;
    clientADeferred.resolve({ vms: [makeVm({ id: "vm-stale-a" })] });
    await refreshA;

    expect(store.getSnapshot()).toEqual({ vms: [extraVm, updatedVm], loaded: true, loading: false, error: null });
  });

  it("records errors for Error rejections, non-Error rejections, and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Gateway timeout"))
      .mockRejectedValueOnce("unexpected")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createCloudVmStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: "Gateway timeout" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: "Failed to load Cloud VMs" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset", async () => {
    const first = deferred<CloudVmsPage>();
    const second = deferred<CloudVmsPage>();
    const third = deferred<CloudVmsPage>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createCloudVmStore(() => http);

    const p1 = store.refresh();
    store.reset();
    const p2 = store.refresh();
    first.resolve({ vms: [makeVm({ id: "stale-1" })] });
    await p1;
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale error"));
    await p2;
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: true, error: null });

    const fresh = makeVm({ id: "fresh-1" });
    third.resolve({ vms: [fresh] });
    await p3;
    expect(store.getSnapshot()).toEqual({ vms: [fresh], loaded: true, loading: false, error: null });
  });
});

describe("createCloudVmExtension kernel integration", () => {
  it("registers slots and LiveScreen route, forwards lifecycle hooks, refreshes on cloud-vm events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const vm1 = makeVm({ id: "vm-1", state: "running" });
    const vm2 = makeVm({ id: "vm-2", state: "hibernated" });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce({ vms: [vm1] }).mockResolvedValueOnce({ vms: [vm2] });

    const events: string[] = [];
    const store = createCloudVmStore();
    const slotComponent = { name: "CloudVmRail" };
    const routeComponent = { name: "LiveScreen" };

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createCloudVmExtension({
      manifest: {
        uiSlots: [{ slot: "right_rail", slotId: "cloud-vm-live-screen", title: "Live Screen", priority: 70 }],
        routes: [{ routeId: LIVE_SCREEN_ROUTE_ID, title: "Live Screen", presentation: "screen" }],
      },
      store,
      slots: [{ slotId: "cloud-vm-live-screen", loader: () => Promise.resolve({ default: slotComponent }) }],
      routeLoader: () => Promise.resolve({ default: routeComponent }),
      onBoot: () => {
        events.push("boot");
      },
      onForeground: () => {
        events.push("foreground");
      },
      onBackground: () => {
        events.push("background");
      },
      onNetworkChange: (_ctx, event) => {
        events.push(`network:${event.link}`);
      },
      onServerChange: () => {
        events.push(`server_change:${store.getSnapshot().vms.length}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getSnapshot().vms.length}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);
    expect(await kernel.resolveSlots("right_rail")[0]?.loader()).toEqual({ default: slotComponent });
    expect(await kernel.resolveRoute(LIVE_SCREEN_ROUTE_ID)?.loader()).toEqual({ default: routeComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    await kernel.dispatchLifecycle({ type: "background" });
    await kernel.dispatchLifecycle({ type: "network_change", online: false, link: "offline" });
    expect(events).toEqual(["boot", "foreground", "background", "network:offline"]);

    expect(kernel.emitEvent({ pluginId: "ops", topic: "ops_config_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: CLOUD_VM_PLUGIN_ID, topic: "vm_state_changed" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().vms).toEqual([vm1]);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ vms: [], loaded: false, loading: false, error: null });
    expect(events[4]).toBe("server_change:0");

    expect(kernel.emitEvent({ pluginId: CLOUD_VM_PLUGIN_ID, topic: "vm_state_changed" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().vms).toEqual([vm2]);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(events[5]).toBe("sign_out:0");

    expect(kernel.unregisterPlugin(CLOUD_VM_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("right_rail")).toHaveLength(0);
    expect(kernel.resolveRoute(LIVE_SCREEN_ROUTE_ID)).toBeUndefined();
    expect(kernel.emitEvent({ pluginId: CLOUD_VM_PLUGIN_ID, topic: "vm_state_changed" })).toBe(0);
  });

  it("uses custom getHttp when provided and cleans up owned store on unregister", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    customHttp.get.mockResolvedValueOnce({ vms: [makeVm()] });

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(createCloudVmExtension({ getHttp: () => customHttp.http }));

    expect(kernel.emitEvent({ pluginId: CLOUD_VM_PLUGIN_ID, topic: "vm_state_changed" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(kernel.unregisterPlugin(CLOUD_VM_PLUGIN_ID)).toBe(true);
  });
});
