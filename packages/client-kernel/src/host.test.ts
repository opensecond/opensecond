import { describe, expect, it, vi } from "vitest";
import { HOST_UI_TOKEN as HOST_UI_TOKEN_DIRECT, createNoopHostUi as createNoopHostUiDirect } from "./host.js";
import {
  CompositeDisposable,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  ManifestValidationError,
  createClientKernel,
  createMemoryHostStorage,
  createNamespacedStorage,
  createNoopHostUi,
  matchesClientEventFilter,
  toDisposable,
  validateClientManifest,
  type ClientLiveEvent,
  type ClientPluginManifest,
  type HostUiBridge,
  type HostUiConfirmOptions,
  type HostUiNotifyOptions,
  type HostUiTone,
} from "./index.js";

function extManifest(overrides: Partial<ClientPluginManifest> = {}): ClientPluginManifest {
  return {
    id: "ext-sample",
    name: "Sample Extension",
    version: "0.1.0",
    description: "Host SDK test extension",
    capabilities: ["ui_slots", "lifecycle", "events", "routes", "commands", "storage"],
    uiSlots: [{ slot: "settings_panel", slotId: "sample-settings", title: "Sample", priority: 10 }],
    routes: [{ routeId: "Sample", title: "Sample", presentation: "screen" }],
    commands: [{ id: "sample.open", title: "Open Sample" }],
    ...overrides,
  };
}

describe("disposables", () => {
  it("runs toDisposable once and CompositeDisposable idempotently in LIFO order", () => {
    const order: string[] = [];
    const single = toDisposable(() => order.push("single"));
    single.dispose();
    single.dispose();
    expect(order).toEqual(["single"]);

    const composite = new CompositeDisposable();
    composite.add(() => order.push("first"));
    composite.add(toDisposable(() => order.push("second")));
    composite.dispose();
    composite.dispose();
    expect(order).toEqual(["single", "second", "first"]);
    expect(composite.isDisposed).toBe(true);

    composite.add(() => order.push("late"));
    expect(order).toEqual(["single", "second", "first", "late"]);
  });

  it("runs remaining disposables even if one throws", () => {
    const ran = vi.fn();
    const composite = new CompositeDisposable();
    composite.add(ran);
    composite.add(() => {
      throw new Error("boom");
    });
    expect(() => composite.dispose()).toThrow("boom");
    expect(ran).toHaveBeenCalledTimes(1);
  });
});

describe("namespaced storage", () => {
  it("isolates keys per plugin and strips prefixes on keys()", () => {
    const base = createMemoryHostStorage();
    const a = createNamespacedStorage(base, "alpha");
    const b = createNamespacedStorage(base, "beta");

    a.set("token", "a1");
    a.set("prefs", { compact: true });
    b.set("token", "b1");

    expect(a.get("token")).toBe("a1");
    expect(b.get("token")).toBe("b1");
    expect(a.keys()).toEqual(["token", "prefs"]);
    expect(b.keys()).toEqual(["token"]);
    expect(base.keys()).toEqual(["ext:alpha:token", "ext:alpha:prefs", "ext:beta:token"]);

    a.remove("token");
    expect(a.get("token")).toBeUndefined();
    expect(b.get("token")).toBe("b1");
  });

  it("rejects empty or padded pluginId namespaces", () => {
    const base = createMemoryHostStorage();
    expect(() => createNamespacedStorage(base, "")).toThrow(/pluginId/);
    expect(() => createNamespacedStorage(base, " alpha ")).toThrow(/pluginId/);
  });
});

describe("manifest validation for routes and commands", () => {
  it("validates routes and commands capabilities, uniqueness, and titles", () => {
    expect(() => validateClientManifest(extManifest())).not.toThrow();

    expect(() => validateClientManifest(extManifest({ capabilities: ["lifecycle"] }))).toThrow(ManifestValidationError);
    expect(() =>
      validateClientManifest(
        extManifest({
          capabilities: ["routes"],
          routes: [
            { routeId: "Dup", title: "One" },
            { routeId: "Dup", title: "Two" },
          ],
          commands: undefined,
          uiSlots: undefined,
        }),
      ),
    ).toThrow(/duplicate routeId/);
    expect(() =>
      validateClientManifest(
        extManifest({
          capabilities: ["routes"],
          routes: [{ routeId: "Empty", title: " " }],
          commands: undefined,
          uiSlots: undefined,
        }),
      ),
    ).toThrow(/title/);
    expect(() =>
      validateClientManifest(
        extManifest({
          capabilities: ["lifecycle"],
          routes: undefined,
          uiSlots: undefined,
          commands: [{ id: "cmd", title: "Run" }],
        }),
      ),
    ).toThrow(/commands/);
    expect(() =>
      validateClientManifest(
        extManifest({
          capabilities: ["commands"],
          routes: undefined,
          uiSlots: undefined,
          commands: [
            { id: "dup", title: "One" },
            { id: "dup", title: "Two" },
          ],
        }),
      ),
    ).toThrow(/duplicate command id/);
  });
});

describe("event filtering and Host SDK lifecycle", () => {
  it("matches topic wildcards and pluginId+topic filters", () => {
    const evt: ClientLiveEvent = { topic: "state_updated", pluginId: "focus", emittedAt: "2026-12-28T00:00:00Z" };
    expect(matchesClientEventFilter("*", evt)).toBe(true);
    expect(matchesClientEventFilter("state_updated", evt)).toBe(true);
    expect(matchesClientEventFilter("other", evt)).toBe(false);
    expect(matchesClientEventFilter({ pluginId: "focus" }, evt)).toBe(true);
    expect(matchesClientEventFilter({ pluginId: "health" }, evt)).toBe(false);
    expect(matchesClientEventFilter({ pluginId: "focus", topic: "state_updated" }, evt)).toBe(true);
    expect(matchesClientEventFilter({ pluginId: "focus", topic: "other" }, evt)).toBe(false);
  });

  it("isolates event errors, suppresses disabled plugins, and respects namespaced storage", () => {
    const errors: { pluginId: string; event: ClientLiveEvent; error: unknown }[] = [];
    const kernel = createClientKernel({
      platform: "desktop",
      onEventError: (pluginId, event, error) => {
        errors.push({ pluginId, event, error });
      },
    });
    const baseStorage = createMemoryHostStorage();
    kernel.registerService(HOST_STORAGE_TOKEN, baseStorage);

    const seen: string[] = [];
    kernel.registerPlugin({
      manifest: extManifest({ id: "alpha", uiSlots: undefined, routes: undefined, commands: undefined }),
      setup(ctx) {
        ctx.getStorage()?.set("flag", true);
        ctx.onEvent({ pluginId: "alpha" }, () => {
          throw new Error("alpha failed");
        });
        ctx.onEvent({ pluginId: "alpha" }, (evt) => {
          seen.push(`alpha:${evt.topic}`);
        });
      },
    });
    kernel.registerPlugin({
      manifest: extManifest({ id: "beta", uiSlots: undefined, routes: undefined, commands: undefined }),
      setup(ctx) {
        expect(ctx.getStorage()?.get("flag")).toBeUndefined();
        ctx.onEvent({ pluginId: "alpha" }, (evt) => {
          seen.push(`beta:${evt.topic}`);
        });
      },
    });

    expect(kernel.emitEvent({ topic: "changed", pluginId: "alpha" })).toBe(3);
    expect(seen).toEqual(["alpha:changed", "beta:changed"]);
    expect(errors).toHaveLength(1);
    expect(errors[0]?.pluginId).toBe("alpha");

    kernel.disablePlugin("alpha");
    seen.length = 0;
    expect(kernel.emitEvent({ topic: "changed", pluginId: "alpha" })).toBe(1);
    expect(seen).toEqual(["beta:changed"]);
  });

  it("registers and resolves routes, commands, and prioritized contributions", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const executed = vi.fn();

    kernel.registerPlugin({
      manifest: extManifest({
        id: "low",
        uiSlots: undefined,
        routes: [{ routeId: "LowRoute", title: "Low" }],
        commands: [{ id: "low.run", title: "Run Low" }],
      }),
      setup(ctx) {
        ctx.registerRoute("LowRoute", () => Promise.resolve({ default: () => "low-screen" }));
        ctx.registerCommand("low.run", executed);
        ctx.registerContribution("panel.items", "item-low", { label: "low" }, 5);
      },
    });

    kernel.registerPlugin({
      manifest: extManifest({ id: "high", uiSlots: undefined, routes: undefined, commands: undefined }),
      setup(ctx) {
        ctx.registerContribution("panel.items", "item-high", { label: "high" }, 50);
      },
    });

    expect(kernel.resolveRoutes().map((r) => r.declaration.routeId)).toEqual(["LowRoute"]);
    const loaded = await kernel.resolveRoute<() => string>("LowRoute")?.loader();
    expect(loaded?.default()).toBe("low-screen");

    expect(kernel.listCommands().map((c) => c.declaration.id)).toEqual(["low.run"]);
    expect(await kernel.executeCommand("low.run", { roomId: 7 })).toBe(true);
    expect(executed).toHaveBeenCalledWith({ roomId: 7 });
    expect(await kernel.executeCommand("missing.cmd")).toBe(false);

    expect(kernel.resolveContributions<{ label: string }>("panel.items").map((c) => c.value.label)).toEqual(["high", "low"]);

    kernel.disablePlugin("low");
    expect(kernel.resolveRoute("LowRoute")).toBeUndefined();
    expect(kernel.listCommands()).toHaveLength(0);
    expect(await kernel.executeCommand("low.run")).toBe(false);
    expect(kernel.resolveContributions<{ label: string }>("panel.items").map((c) => c.value.label)).toEqual(["high"]);
  });

  it("unregisterPlugin runs disposables, plugin.dispose, and clears every registration", async () => {
    const kernel = createClientKernel({ platform: "desktop" });
    const cleaned = vi.fn();
    const disposed = vi.fn();
    const onEvt = vi.fn();

    kernel.registerPlugin({
      manifest: extManifest({ id: "removable" }),
      setup(ctx) {
        ctx.addDisposable(cleaned);
        ctx.registerSlot("sample-settings", () => Promise.resolve({ default: "slot" }));
        ctx.registerRoute("Sample", () => Promise.resolve({ default: "route" }));
        ctx.registerCommand("sample.open", () => undefined);
        ctx.registerContribution("work_strip.room_focus", "provider", { active: true }, 10);
        ctx.onEvent({ pluginId: "removable" }, onEvt);
      },
      dispose: disposed,
    });

    expect(kernel.unregisterPlugin("removable")).toBe(true);
    expect(kernel.unregisterPlugin("removable")).toBe(false);
    expect(cleaned).toHaveBeenCalledTimes(1);
    expect(disposed).toHaveBeenCalledTimes(1);
    expect(kernel.listPlugins()).toHaveLength(0);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.resolveRoute("Sample")).toBeUndefined();
    expect(kernel.listCommands()).toHaveLength(0);
    expect(await kernel.executeCommand("sample.open")).toBe(false);
    expect(kernel.resolveContributions("work_strip.room_focus")).toHaveLength(0);
    expect(kernel.emitEvent({ topic: "changed", pluginId: "removable" })).toBe(0);
    expect(onEvt).not.toHaveBeenCalled();
  });

  it("syncServerPlugins updates known plugins and disables absent serverManaged plugins only", () => {
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerPlugin({
      manifest: extManifest({ id: "focus", serverManaged: true, uiSlots: undefined, routes: undefined, commands: undefined }),
    });
    kernel.registerPlugin({
      manifest: extManifest({ id: "health", serverManaged: true, uiSlots: undefined, routes: undefined, commands: undefined }),
    });
    kernel.registerPlugin({
      manifest: extManifest({ id: "local-only", serverManaged: false, uiSlots: undefined, routes: undefined, commands: undefined }),
    });

    const listener = vi.fn();
    kernel.subscribe(listener);

    kernel.syncServerPlugins([{ id: "focus", enabled: false }]);
    expect(kernel.isPluginEnabled("focus")).toBe(false);
    expect(kernel.isPluginEnabled("health")).toBe(false);
    expect(kernel.isPluginEnabled("local-only")).toBe(true);
    expect(listener).toHaveBeenCalledTimes(1);

    kernel.syncServerPlugins([
      { id: "focus", enabled: true },
      { id: "health", enabled: false },
    ]);
    expect(kernel.isPluginEnabled("focus")).toBe(true);
    expect(kernel.isPluginEnabled("health")).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);

    // Identical state produces no redundant notification.
    kernel.syncServerPlugins([
      { id: "focus", enabled: true },
      { id: "health", enabled: false },
    ]);
    expect(listener).toHaveBeenCalledTimes(2);
  });
});

describe("HOST_UI_TOKEN and createNoopHostUi", () => {
  it("exports a frozen host.ui service token re-exported identically from index", () => {
    expect(HOST_UI_TOKEN.id).toBe("host.ui");
    expect(Object.isFrozen(HOST_UI_TOKEN)).toBe(true);
    expect(HOST_UI_TOKEN).toBe(HOST_UI_TOKEN_DIRECT);
    expect(createNoopHostUi).toBe(createNoopHostUiDirect);
  });

  it("provides safe no-op defaults across confirm, notify, copyText, and openExternal", async () => {
    const ui: HostUiBridge = createNoopHostUi();
    const confirmOptions: HostUiConfirmOptions = {
      title: "Delete item?",
      message: "Cannot undo",
      confirmLabel: "Delete",
      cancelLabel: "Keep",
      destructive: true,
    };
    await expect(ui.confirm(confirmOptions)).resolves.toBe(false);

    const tones: readonly HostUiTone[] = ["neutral", "success", "warn", "danger"];
    for (const tone of tones) {
      const notifyOptions: HostUiNotifyOptions = {
        title: "Saved",
        body: "Done",
        tone,
        durationMs: 2500,
      };
      expect(ui.notify(notifyOptions)).toBeUndefined();
    }

    await expect(ui.copyText("sample text")).resolves.toBe(false);
    await expect(ui.openExternal("https://example.com")).resolves.toBe(false);
  });

  it("registers and resolves HOST_UI_TOKEN through the kernel service container", async () => {
    const kernel = createClientKernel({ platform: "desktop" });

    expect(kernel.hasService(HOST_UI_TOKEN)).toBe(false);
    expect(kernel.getService(HOST_UI_TOKEN)).toBeUndefined();
    expect(() => kernel.requireService(HOST_UI_TOKEN)).toThrow(/host\.ui/);

    const confirm = vi.fn<HostUiBridge["confirm"]>(() => Promise.resolve(true));
    const notify = vi.fn<HostUiBridge["notify"]>();
    const copyText = vi.fn<HostUiBridge["copyText"]>(() => Promise.resolve(true));
    const openExternal = vi.fn<HostUiBridge["openExternal"]>(() => Promise.resolve(true));
    const customUi: HostUiBridge = { confirm, notify, copyText, openExternal };

    kernel.registerService(HOST_UI_TOKEN, customUi);
    expect(kernel.hasService(HOST_UI_TOKEN)).toBe(true);
    expect(kernel.getService(HOST_UI_TOKEN)).toBe(customUi);

    let resolvedUi: HostUiBridge | undefined;
    kernel.registerPlugin({
      manifest: extManifest({ id: "ui-consumer", uiSlots: undefined, routes: undefined, commands: undefined }),
      setup(ctx) {
        resolvedUi = ctx.requireService(HOST_UI_TOKEN);
      },
    });

    const confirmOptions: HostUiConfirmOptions = { title: "Proceed?", destructive: false };
    const notifyOptions: HostUiNotifyOptions = { title: "Updated", tone: "success" };

    expect(resolvedUi).toBe(customUi);
    await expect(resolvedUi?.confirm(confirmOptions)).resolves.toBe(true);
    resolvedUi?.notify(notifyOptions);
    await expect(resolvedUi?.copyText("copied")).resolves.toBe(true);
    await expect(resolvedUi?.openExternal("https://example.com/docs")).resolves.toBe(true);

    expect(confirm).toHaveBeenCalledWith(confirmOptions);
    expect(notify).toHaveBeenCalledWith(notifyOptions);
    expect(copyText).toHaveBeenCalledWith("copied");
    expect(openExternal).toHaveBeenCalledWith("https://example.com/docs");

    const noopUi = createNoopHostUi();
    kernel.registerService(HOST_UI_TOKEN, noopUi);
    expect(kernel.requireService(HOST_UI_TOKEN)).toBe(noopUi);
  });
});
