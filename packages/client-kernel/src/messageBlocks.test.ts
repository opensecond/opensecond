import { describe, expect, it } from "vitest";
import { HOST_MESSAGE_BLOCKS_TOKEN, createClientKernel, createMessageBlockRegistry } from "./index";

describe("createMessageBlockRegistry", () => {
  it("registers, resolves, lists, and clears renderers with typed context and output", () => {
    const registry = createMessageBlockRegistry();
    expect(registry.has("task_card")).toBe(false);
    expect(registry.resolve("task_card")).toBeUndefined();
    expect(registry.listKinds()).toEqual([]);

    const dispose = registry.register<{ readonly prefix: string }, string>(
      "task_card",
      (block, ctx) => `${ctx.prefix}:${String((block as { title?: string }).title ?? "")}`,
      "tasks",
    );

    expect(registry.has("task_card")).toBe(true);
    expect(registry.listKinds()).toEqual(["task_card"]);
    const resolved = registry.resolve<{ readonly prefix: string }, string>("task_card");
    expect(resolved?.({ title: "Ship registry" }, { prefix: "TASK" })).toBe("TASK:Ship registry");

    dispose();
    expect(registry.has("task_card")).toBe(false);
    expect(registry.resolve("task_card")).toBeUndefined();

    // Disposing twice is a safe no-op.
    dispose();
    expect(registry.listKinds()).toEqual([]);

    registry.register("a", () => "a");
    registry.register("b", () => "b");
    expect(registry.listKinds()).toEqual(["a", "b"]);
    registry.clear();
    expect(registry.listKinds()).toEqual([]);
  });

  it("handles duplicate overrides without letting a stale disposer remove the replacement", () => {
    const registry = createMessageBlockRegistry();
    const disposeFirst = registry.register("status", () => "first", "alpha");
    const disposeSecond = registry.register("status", () => "second", "beta");

    expect(registry.resolve("status")?.({}, {})).toBe("second");

    // Disposing the overridden entry must not remove the active override.
    disposeFirst();
    expect(registry.has("status")).toBe(true);
    expect(registry.resolve("status")?.({}, {})).toBe("second");

    // Disposing the active entry cleans it up cleanly.
    disposeSecond();
    expect(registry.has("status")).toBe(false);
    expect(registry.resolve("status")).toBeUndefined();
  });

  it("rejects empty or untrimmed block kind identifiers", () => {
    const registry = createMessageBlockRegistry();
    expect(() => registry.register("", () => null)).toThrow();
    expect(() => registry.register("   ", () => null)).toThrow();
    expect(() => registry.register(" padded", () => null)).toThrow();
    expect(() => registry.register("padded ", () => null)).toThrow();
  });

  it("unregisters only the deleted plugin's renderers and falls back to undefined", () => {
    const registry = createMessageBlockRegistry();
    registry.register("task_summary", () => "task-summary", "tasks");
    registry.register("task_checklist", () => "task-checklist", "tasks");
    registry.register("note_card", () => "note-card", "notes");
    registry.register("core_callout", () => "core-callout");

    expect(registry.unregisterByPlugin("tasks")).toBe(2);
    expect(registry.resolve("task_summary")).toBeUndefined();
    expect(registry.resolve("task_checklist")).toBeUndefined();
    expect(registry.has("note_card")).toBe(true);
    expect(registry.has("core_callout")).toBe(true);
    expect(registry.listKinds()).toEqual(["note_card", "core_callout"]);

    // Unregistering an already-removed plugin is a clean no-op.
    expect(registry.unregisterByPlugin("tasks")).toBe(0);
  });

  it("integrates with ClientKernel via HOST_MESSAGE_BLOCKS_TOKEN and plugin disposal", () => {
    const kernel = createClientKernel({ platform: "web" });
    const registry = createMessageBlockRegistry();
    kernel.registerService(HOST_MESSAGE_BLOCKS_TOKEN, registry);

    kernel.registerPlugin({
      manifest: {
        id: "tasks",
        name: "Tasks",
        version: "1.0.0",
        description: "Tasks plugin",
        capabilities: [],
      },
      setup(ctx) {
        const blocks = ctx.requireService(HOST_MESSAGE_BLOCKS_TOKEN);
        ctx.addDisposable(blocks.register("task_card", (block) => ({ rendered: block }), ctx.pluginId));
      },
    });

    expect(HOST_MESSAGE_BLOCKS_TOKEN.id).toBe("host.message_blocks");
    expect(registry.resolve("task_card")?.({ id: 7 }, {})).toEqual({ rendered: { id: 7 } });

    kernel.unregisterPlugin("tasks");
    expect(registry.has("task_card")).toBe(false);
    expect(registry.resolve("task_card")).toBeUndefined();
  });
});
