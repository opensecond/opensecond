import { ApiError } from "@/api/client.ts";
import type { SpaceView } from "@/api/types.ts";
import { applyTaskLiveOverlay } from "@/features/tasks/taskHierarchy.ts";
import { persistWorkspaceSnapshot } from "../offlineCache.ts";
import { MAX_PLUGIN_EVENTS } from "./helpers.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

type DomainsSlice = Pick<
  WorkspaceState,
  | "applyTaskLiveEvent"
  | "refreshPlugins"
  | "applyPluginEvent"
  | "setOnboardingState"
  | "setSpaces"
  | "setActiveSpaceId"
  | "refreshSpaces"
  | "createSpace"
  | "updateSpace"
  | "deleteSpace"
  | "refreshConnections"
  | "bumpGoalsVersion"
  | "applyOnboardingChanged"
>;

export function createDomainsSlice(
  rt: WorkspaceRuntime,
  set: WorkspaceSet,
  get: WorkspaceGet,
  sync: WorkspaceSyncController,
): DomainsSlice {
  return {
    applyTaskLiveEvent: (event) => {
      set((s) => {
        const nextById = { ...s.taskLiveById, [event.taskId]: event };
        const issues = s.state?.issues;
        if (!issues || !s.state) {
          return { taskLiveById: nextById, taskLiveSeq: s.taskLiveSeq + 1 };
        }
        const idx = issues.findIndex((iss) => iss.id === event.taskId);
        if (idx === -1) {
          return { taskLiveById: nextById, taskLiveSeq: s.taskLiveSeq + 1 };
        }
        const nextIssues = [...issues];
        nextIssues[idx] = applyTaskLiveOverlay(issues[idx]!, event);
        return {
          taskLiveById: nextById,
          taskLiveSeq: s.taskLiveSeq + 1,
          state: { ...s.state, issues: nextIssues },
        };
      });
      const next = get();
      if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
        persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
      }
    },

    refreshPlugins: async () => {
      if (!rt.client || get().connectionMode === "preview") return;
      const page = await rt.client.getPlugins();
      set({ plugins: page.plugins, pluginsLoaded: true });
    },

    applyPluginEvent: (event) => {
      set((s) => {
        const next = [...s.pluginEvents, event];
        return {
          pluginEvents: next.length > MAX_PLUGIN_EVENTS ? next.slice(next.length - MAX_PLUGIN_EVENTS) : next,
        };
      });
    },

    setOnboardingState: (onboardingState) => set({ onboardingState }),

    setSpaces: (spaces) =>
      set((s) => ({
        spaces,
        spacesLoaded: true,
        activeSpaceId: s.activeSpaceId === 1 || spaces.some((sp) => sp.id === s.activeSpaceId) ? s.activeSpaceId : 1,
      })),

    setActiveSpaceId: (activeSpaceId) => {
      const prevSpaceId = get().activeSpaceId;
      set({ activeSpaceId });
      if (prevSpaceId !== activeSpaceId && rt.client && get().connectionMode !== "preview") {
        sync.preloadTopRooms({ spaceId: activeSpaceId }).catch(() => undefined);
      }
    },

    refreshSpaces: async () => {
      if (!rt.client || get().connectionMode === "preview") return get().spaces;
      try {
        const page = await rt.client.listSpaces();
        if (!Array.isArray(page?.spaces)) return get().spaces;
        get().setSpaces(page.spaces);
        return page.spaces;
      } catch (err) {
        if (err instanceof ApiError && (err.status === 404 || err.status === 405)) {
          set({ spacesLoaded: true });
        }
        return get().spaces;
      }
    },

    createSpace: async (request) => {
      let created: SpaceView;
      if (!rt.client || get().connectionMode === "preview") {
        const existing = get().spaces;
        const id = Math.max(1, ...existing.map((s) => s.id)) + 1;
        created = {
          id,
          name: request.name,
          kind: "shared",
          personal: false,
          slug: request.slug ?? null,
          description: request.description ?? null,
          accent: request.accent ?? null,
          defaultModel: request.defaultModel ?? null,
          home: null,
          createdAt: new Date().toISOString(),
        };
      } else {
        created = await rt.client.createSpace(request);
      }
      set((s) => {
        const base = s.spaces.some((sp) => sp.personal)
          ? s.spaces
          : [
              {
                id: 1,
                name: "Personal",
                kind: "personal",
                personal: true,
                createdAt: new Date().toISOString(),
              },
              ...s.spaces,
            ];
        return {
          spaces: [...base.filter((sp) => sp.id !== created.id), created],
          spacesLoaded: true,
          activeSpaceId: created.id,
        };
      });
      return created;
    },

    updateSpace: async (id, patch) => {
      let updated: SpaceView;
      if (!rt.client || get().connectionMode === "preview") {
        const cur = get().spaces.find((s) => s.id === id);
        if (!cur) throw new Error("Space not found");
        updated = {
          ...cur,
          ...(patch.name != null ? { name: patch.name } : {}),
          ...(patch.slug !== undefined ? { slug: patch.slug || null } : {}),
          ...(patch.description !== undefined ? { description: patch.description || null } : {}),
          ...(patch.accent !== undefined ? { accent: patch.accent || null } : {}),
          ...(patch.defaultModel !== undefined ? { defaultModel: patch.defaultModel || null } : {}),
        };
      } else {
        updated = await rt.client.patchSpace(id, patch);
      }
      set((s) => ({ spaces: s.spaces.map((sp) => (sp.id === id ? updated : sp)) }));
      return updated;
    },

    deleteSpace: async (id) => {
      if (rt.client && get().connectionMode !== "preview") {
        await rt.client.deleteSpace(id);
      }
      set((s) => ({
        spaces: s.spaces.filter((sp) => sp.id !== id),
        activeSpaceId: s.activeSpaceId === id ? 1 : s.activeSpaceId,
      }));
    },

    refreshConnections: async () => {
      if (!rt.client || get().connectionMode === "preview") return get().connectionsCache;
      try {
        const page = await rt.client.listConnections();
        if (!Array.isArray(page?.connections)) return get().connectionsCache;
        set((s) => ({ connectionsCache: page.connections, connectionsVersion: s.connectionsVersion + 1 }));
        return page.connections;
      } catch {
        return get().connectionsCache;
      }
    },

    bumpGoalsVersion: () => set((s) => ({ goalsVersion: s.goalsVersion + 1 })),

    applyOnboardingChanged: (event) => {
      set((s) => ({
        onboardingVersion: s.onboardingVersion + 1,
        lastOnboardingEvent: event,
        onboardingState: s.onboardingState
          ? {
              ...s.onboardingState,
              stage: event.stage,
              doneCount: event.doneCount,
              totalCount: event.totalCount,
              requiredDoneCount: event.requiredDoneCount,
              requiredTotalCount: event.requiredTotalCount,
              nextStepId: event.nextStepId ?? null,
              dismissed: event.dismissed,
              completed: event.completed,
            }
          : null,
      }));
    },
  };
}
