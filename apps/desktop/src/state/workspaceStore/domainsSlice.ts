import { ApiError } from "@/api/client.ts";
import type { SpaceView } from "@/api/types.ts";
import { MAX_PLUGIN_EVENTS } from "./helpers.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

type DomainsSlice = Pick<
  WorkspaceState,
  | "refreshPlugins"
  | "setBuiltinPluginEnabled"
  | "applyPluginEvent"
  | "notifyRoom"
  | "setOnboardingState"
  | "setSpaces"
  | "setActiveSpaceId"
  | "refreshSpaces"
  | "createSpace"
  | "updateSpace"
  | "deleteSpace"
  | "refreshConnections"
  | "applyOnboardingChanged"
>;

export function createDomainsSlice(
  rt: WorkspaceRuntime,
  set: WorkspaceSet,
  get: WorkspaceGet,
  sync: WorkspaceSyncController,
): DomainsSlice {
  return {
    refreshPlugins: async () => {
      if (!rt.client || get().connectionMode === "preview") return;
      const page = await rt.client.getPlugins();
      set({ plugins: page.plugins, pluginsLoaded: true });
    },

    setBuiltinPluginEnabled: async (id, enabled) => {
      if (!rt.client || get().connectionMode === "preview") {
        let updated = null;
        set((s) => {
          const next = s.plugins.map((plugin) => {
            if (plugin.id !== id) return plugin;
            const changed = {
              ...plugin,
              enabled,
              health: {
                ...plugin.health,
                status: enabled ? ("healthy" as const) : ("disabled" as const),
              },
            };
            updated = changed;
            return changed;
          });
          return { plugins: next, pluginsLoaded: true };
        });
        return updated;
      }
      const res = await rt.client.setBuiltinPluginEnabled(id, { enabled });
      set({ plugins: res.plugins, pluginsLoaded: true });
      const activeClient = rt.client;
      if (activeClient) {
        activeClient
          .getState()
          .then((fresh) => {
            if (!fresh.notModified) sync.applyServerState(fresh.state);
          })
          .catch(() => undefined);
      }
      return res.plugin;
    },

    applyPluginEvent: (event) => {
      set((s) => {
        const next = [...s.pluginEvents, event];
        return {
          pluginEvents: next.length > MAX_PLUGIN_EVENTS ? next.slice(next.length - MAX_PLUGIN_EVENTS) : next,
        };
      });
      if (event.topic === "plugins.changed" && rt.client && get().connectionMode !== "preview") {
        get()
          .refreshPlugins()
          .catch(() => undefined);
        rt.client
          .getState()
          .then((fresh) => {
            if (!fresh.notModified) sync.applyServerState(fresh.state);
          })
          .catch(() => undefined);
      }
    },

    notifyRoom: (opts) => {
      sync.notifyRoomOs(opts);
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
