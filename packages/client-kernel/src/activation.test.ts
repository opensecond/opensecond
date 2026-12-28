import { describe, expect, it, vi } from "vitest";
import {
  ManifestValidationError,
  createClientKernel,
  validateClientManifest,
  type ClientActivationEvent,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientPluginManifest,
} from "./index.js";

function createDeferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (error: unknown) => void } {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeManifest(overrides: Partial<ClientPluginManifest> = {}): ClientPluginManifest {
  return {
    id: "lazy-sample",
    name: "Lazy Sample",
    version: "0.1.0",
    description: "Lazy activation test plugin",
    capabilities: ["lifecycle"],
    ...overrides,
  };
}

describe("activationEvents manifest validation", () => {
  it("accepts all supported activation event patterns", () => {
    expect(() =>
      validateClientManifest(
        makeManifest({
          activationEvents: [
            "*",
            "onBoot",
            "onSlot:settings_panel",
            "onSlot:composer_action",
            "onRoute:SampleScreen",
            "onCommand:sample.open",
            "onEvent:sample_updated",
          ],
        }),
      ),
    ).not.toThrow();
  });

  it("rejects empty, untrimmed, malformed, unknown-slot, and duplicate activationEvents", () => {
    const badCases: readonly ClientActivationEvent[] = [
      "" as ClientActivationEvent,
      "   " as ClientActivationEvent,
      " onBoot" as ClientActivationEvent,
      "onBoot " as ClientActivationEvent,
      "onUnknown:foo" as ClientActivationEvent,
      "onSlot:invalid_slot" as ClientActivationEvent,
      "onRoute:",
      "onRoute: padded",
      "onCommand:",
      "onEvent: ",
    ];
    for (const invalid of badCases) {
      expect(() => validateClientManifest(makeManifest({ activationEvents: [invalid] }))).toThrow(ManifestValidationError);
    }

    expect(() => validateClientManifest(makeManifest({ activationEvents: ["onBoot", "onBoot"] }))).toThrow(/duplicate activationEvent/);
  });
});

describe("lazy plugin registration and activation", () => {
  it("registers lazy plugins without invoking loader or setup, checks platform, and rejects duplicates", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const listener = vi.fn();
    kernel.subscribe(listener);

    const loader = vi.fn(() => Promise.resolve<ClientPlugin>({ manifest: makeManifest() }));
    expect(kernel.registerLazyPlugin(makeManifest({ id: "desktop-only", platforms: ["desktop"] }), loader)).toBe(false);
    expect(listener).not.toHaveBeenCalled();

    expect(kernel.registerPlugin({ manifest: makeManifest({ id: "eager-one" }) })).toBe(true);
    expect(kernel.registerLazyPlugin(makeManifest({ id: "lazy-one", platforms: ["mobile", "desktop"] }), loader)).toBe(true);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(loader).not.toHaveBeenCalled();

    expect(() => kernel.registerLazyPlugin(makeManifest({ id: "lazy-one" }), loader)).toThrow(/already registered/);
    expect(() => kernel.registerLazyPlugin(makeManifest({ id: "eager-one" }), loader)).toThrow(/already registered/);
    expect(() => kernel.registerPlugin({ manifest: makeManifest({ id: "lazy-one" }) })).toThrow(/already registered/);

    expect(kernel.isPluginActivated("eager-one")).toBe(true);
    expect(kernel.isPluginActivated("lazy-one")).toBe(false);
    expect(kernel.isPluginActivated("missing")).toBe(false);
    expect(kernel.listPlugins().map((r) => ({ id: r.manifest.id, activated: r.activated, order: r.order }))).toEqual([
      { id: "eager-one", activated: true, order: 0 },
      { id: "lazy-one", activated: false, order: 1 },
    ]);
  });

  it("activates direct and default-export plugins, deduplicates concurrent loads, and returns false for unknown", async () => {
    const kernel = createClientKernel({ platform: "desktop" });
    const deferredA = createDeferred<ClientPlugin>();
    const setupA = vi.fn();
    const loaderA = vi.fn(() => deferredA.promise);

    const setupB = vi.fn();
    const loaderB = vi.fn(() => Promise.resolve({ default: { manifest: makeManifest({ id: "default-exp" }), setup: setupB } }));

    kernel.registerLazyPlugin(makeManifest({ id: "direct-exp" }), loaderA);
    kernel.registerLazyPlugin(makeManifest({ id: "default-exp" }), loaderB);

    expect(await kernel.activatePlugin("unknown")).toBe(false);

    const p1 = kernel.activatePlugin("direct-exp");
    const p2 = kernel.activatePlugin("direct-exp");
    expect(p1).toBe(p2);
    expect(loaderA).toHaveBeenCalledTimes(1);

    deferredA.resolve({ manifest: makeManifest({ id: "direct-exp" }), setup: setupA });
    expect(await Promise.all([p1, p2])).toEqual([true, true]);
    expect(setupA).toHaveBeenCalledTimes(1);
    expect(kernel.isPluginActivated("direct-exp")).toBe(true);

    // Repeat call stays true without re-running loader or setup.
    expect(await kernel.activatePlugin("direct-exp")).toBe(true);
    expect(loaderA).toHaveBeenCalledTimes(1);
    expect(setupA).toHaveBeenCalledTimes(1);

    expect(await kernel.activatePlugin("default-exp")).toBe(true);
    expect(setupB).toHaveBeenCalledTimes(1);
    expect(kernel.listPlugins().map((r) => ({ id: r.manifest.id, activated: r.activated }))).toEqual([
      { id: "direct-exp", activated: true },
      { id: "default-exp", activated: true },
    ]);
  });

  it("activateForEvent matches slot, route, command, event, onBoot, and wildcard with fault isolation", async () => {
    const errors: { pluginId: string; event: ClientLifecycleEvent; error: unknown }[] = [];
    const kernel = createClientKernel({
      platform: "desktop",
      onPluginError: (pluginId, event, error) => {
        errors.push({ pluginId, event, error });
      },
    });

    const register = (id: string, events: readonly ClientActivationEvent[], fail = false): void => {
      const m = makeManifest({ id, activationEvents: events });
      kernel.registerLazyPlugin(m, () => {
        if (fail) return Promise.reject(new Error(`${id} failed`));
        return Promise.resolve({ manifest: m });
      });
    };

    register("slot-plugin", ["onSlot:settings_panel"]);
    register("route-plugin", ["onRoute:Focus"]);
    register("command-plugin", ["onCommand:focus.toggle"]);
    register("event-plugin", ["onEvent:focus_updated"]);
    register("boot-ok", ["onBoot"]);
    register("boot-fail", ["onBoot"], true);
    register("wildcard-plugin", ["*"]);

    expect(await kernel.activateForEvent("onSlot:settings_panel")).toEqual(["slot-plugin", "wildcard-plugin"]);
    // Already-activated wildcard plugin is not returned again.
    expect(await kernel.activateForEvent("onRoute:Focus")).toEqual(["route-plugin"]);
    expect(await kernel.activateForEvent("onCommand:focus.toggle")).toEqual(["command-plugin"]);
    expect(await kernel.activateForEvent("onEvent:focus_updated")).toEqual(["event-plugin"]);
    expect(await kernel.activateForEvent("onBoot")).toEqual(["boot-ok"]);

    expect(kernel.isPluginActivated("boot-ok")).toBe(true);
    expect(kernel.isPluginActivated("boot-fail")).toBe(false);
    expect(errors).toHaveLength(1);
    expect(errors[0]?.pluginId).toBe("boot-fail");
    expect(errors[0]?.event).toEqual({ type: "boot", serverId: null });
  });

  it("suppresses disabled plugins via defaultEnabled, disablePlugin, syncServerPlugins, and mid-flight disable", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const loaderOff = vi.fn(() => Promise.resolve({ manifest: makeManifest({ id: "off-default", defaultEnabled: false }) }));
    const loaderServer = vi.fn(() => Promise.resolve({ manifest: makeManifest({ id: "srv-managed", serverManaged: true }) }));
    const deferredMid = createDeferred<ClientPlugin>();
    const setupMid = vi.fn();

    kernel.registerLazyPlugin(makeManifest({ id: "off-default", defaultEnabled: false, activationEvents: ["onBoot"] }), loaderOff);
    kernel.registerLazyPlugin(makeManifest({ id: "srv-managed", serverManaged: true, activationEvents: ["onBoot"] }), loaderServer);
    kernel.registerLazyPlugin(makeManifest({ id: "mid-flight", activationEvents: ["onCommand:mid"] }), () => deferredMid.promise);

    kernel.syncServerPlugins([]);
    expect(kernel.isPluginEnabled("srv-managed")).toBe(false);
    expect(await kernel.activateForEvent("onBoot")).toEqual([]);
    expect(loaderOff).not.toHaveBeenCalled();
    expect(loaderServer).not.toHaveBeenCalled();

    const pendingMid = kernel.activatePlugin("mid-flight");
    expect(kernel.disablePlugin("mid-flight")).toBe(true);
    deferredMid.resolve({ manifest: makeManifest({ id: "mid-flight" }), setup: setupMid });
    expect(await pendingMid).toBe(false);
    expect(setupMid).not.toHaveBeenCalled();
    expect(kernel.isPluginActivated("mid-flight")).toBe(false);

    kernel.enablePlugin("off-default");
    expect(await kernel.activatePlugin("off-default")).toBe(true);
    expect(loaderOff).toHaveBeenCalledTimes(1);
    expect(kernel.isPluginActivated("off-default")).toBe(true);
  });

  it("rolls back on loader error, mismatched manifest id, and setup failure so retries succeed", async () => {
    const kernel = createClientKernel({ platform: "desktop" });

    // 1. Loader error keeps plugin pending and retryable.
    let shouldFailLoad = true;
    const flakyManifest = makeManifest({ id: "flaky-load" });
    kernel.registerLazyPlugin(flakyManifest, () => {
      if (shouldFailLoad) return Promise.reject(new Error("network blip"));
      return Promise.resolve({ manifest: flakyManifest });
    });
    await expect(kernel.activatePlugin("flaky-load")).rejects.toThrow("network blip");
    expect(kernel.isPluginActivated("flaky-load")).toBe(false);
    shouldFailLoad = false;
    expect(await kernel.activatePlugin("flaky-load")).toBe(true);
    expect(kernel.isPluginActivated("flaky-load")).toBe(true);

    // 2. Mismatched loaded manifest id rejects without calling setup.
    const wrongSetup = vi.fn();
    kernel.registerLazyPlugin(makeManifest({ id: "expected-id" }), () =>
      Promise.resolve({ manifest: makeManifest({ id: "wrong-id" }), setup: wrongSetup }),
    );
    await expect(kernel.activatePlugin("expected-id")).rejects.toThrow(/mismatched manifest id "wrong-id"/);
    expect(wrongSetup).not.toHaveBeenCalled();
    expect(kernel.isPluginActivated("expected-id")).toBe(false);

    // 3. setup() error rolls back slots, routes, commands, contributions, eventSubs, and disposes resources.
    let shouldFailSetup = true;
    const cleaned = vi.fn();
    const onEvt = vi.fn();
    const rollbackManifest = makeManifest({
      id: "rollback-me",
      capabilities: ["ui_slots", "routes", "commands", "events"],
      uiSlots: [{ slot: "settings_panel", slotId: "rb-slot", title: "RB", priority: 1 }],
      routes: [{ routeId: "RbRoute", title: "RB Route" }],
      commands: [{ id: "rb.cmd", title: "RB Cmd" }],
    });
    kernel.registerLazyPlugin(rollbackManifest, () =>
      Promise.resolve({
        manifest: rollbackManifest,
        setup(ctx) {
          ctx.addDisposable(cleaned);
          ctx.registerSlot("rb-slot", () => Promise.resolve({ default: "slot" }));
          ctx.registerRoute("RbRoute", () => Promise.resolve({ default: "route" }));
          ctx.registerCommand("rb.cmd", () => undefined);
          ctx.registerContribution("rb.point", "item", { ok: true }, 1);
          ctx.onEvent("*", onEvt);
          if (shouldFailSetup) throw new Error("setup failed");
        },
      }),
    );

    await expect(kernel.activatePlugin("rollback-me")).rejects.toThrow("setup failed");
    expect(cleaned).toHaveBeenCalledTimes(1);
    expect(kernel.isPluginActivated("rollback-me")).toBe(false);
    expect(kernel.listPlugins().find((r) => r.manifest.id === "rollback-me")?.activated).toBe(false);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.resolveRoute("RbRoute")).toBeUndefined();
    expect(kernel.listCommands()).toHaveLength(0);
    expect(kernel.resolveContributions("rb.point")).toHaveLength(0);
    expect(kernel.emitEvent({ topic: "ping" })).toBe(0);
    expect(onEvt).not.toHaveBeenCalled();

    shouldFailSetup = false;
    expect(await kernel.activatePlugin("rollback-me")).toBe(true);
    expect(kernel.isPluginActivated("rollback-me")).toBe(true);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(1);
    expect(kernel.resolveRoute("RbRoute")).toBeDefined();
    expect(kernel.listCommands()).toHaveLength(1);
    expect(kernel.resolveContributions("rb.point")).toHaveLength(1);
    expect(kernel.emitEvent({ topic: "ping" })).toBe(1);
    expect(onEvt).toHaveBeenCalledTimes(1);
  });

  it("unregisterPlugin removes pending lazy plugins and ignores in-flight resolutions and rejections", async () => {
    const kernel = createClientKernel({ platform: "desktop" });

    // Pending lazy plugin.
    const pendingLoader = vi.fn(() => Promise.resolve({ manifest: makeManifest({ id: "pending" }) }));
    kernel.registerLazyPlugin(makeManifest({ id: "pending" }), pendingLoader);
    expect(kernel.unregisterPlugin("pending")).toBe(true);
    expect(kernel.unregisterPlugin("pending")).toBe(false);
    expect(kernel.listPlugins()).toHaveLength(0);
    expect(await kernel.activatePlugin("pending")).toBe(false);
    expect(pendingLoader).not.toHaveBeenCalled();

    // In-flight resolution after unregister.
    const deferredResolve = createDeferred<ClientPlugin>();
    const setupAfterUnreg = vi.fn();
    kernel.registerLazyPlugin(makeManifest({ id: "in-flight-resolve" }), () => deferredResolve.promise);
    const pResolve = kernel.activatePlugin("in-flight-resolve");
    expect(kernel.unregisterPlugin("in-flight-resolve")).toBe(true);
    deferredResolve.resolve({ manifest: makeManifest({ id: "in-flight-resolve" }), setup: setupAfterUnreg });
    expect(await pResolve).toBe(false);
    expect(setupAfterUnreg).not.toHaveBeenCalled();
    expect(kernel.isPluginActivated("in-flight-resolve")).toBe(false);
    expect(kernel.listPlugins()).toHaveLength(0);

    // In-flight rejection after unregister.
    const deferredReject = createDeferred<ClientPlugin>();
    kernel.registerLazyPlugin(makeManifest({ id: "in-flight-reject" }), () => deferredReject.promise);
    const pReject = kernel.activatePlugin("in-flight-reject");
    expect(kernel.unregisterPlugin("in-flight-reject")).toBe(true);
    deferredReject.reject(new Error("late failure"));
    expect(await pReject).toBe(false);
    expect(kernel.isPluginActivated("in-flight-reject")).toBe(false);
    expect(kernel.listPlugins()).toHaveLength(0);
  });
});
