import { describe, expect, it, vi } from "vitest";
import {
  ManifestValidationError,
  createClientKernel,
  createServiceToken,
  validateClientManifest,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientPluginManifest,
} from "./index.js";

function manifest(overrides: Partial<ClientPluginManifest> = {}): ClientPluginManifest {
  return {
    id: "sample-plugin",
    name: "Sample Plugin",
    version: "0.1.0",
    description: "Test plugin",
    capabilities: ["lifecycle"],
    ...overrides,
  };
}

describe("validateClientManifest", () => {
  it("accepts a valid manifest", () => {
    expect(() =>
      validateClientManifest(
        manifest({
          capabilities: ["ui_slots", "lifecycle"],
          uiSlots: [{ slot: "settings_panel", slotId: "sample-settings", title: "Sample", priority: 10 }],
          dependsOn: ["base-sync"],
        }),
      ),
    ).not.toThrow();
  });

  it("rejects non-kebab ids, missing ui_slots capability, duplicate slotIds, and self-dependencies", () => {
    expect(() => validateClientManifest(manifest({ id: "Sample_Plugin" }))).toThrow(ManifestValidationError);
    expect(() => validateClientManifest(manifest({ id: " " }))).toThrow(ManifestValidationError);
    expect(() =>
      validateClientManifest(
        manifest({
          capabilities: ["lifecycle"],
          uiSlots: [{ slot: "tab_bar", slotId: "tab", title: "Tab", priority: 1 }],
        }),
      ),
    ).toThrow(/ui_slots/);
    expect(() =>
      validateClientManifest(
        manifest({
          capabilities: ["ui_slots"],
          uiSlots: [
            { slot: "tab_bar", slotId: "dup", title: "One", priority: 1 },
            { slot: "settings_panel", slotId: "dup", title: "Two", priority: 2 },
          ],
        }),
      ),
    ).toThrow(/duplicate slotId/);
    expect(() => validateClientManifest(manifest({ dependsOn: ["sample-plugin"] }))).toThrow(/itself/);
  });
});

describe("createClientKernel", () => {
  it("provides typed service DI tokens and rejects missing required services", () => {
    const loggerToken = createServiceToken<{ log: (msg: string) => void }>("host.logger");
    const missingToken = createServiceToken<string>("host.missing");
    const kernel = createClientKernel({ platform: "mobile" });
    const log = vi.fn();

    expect(kernel.hasService(loggerToken)).toBe(false);
    expect(kernel.getService(loggerToken)).toBeUndefined();
    expect(() => kernel.requireService(missingToken)).toThrow(/host\.missing/);

    kernel.registerService(loggerToken, { log });
    expect(kernel.hasService(loggerToken)).toBe(true);
    kernel.requireService(loggerToken).log("ready");
    expect(log).toHaveBeenCalledWith("ready");
  });

  it("filters plugins by target platform and rejects duplicate registration", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const desktopOnly: ClientPlugin = { manifest: manifest({ id: "desktop-only", platforms: ["desktop"] }) };
    const shared: ClientPlugin = { manifest: manifest({ id: "shared-plugin", platforms: ["mobile", "desktop"] }) };

    expect(kernel.registerPlugin(desktopOnly)).toBe(false);
    expect(kernel.registerPlugin(shared)).toBe(true);
    expect(() => kernel.registerPlugin(shared)).toThrow(/already registered/);
    expect(kernel.listPlugins().map((p) => p.manifest.id)).toEqual(["shared-plugin"]);
  });

  it("rolls back plugin and slots if setup throws", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const broken: ClientPlugin = {
      manifest: manifest({
        id: "broken-setup",
        capabilities: ["ui_slots"],
        uiSlots: [{ slot: "settings_panel", slotId: "broken-slot", title: "Broken", priority: 5 }],
      }),
      setup(ctx) {
        ctx.registerSlot("broken-slot", () => Promise.resolve({ default: "component" }));
        throw new Error("boom");
      },
    };
    expect(() => kernel.registerPlugin(broken)).toThrow("boom");
    expect(kernel.listPlugins()).toHaveLength(0);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
  });

  it("resolves slots by priority descending then registration order and respects enable/disable", async () => {
    const kernel = createClientKernel({ platform: "desktop" });
    const low: ClientPlugin = {
      manifest: manifest({
        id: "low-plugin",
        capabilities: ["ui_slots"],
        uiSlots: [{ slot: "right_rail", slotId: "low-rail", title: "Low", priority: 10 }],
      }),
      setup(ctx) {
        ctx.registerSlot("low-rail", () => Promise.resolve({ default: () => "low" }));
      },
    };
    const highA: ClientPlugin = {
      manifest: manifest({
        id: "high-a",
        capabilities: ["ui_slots"],
        uiSlots: [{ slot: "right_rail", slotId: "high-a-rail", title: "High A", priority: 50 }],
      }),
      setup(ctx) {
        ctx.registerSlot("high-a-rail", () => Promise.resolve({ default: () => "high-a" }));
      },
    };
    const highB: ClientPlugin = {
      manifest: manifest({
        id: "high-b",
        capabilities: ["ui_slots"],
        uiSlots: [{ slot: "right_rail", slotId: "high-b-rail", title: "High B", priority: 50 }],
      }),
      setup(ctx) {
        ctx.registerSlot("high-b-rail", () => Promise.resolve({ default: () => "high-b" }));
      },
    };

    kernel.registerPlugin(low);
    kernel.registerPlugin(highA);
    kernel.registerPlugin(highB);

    expect(kernel.resolveSlots("right_rail").map((s) => s.pluginId)).toEqual(["high-a", "high-b", "low-plugin"]);
    const loaded = await kernel.resolveSlots<() => string>("right_rail")[0]!.loader();
    expect(loaded.default()).toBe("high-a");

    kernel.disablePlugin("high-a");
    expect(kernel.isPluginEnabled("high-a")).toBe(false);
    expect(kernel.resolveSlots("right_rail").map((s) => s.pluginId)).toEqual(["high-b", "low-plugin"]);

    kernel.enablePlugin("high-a");
    expect(kernel.resolveSlots("right_rail").map((s) => s.pluginId)).toEqual(["high-a", "high-b", "low-plugin"]);
  });

  it("dispatches lifecycle events in dependency order with per-plugin error isolation", async () => {
    const order: string[] = [];
    const errors: { pluginId: string; event: ClientLifecycleEvent; error: unknown }[] = [];
    const kernel = createClientKernel({
      platform: "mobile",
      onPluginError: (pluginId, event, error) => {
        errors.push({ pluginId, event, error });
      },
    });

    kernel.registerPlugin({
      manifest: manifest({ id: "feature-plugin", dependsOn: ["core-sync"] }),
      hooks: {
        onBoot: () => {
          order.push("feature");
        },
      },
    });
    kernel.registerPlugin({
      manifest: manifest({ id: "failing-plugin", dependsOn: ["core-sync"] }),
      hooks: {
        onBoot: () => {
          order.push("failing");
          throw new Error("isolated failure");
        },
      },
    });
    kernel.registerPlugin({
      manifest: manifest({ id: "core-sync" }),
      hooks: {
        onBoot: () => {
          order.push("core");
        },
      },
    });

    const result = await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    expect(order).toEqual(["core", "feature", "failing"]);
    expect(result.ok).toEqual(["core-sync", "feature-plugin"]);
    expect(result.failed).toHaveLength(1);
    expect(result.failed[0]?.pluginId).toBe("failing-plugin");
    expect(errors).toHaveLength(1);
  });

  it("rejects cyclic and missing dependencies on lifecycle dispatch", async () => {
    const cyclic = createClientKernel({ platform: "mobile" });
    cyclic.registerPlugin({ manifest: manifest({ id: "alpha", dependsOn: ["beta"] }) });
    cyclic.registerPlugin({ manifest: manifest({ id: "beta", dependsOn: ["alpha"] }) });
    await expect(cyclic.dispatchLifecycle({ type: "foreground" })).rejects.toThrow(/Circular/);

    const missing = createClientKernel({ platform: "mobile" });
    missing.registerPlugin({ manifest: manifest({ id: "orphan", dependsOn: ["ghost"] }) });
    await expect(missing.dispatchLifecycle({ type: "foreground" })).rejects.toThrow(/unregistered plugin "ghost"/);
  });

  it("notifies subscribers and increments version on state changes", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const listener = vi.fn();
    const unsub = kernel.subscribe(listener);
    const v0 = kernel.getVersion();

    kernel.registerService(createServiceToken<number>("counter"), 1);
    kernel.registerPlugin({ manifest: manifest({ id: "obs-plugin" }) });
    kernel.disablePlugin("obs-plugin");
    expect(kernel.getVersion()).toBe(v0 + 3);
    expect(listener).toHaveBeenCalledTimes(3);

    unsub();
    kernel.enablePlugin("obs-plugin");
    expect(listener).toHaveBeenCalledTimes(3);
  });
});
