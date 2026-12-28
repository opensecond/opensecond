import type {
  CreateOpsReportResponse,
  OpsConfigResponse,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  UpdateOpsReportStatusResponse,
} from "@opensecond/api-types";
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
  OPS_CONFIG_PATH,
  OPS_PLUGIN_ID,
  OPS_REPORTS_PATH,
  countOpsReportsByStatus,
  createOpsConfigStore,
  createOpsExtension,
  createOpsExtensionClient,
  createOpsManifest,
  describeOpsMismatchReason,
  formatOpsReportStatusLabel,
  formatOpsTargetLabel,
  hasOpsTargetRoom,
  isActiveOpsReportStatus,
  opsPreviewPath,
  opsReportPath,
  opsReportStatusTone,
  summarizeOpsReportReceipt,
} from "./index";

function makeConfig(overrides?: Partial<OpsConfigResponse>): OpsConfigResponse {
  return {
    configured: true,
    targetRoomId: 9,
    targetRoomName: "ops",
    targetSpaceId: 1,
    targetSpaceName: "Personal",
    ...overrides,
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
  it("produces a valid default Ops manifest and merges overrides without mutating defaults", () => {
    const manifest = createOpsManifest();
    expect(manifest).toEqual({
      id: "ops",
      name: "Ops Reports",
      version: "0.1.0",
      description: "Incident reporting receipts, Ops channel routing, and report history.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createOpsManifest({
      platforms: ["mobile"],
      capabilities: ["ui_slots", "events", "events"],
      dependsOn: ["chat"],
      uiSlots: [{ slot: "chat_message_action", slotId: "ops-report-action", title: "Report to Ops", priority: 80 }],
      defaultEnabled: false,
      serverManaged: true,
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "events"]);
    expect(customized.platforms).toEqual(["mobile"]);
    expect(customized.dependsOn).toEqual(["chat"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(createOpsManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);

    expect(() =>
      createOpsManifest({
        capabilities: ["lifecycle"],
        uiSlots: [{ slot: "chat_message_action", slotId: "ops-report-action", title: "Report to Ops", priority: 80 }],
      }),
    ).toThrow(ManifestValidationError);
  });
});

describe("api", () => {
  it("calls all OpenAPI Ops endpoints with exact paths, queries, bodies, and options", async () => {
    const config = makeConfig();
    const reports: OpsReportListResponse = { reports: [] };
    const preview: OpsReportPreviewResponse = {
      contextCount: 1,
      previewDigest: "ab".repeat(32),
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
        messageAt: "2026-12-28T10:00:00.000Z",
      },
      targetRoomId: 9,
      targetRoomName: "ops",
    };
    const created = { ok: true, reportId: 11, alreadyReported: false } as CreateOpsReportResponse;
    const updated = { ok: true, reportId: 11, status: "investigating" } as UpdateOpsReportStatusResponse;

    const { http, get, post, put, patch } = makeMockHttp();
    get
      .mockResolvedValueOnce(config)
      .mockResolvedValueOnce(config)
      .mockResolvedValueOnce(reports)
      .mockResolvedValueOnce(reports)
      .mockResolvedValueOnce(reports)
      .mockResolvedValueOnce(reports)
      .mockResolvedValueOnce(preview)
      .mockResolvedValueOnce(preview);
    put.mockResolvedValueOnce(config).mockResolvedValueOnce(config);
    post.mockResolvedValueOnce(created).mockResolvedValueOnce(created);
    patch.mockResolvedValueOnce(updated).mockResolvedValueOnce(updated);

    const client = createOpsExtensionClient(http);
    const controller = new AbortController();

    expect(OPS_CONFIG_PATH).toBe("/api/plugins/ops/config");
    expect(OPS_REPORTS_PATH).toBe("/api/plugins/ops/reports");
    expect(opsPreviewPath(42)).toBe("/api/plugins/ops/preview/42");
    expect(opsReportPath(11)).toBe("/api/plugins/ops/reports/11");

    await expect(client.getConfig()).resolves.toEqual(config);
    await expect(client.getConfig(controller.signal)).resolves.toEqual(config);
    await expect(client.setConfig({ targetRoomId: 9 })).resolves.toEqual(config);
    await expect(client.setConfig({ targetRoomId: null }, { timeoutMs: 5000 })).resolves.toEqual(config);
    await expect(client.listReports()).resolves.toEqual(reports);
    await expect(client.listReports({})).resolves.toEqual(reports);
    await expect(client.listReports({ limit: 20, messageId: 42 })).resolves.toEqual(reports);
    await expect(client.listReports({ limit: 5 }, controller.signal)).resolves.toEqual(reports);
    await expect(client.previewReport(42)).resolves.toEqual(preview);
    await expect(client.previewReport(42, controller.signal)).resolves.toEqual(preview);
    await expect(client.createReport({ messageId: 42, note: "Timeout", includeContext: true })).resolves.toEqual(created);
    await expect(client.createReport({ messageId: 42 }, { signal: controller.signal, timeoutMs: 10_000 })).resolves.toEqual(created);
    await expect(client.updateReportStatus(11, { status: "investigating" })).resolves.toEqual(updated);
    await expect(
      client.updateReportStatus(11, { status: "resolved", resolution: "Fixed" }, { signal: controller.signal }),
    ).resolves.toEqual(updated);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/ops/config");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/ops/config", { signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(3, "/api/plugins/ops/reports");
    expect(get).toHaveBeenNthCalledWith(4, "/api/plugins/ops/reports");
    expect(get).toHaveBeenNthCalledWith(5, "/api/plugins/ops/reports", { query: { limit: 20, messageId: 42 } });
    expect(get).toHaveBeenNthCalledWith(6, "/api/plugins/ops/reports", { query: { limit: 5 }, signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(7, "/api/plugins/ops/preview/42");
    expect(get).toHaveBeenNthCalledWith(8, "/api/plugins/ops/preview/42", { signal: controller.signal });
    expect(put).toHaveBeenNthCalledWith(1, "/api/plugins/ops/config", { targetRoomId: 9 });
    expect(put).toHaveBeenNthCalledWith(2, "/api/plugins/ops/config", { targetRoomId: null }, { timeoutMs: 5000 });
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/ops/reports", { messageId: 42, note: "Timeout", includeContext: true });
    expect(post).toHaveBeenNthCalledWith(
      2,
      "/api/plugins/ops/reports",
      { messageId: 42 },
      { signal: controller.signal, timeoutMs: 10_000 },
    );
    expect(patch).toHaveBeenNthCalledWith(1, "/api/plugins/ops/reports/11", { status: "investigating" });
    expect(patch).toHaveBeenNthCalledWith(
      2,
      "/api/plugins/ops/reports/11",
      { status: "resolved", resolution: "Fixed" },
      { signal: controller.signal },
    );
  });

  it("passes AbortSignal without query params on listReports", async () => {
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce({ reports: [] });
    const controller = new AbortController();

    await createOpsExtensionClient(http).listReports(undefined, controller.signal);
    expect(get).toHaveBeenCalledWith("/api/plugins/ops/reports", { signal: controller.signal });
  });
});

describe("model", () => {
  it("formats statuses, tones, targets, mismatch reasons, receipts, and counts", () => {
    expect(formatOpsReportStatusLabel("open")).toBe("Open");
    expect(formatOpsReportStatusLabel("investigating")).toBe("Investigating");
    expect(formatOpsReportStatusLabel("resolved")).toBe("Resolved");
    expect(formatOpsReportStatusLabel("escalated")).toBe("escalated");
    expect(formatOpsReportStatusLabel("   ")).toBe("Open");

    expect(opsReportStatusTone("open")).toBe("info");
    expect(opsReportStatusTone("investigating")).toBe("warning");
    expect(opsReportStatusTone("resolved")).toBe("done");
    expect(opsReportStatusTone("escalated")).toBe("muted");

    expect(isActiveOpsReportStatus("open")).toBe(true);
    expect(isActiveOpsReportStatus("investigating")).toBe(true);
    expect(isActiveOpsReportStatus("resolved")).toBe(false);

    expect(formatOpsTargetLabel({ targetRoomName: "ops" })).toBe("#ops");
    expect(formatOpsTargetLabel({ targetRoomName: "#incidents" })).toBe("#incidents");
    expect(formatOpsTargetLabel(null)).toBe("#ops");
    expect(formatOpsTargetLabel({ targetRoomName: "  " }, "#alerts")).toBe("#alerts");
    expect(hasOpsTargetRoom({ targetRoomId: 9 })).toBe(true);
    expect(hasOpsTargetRoom({ targetRoomId: null })).toBe(false);
    expect(hasOpsTargetRoom(undefined)).toBe(false);

    expect(describeOpsMismatchReason("message_changed").title).toBe("The message changed.");
    expect(describeOpsMismatchReason("note_redacted").title).toBe("A key was hidden in your note.");
    expect(describeOpsMismatchReason("message_redacted").title).toBe("A key was hidden in the message.");
    expect(describeOpsMismatchReason("details_changed").title).toBe("The details changed.");
    expect(describeOpsMismatchReason("version_mismatch").title).toBe("The details changed.");

    expect(summarizeOpsReportReceipt({ status: "investigating", targetRoomName: "ops", resolution: null })).toBe("Investigating · #ops");
    expect(summarizeOpsReportReceipt({ status: "resolved", targetRoomName: "#ops", resolution: "Fixed timeout" })).toBe(
      "Resolved · #ops — Fixed timeout",
    );

    expect(
      countOpsReportsByStatus([
        { status: "open" },
        { status: "investigating" },
        { status: "resolved" },
        { status: "open" },
        { status: "other" },
      ]),
    ).toEqual({ total: 5, open: 2, investigating: 1, resolved: 1 });
  });
});

describe("store", () => {
  it("deduplicates concurrent refreshes and caches config", async () => {
    const first = deferred<OpsConfigResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise);

    const store = createOpsConfigStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(true);

    const p1 = store.refresh();
    const p2 = store.refresh(http);
    expect(p1).toBe(p2);
    expect(store.shouldFetch(http)).toBe(false);
    expect(get).toHaveBeenCalledTimes(1);

    const config = makeConfig();
    first.resolve(config);
    await p1;

    expect(store.getSnapshot()).toEqual({ config, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createOpsConfigStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: null });
  });

  it("ignores stale responses after switching clients or calling setConfig", async () => {
    const clientADeferred = deferred<OpsConfigResponse>();
    const clientBDeferred = deferred<OpsConfigResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createOpsConfigStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const configB = makeConfig({ targetRoomId: 12, targetRoomName: "ops-b" });
    store.setConfig(configB);
    clientBDeferred.resolve(makeConfig({ targetRoomId: 99, targetRoomName: "stale-b" }));
    await refreshB;
    clientADeferred.resolve(makeConfig({ targetRoomId: 88, targetRoomName: "stale-a" }));
    await refreshA;

    expect(store.getSnapshot()).toEqual({ config: configB, loading: false, error: null });
  });

  it("records errors for Error rejections, non-Error rejections, and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Server error"))
      .mockRejectedValueOnce("raw failure")
      .mockImplementationOnce(() => {
        throw new Error("Sync error");
      });

    const store = createOpsConfigStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: "Server error" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: "Failed to load Ops config" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: "Sync error" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset", async () => {
    const first = deferred<OpsConfigResponse>();
    const second = deferred<OpsConfigResponse>();
    const third = deferred<OpsConfigResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createOpsConfigStore(() => http);

    const p1 = store.refresh();
    store.reset();
    const p2 = store.refresh();
    first.resolve(makeConfig({ targetRoomId: 1 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ config: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ config: null, loading: true, error: null });

    const fresh = makeConfig({ targetRoomId: 42 });
    third.resolve(fresh);
    await p3;
    expect(store.getSnapshot()).toEqual({ config: fresh, loading: false, error: null });
  });
});

describe("createOpsExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on ops events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const config1 = makeConfig({ targetRoomId: 9 });
    const config2 = makeConfig({ targetRoomId: 15 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(config1).mockResolvedValueOnce(config2);

    const events: string[] = [];
    const store = createOpsConfigStore();
    const slotComponent = { name: "ReportToOpsAction" };

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createOpsExtension({
      manifest: {
        uiSlots: [{ slot: "chat_message_action", slotId: "ops-report-action", title: "Report to Ops", priority: 80 }],
      },
      store,
      slots: [{ slotId: "ops-report-action", loader: () => Promise.resolve({ default: slotComponent }) }],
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
        events.push(`server_change:${store.getSnapshot().config === null ? "cleared" : "kept"}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getSnapshot().config === null ? "cleared" : "kept"}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);
    expect(await kernel.resolveSlots("chat_message_action")[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    await kernel.dispatchLifecycle({ type: "background" });
    await kernel.dispatchLifecycle({ type: "network_change", online: true, link: "wifi" });
    expect(events).toEqual(["boot", "foreground", "background", "network:wifi"]);

    expect(kernel.emitEvent({ pluginId: "diary", topic: "note_saved" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: OPS_PLUGIN_ID, topic: "ops_config_updated" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().config).toEqual(config1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ config: null, loading: false, error: null });
    expect(events[4]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: OPS_PLUGIN_ID, topic: "ops_config_updated" })).toBe(1);
    await flushMicrotasks();
    expect(store.getSnapshot().config).toEqual(config2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(events[5]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(OPS_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("chat_message_action")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: OPS_PLUGIN_ID, topic: "ops_config_updated" })).toBe(0);
  });

  it("uses custom getHttp when provided and cleans up owned store on unregister", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    customHttp.get.mockResolvedValueOnce(makeConfig());

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(createOpsExtension({ getHttp: () => customHttp.http }));

    expect(kernel.emitEvent({ pluginId: OPS_PLUGIN_ID, topic: "ops_config_updated" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(kernel.unregisterPlugin(OPS_PLUGIN_ID)).toBe(true);
  });
});
