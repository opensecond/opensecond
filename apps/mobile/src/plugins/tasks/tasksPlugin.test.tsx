import { readFileSync } from "node:fs";
import type { ClientLifecycleEvent } from "@opensecond/client-kernel";
import type { OutboxHandler } from "@opensecond/client-sync/syncEngine";
import { describe, expect, it, vi } from "vitest";
import type { OpenSecondApi } from "@/api";
import type { SyncEngine } from "@/sync";
import { opensecondLink, resolveExtensionAliasRoute } from "@/navigation/opensecondLink";
import { BUILT_IN_MOBILE_PLUGINS, createMobileKernel } from "../kernel";
import { HOST_MESSAGE_BLOCKS_TOKEN } from "../tokens";
import { TASKS_ROUTE_IDS, tasksManifest, tasksPlugin } from "./index";

const TASKS_INDEX_SOURCE = readFileSync(new URL("./index.ts", import.meta.url), "utf8");

describe("Mobile tasks plugin thin lazy adapter", () => {
  it("keeps static entry imports strictly to @opensecond/ext-tasks/manifest for fast Hermes cold boot", () => {
    expect(TASKS_INDEX_SOURCE).toContain('from "@opensecond/ext-tasks/manifest"');
    // Must not eagerly import runtime code from @opensecond/ext-tasks/mobile or @opensecond/ext-tasks/api.
    expect(TASKS_INDEX_SOURCE).not.toMatch(
      /^import\s+(?!type\b)[^;]+from\s+["']@opensecond\/ext-tasks\/(?:mobile|api|mirror|work-items)["']/m,
    );
    expect(TASKS_INDEX_SOURCE).not.toMatch(/from\s+["']@\/features\/(?:tasks|issues|needsYou|liveWork)/);
    expect(tasksManifest.id).toBe("tasks");
  });

  it("resolves all tasks, issues, waiting, projects, goals, and report deep-link aliases into ExtensionRoute", () => {
    const kernel = createMobileKernel();

    const cases: readonly [string, { routeId: string; title: string; params?: Record<string, string> }][] = [
      ["tasks", { routeId: TASKS_ROUTE_IDS.tasks, title: "Tasks" }],
      ["today", { routeId: TASKS_ROUTE_IDS.tasks, title: "Tasks" }],
      ["task/42", { routeId: TASKS_ROUTE_IDS.taskDetail, title: "Task", params: { id: "42" } }],
      ["issues", { routeId: TASKS_ROUTE_IDS.issuesBoard, title: "Issues" }],
      ["issue/99", { routeId: TASKS_ROUTE_IDS.issueDetail, title: "Issue", params: { threadId: "99" } }],
      ["issues/older", { routeId: TASKS_ROUTE_IDS.olderIssues, title: "Older issues" }],
      ["waiting", { routeId: TASKS_ROUTE_IDS.needsYou, title: "Waiting" }],
      ["projects", { routeId: TASKS_ROUTE_IDS.projects, title: "Projects" }],
      ["project/7", { routeId: TASKS_ROUTE_IDS.projectDetail, title: "Project", params: { id: "7" } }],
      ["area/3", { routeId: TASKS_ROUTE_IDS.projectDetail, title: "Project", params: { id: "3" } }],
      ["goals", { routeId: TASKS_ROUTE_IDS.goals, title: "Goals" }],
      ["goal/11", { routeId: TASKS_ROUTE_IDS.goalDetail, title: "Goal", params: { id: "11" } }],
      ["report", { routeId: TASKS_ROUTE_IDS.weeklyReport, title: "Weekly report" }],
    ];

    for (const [path, expected] of cases) {
      expect(resolveExtensionAliasRoute(path, kernel), path).toEqual(expected);
      expect(opensecondLink(`opensecond://${path}`, kernel), path).toEqual({
        screen: "ExtensionRoute",
        ...expected,
      });
    }
  });

  it("registers message blocks, roomViewOverrides, avatarDecorators, messageDecorators, and guarded slots", () => {
    const kernel = createMobileKernel();

    const blockRegistry = kernel.requireService(HOST_MESSAGE_BLOCKS_TOKEN);
    for (const kind of ["issue_card", "issue_list", "issue_duplicate", "how_tasks_work"] as const) {
      expect(blockRegistry.resolve(kind), kind).toBeTypeOf("function");
    }

    const overrides = kernel.resolveRoomViewOverrides();
    expect(overrides.some((entry) => entry.pluginId === "tasks" && entry.id === "tasks.issues_channel_board")).toBe(true);

    const avatarDecorators = kernel.resolveAvatarDecorators();
    expect(avatarDecorators.some((entry) => entry.pluginId === "tasks" && entry.id === "tasks.live_work_avatar")).toBe(true);

    const messageDecorators = kernel.resolveMessageDecorators();
    expect(messageDecorators.some((entry) => entry.pluginId === "tasks" && entry.id === "tasks.thread_update_row")).toBe(true);
    expect(messageDecorators.some((entry) => entry.pluginId === "tasks" && entry.id === "tasks.proposal_cards_footer")).toBe(true);

    expect(kernel.resolveSlots("task_badge").some((s) => s.pluginId === "tasks")).toBe(true);
    expect(kernel.resolveSlots("chat_header_action").some((s) => s.pluginId === "tasks")).toBe(true);
    expect(kernel.resolveSlots("composer_action").some((s) => s.pluginId === "tasks")).toBe(true);
    expect(kernel.resolveSlots("chat_message_action").some((s) => s.pluginId === "tasks")).toBe(true);
  });

  it("registers and executes the create_task OutboxHandler and disposes cleanly on unregister", async () => {
    const handlers = new Map<string, OutboxHandler>();
    const apply = vi.fn(async () => ({ ok: true }));
    const syncEngine = {
      registerOutboxHandler: vi.fn((kind: string, handler: OutboxHandler) => {
        handlers.set(kind, handler);
        return () => {
          if (handlers.get(kind) === handler) handlers.delete(kind);
        };
      }),
    } as unknown as SyncEngine;
    const api = { settings: { apply } } as unknown as OpenSecondApi;

    const kernel = createMobileKernel({
      services: { api, syncEngine },
      plugins: BUILT_IN_MOBILE_PLUGINS,
    });

    expect(handlers.has("create_task")).toBe(true);
    const handler = handlers.get("create_task")!;
    await handler("srv-1", {
      clientId: "task-1",
      serverId: "srv-1",
      kind: "create_task",
      roomId: null,
      targetId: null,
      payloadJson: JSON.stringify({ title: "Ship empty core mobile" }),
      status: "pending",
      attempts: 0,
      nextRetryAt: null,
      lastError: null,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    });
    expect(apply).toHaveBeenCalledWith({ taskCreate: "Ship empty core mobile" });

    expect(kernel.unregisterPlugin(tasksPlugin.manifest.id)).toBe(true);
    expect(handlers.has("create_task")).toBe(false);
  });

  it("boots cleanly and removes all routes, aliases, blocks, and contributions when tasks plugin is disabled or omitted", async () => {
    const events: ClientLifecycleEvent[] = [
      { type: "boot", serverId: "srv-1" },
      { type: "foreground" },
      { type: "background" },
      { type: "network_change", online: true, link: "wifi" },
      { type: "server_change", previousServerId: "srv-1", serverId: "srv-2" },
      { type: "sign_out", previousServerId: "srv-2" },
    ];

    const omitted = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== "tasks"),
    });
    const disabled = createMobileKernel();
    expect(disabled.disablePlugin("tasks")).toBe(true);

    for (const kernel of [omitted, disabled]) {
      for (const path of ["tasks", "task/42", "issues", "issue/10", "waiting", "projects", "project/4", "goals", "report"]) {
        expect(resolveExtensionAliasRoute(path, kernel), path).toBeNull();
        expect(opensecondLink(`opensecond://${path}`, kernel), path).toBeNull();
      }
      for (const routeId of Object.values(TASKS_ROUTE_IDS)) {
        expect(kernel.resolveRoute(routeId), routeId).toBeUndefined();
      }
      for (const event of events) {
        const result = await kernel.dispatchLifecycle(event);
        expect(result.failed).toEqual([]);
      }
    }

    // Unregistering also disposes block renderers and contributions cleanly.
    const unregistered = createMobileKernel();
    expect(unregistered.unregisterPlugin("tasks")).toBe(true);
    const blockRegistry = unregistered.requireService(HOST_MESSAGE_BLOCKS_TOKEN);
    for (const kind of ["issue_card", "issue_list", "issue_duplicate", "how_tasks_work"] as const) {
      expect(blockRegistry.resolve(kind), kind).toBeUndefined();
    }
    expect(unregistered.resolveRoomViewOverrides().filter((e) => e.pluginId === "tasks")).toEqual([]);
    expect(unregistered.resolveAvatarDecorators().filter((e) => e.pluginId === "tasks")).toEqual([]);
    expect(unregistered.resolveMessageDecorators().filter((e) => e.pluginId === "tasks")).toEqual([]);
  });
});
