import { persistWorkspaceSnapshot } from "../offlineCache.ts";
import { PREVIEW_REPORT_HTML, PREVIEW_ROOM_TARGET } from "../previewFixtures.ts";
import { applyRoomNotificationPatchLocal, effectiveNotificationMode, normalizeRoomNotificationPrefs } from "../roomNotifications.ts";
import { applyRoomNotificationPrefsToState } from "./helpers.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState } from "./types.ts";

type InspectorsSlice = Pick<
  WorkspaceState,
  | "openReport"
  | "closeReport"
  | "toggleReportExpanded"
  | "setReportWidth"
  | "openTrace"
  | "closeTrace"
  | "loadRuntimeDetails"
  | "setRoomTarget"
  | "loadRoomNotifications"
  | "updateRoomNotifications"
  | "applyRoomNotificationsEvent"
>;

export function createInspectorsSlice(rt: WorkspaceRuntime, set: WorkspaceSet, get: WorkspaceGet): InspectorsSlice {
  return {
    openReport: async (title, url) => {
      rt.reportAbort?.abort();
      const prevPane = get().reportPane;
      const widthPx = prevPane?.widthPx ?? 520;
      const expanded = prevPane?.expanded ?? false;

      if (url.startsWith("preview://")) {
        set({
          reportPane: {
            title,
            url,
            html: PREVIEW_REPORT_HTML,
            loading: false,
            error: null,
            widthPx,
            expanded,
          },
        });
        return;
      }

      const controller = new AbortController();
      rt.reportAbort = controller;
      set({
        reportPane: { title, url, html: null, loading: true, error: null, widthPx, expanded },
      });
      try {
        const html = rt.client
          ? await rt.client.fetchText(url, controller.signal)
          : await (await fetch(url, { signal: controller.signal })).text();
        if (controller.signal.aborted) return;
        set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, html, loading: false, error: null } } : s));
      } catch (err) {
        if (controller.signal.aborted) return;
        set((s) =>
          s.reportPane
            ? {
                reportPane: {
                  ...s.reportPane,
                  loading: false,
                  error: err instanceof Error ? err.message : "Failed to load report",
                },
              }
            : s,
        );
      }
    },

    closeReport: () => {
      rt.reportAbort?.abort();
      rt.reportAbort = null;
      set({ reportPane: null });
    },

    toggleReportExpanded: () => set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, expanded: !s.reportPane.expanded } } : s)),

    setReportWidth: (widthPx) => set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, widthPx } } : s)),

    openTrace: async (messageId) => {
      set({ traceDrawer: { messageId, trace: null, loading: true, error: null } });
      if (!rt.client || get().connectionMode === "preview") {
        set({
          traceDrawer: {
            messageId,
            loading: false,
            error: null,
            trace: {
              message: messageId,
              summary: { steps: 3, files: 2, added: 64, removed: 8, commands: 1 },
              steps: [
                {
                  id: "t1",
                  kind: "tool",
                  label: "Read src/api/client.ts",
                  status: "done",
                  detail: { files: [{ path: "src/api/client.ts", added: 42, removed: 4 }] },
                },
                {
                  id: "t2",
                  kind: "tool",
                  label: "Run pnpm test",
                  status: "done",
                  detail: { command: "pnpm --filter @opensecond/desktop test", exit: 0, output: "All tests passed." },
                },
              ],
            },
          },
        });
        return;
      }
      try {
        const trace = await rt.client.messageTrace(messageId);
        set({ traceDrawer: { messageId, trace, loading: false, error: null } });
      } catch (err) {
        set({
          traceDrawer: {
            messageId,
            trace: null,
            loading: false,
            error: err instanceof Error ? err.message : "Failed to load trace",
          },
        });
      }
    },

    closeTrace: () => set({ traceDrawer: null }),

    loadRuntimeDetails: async (roomId) => {
      if (!rt.client || get().connectionMode === "preview") {
        set({ runtime: { target: PREVIEW_ROOM_TARGET, loading: false, error: null } });
        return;
      }
      set((s) => ({ runtime: { ...s.runtime, loading: true, error: null } }));
      try {
        set({ runtime: { target: await rt.client.getRoomTarget(roomId), loading: false, error: null } });
      } catch (err) {
        set((s) => ({
          runtime: { ...s.runtime, loading: false, error: err instanceof Error ? err.message : "Failed to load runtime config" },
        }));
      }
    },

    setRoomTarget: async (roomId, change) => {
      if (!rt.client || get().connectionMode === "preview") {
        const prevTarget = get().runtime.target ?? PREVIEW_ROOM_TARGET;
        const nextBadge =
          change.target === "auto" || change.target === null
            ? { label: "Server (auto)", online: true, own: false, machine: null, folder: null }
            : change.target
              ? {
                  label: change.target.machine,
                  machine: change.target.machine,
                  folder: change.target.cwd,
                  online: true,
                  own: true,
                }
              : prevTarget.current;
        set((s) => ({
          runtime: {
            ...s.runtime,
            target: { ...prevTarget, target: change.target ?? "auto", current: nextBadge },
          },
          state: s.state ? { ...s.state, roomTarget: nextBadge } : s.state,
        }));
        return;
      }
      const target = await rt.client.setRoomTarget(roomId, change);
      set((s) => ({ runtime: { ...s.runtime, target } }));
      await get().refreshRoomState(roomId);
    },

    loadRoomNotifications: async (roomId) => {
      const cur = get();
      const existing = cur.roomNotificationsByRoom[roomId] ?? cur.state?.rooms?.find((r) => r.id === roomId)?.notifications ?? null;
      if (!rt.client || cur.connectionMode === "preview") {
        const normalized = normalizeRoomNotificationPrefs(existing);
        return {
          room: roomId,
          notifications: normalized,
          effectiveMode: effectiveNotificationMode(normalized),
          updatedAt: null,
        };
      }
      set((s) => ({ roomNotificationsLoading: { ...s.roomNotificationsLoading, [roomId]: true } }));
      try {
        const page = await rt.client.getRoomNotifications(roomId);
        set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
        return page;
      } finally {
        set((s) => ({ roomNotificationsLoading: { ...s.roomNotificationsLoading, [roomId]: false } }));
      }
    },

    updateRoomNotifications: async (roomId, patch) => {
      const cur = get();
      const existing = cur.roomNotificationsByRoom[roomId] ?? cur.state?.rooms?.find((r) => r.id === roomId)?.notifications ?? null;
      if (!rt.client || cur.connectionMode === "preview") {
        const page = applyRoomNotificationPatchLocal(roomId, existing, patch);
        set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
        return page;
      }
      const page = await rt.client.patchRoomNotifications(roomId, patch);
      rt.client.resetStateCache();
      set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
      const next = get();
      if (next.primaryUrl && next.state) {
        persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
      }
      return page;
    },

    applyRoomNotificationsEvent: (event) => {
      set((s) => applyRoomNotificationPrefsToState(s, event.room, event.notifications));
      const next = get();
      if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
        persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
      }
    },
  };
}
