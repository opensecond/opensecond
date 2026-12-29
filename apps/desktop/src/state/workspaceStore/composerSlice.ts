import { normalizeDraftServerKey, type DraftsStore } from "@opensecond/client-sync/draftsStore";
import type { ChatMsg } from "@/api/types.ts";
import { HISTORY_PAGE_SIZE } from "@/api/wire.ts";
import { appendReplyTarget, removeReplyTargetAt, setReplyCommentAt } from "@/features/chat/quoteTargets.ts";
import { decodeHeicBytesToBlobUrl, isHeicFile } from "@/features/fileViewer/heicClient.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { sanitizeMessagesForCache } from "../offlineCache.ts";
import {
  createLocalImagePreviewUrl,
  mergeMessagesById,
  readBlobArrayBuffer,
  resolveAttachmentMimeType,
  revokeAttachmentList,
  revokePreviewUrl,
} from "./helpers.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState } from "./types.ts";

type ComposerSlice = Pick<
  WorkspaceState,
  | "loadEarlier"
  | "jumpToMessage"
  | "clearJumpRequest"
  | "setDraft"
  | "addReplyTarget"
  | "removeReplyTarget"
  | "setReplyComment"
  | "clearReplyTargets"
  | "addAttachment"
  | "updateAttachment"
  | "removeAttachment"
  | "uploadAndAttach"
  | "transcribeAudio"
  | "appendRoomMessages"
>;

/** Projects the active server's drafts from the shared `DraftsStore` into Desktop's `Record<number, string>` map. */
export function projectServerDrafts(draftsCore: DraftsStore, serverKey: string | null): Record<number, string> {
  const scope = normalizeDraftServerKey(serverKey);
  const entries = draftsCore.getState().byServer[scope];
  if (!entries) return {};
  const projected: Record<number, string> = {};
  for (const [rawRoomId, draft] of Object.entries(entries)) {
    projected[Number(rawRoomId)] = draft.text;
  }
  return projected;
}

export function createComposerSlice(rt: WorkspaceRuntime, set: WorkspaceSet, get: WorkspaceGet): ComposerSlice {
  return {
    loadEarlier: async (roomId) => {
      if (get().loadingEarlier[roomId]) return;
      const current = get().roomMessages[roomId] ?? [];
      const oldestId = current[0]?.id ?? 0;

      if (!rt.client || get().connectionMode === "preview") {
        if (!get().roomHasEarlier[roomId]) return;
        set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: true } }));
        rt.previewHistoryPage += 1;
        const olderId = Math.max(1, (oldestId || 100) - 20);
        const older: ChatMsg[] = [
          {
            id: olderId,
            mine: true,
            time: "09:10",
            at: "2026-12-03T06:10:00Z",
            text: `Loaded earlier preview page #${rt.previewHistoryPage}: initial architecture notes pinned here.`,
          },
          {
            id: olderId + 1,
            mine: false,
            time: "09:12",
            at: "2026-12-03T06:12:00Z",
            text: "Design tokens and accessibility contrast checks recorded before Phase 2.",
          },
        ];
        set((s) => ({
          roomMessages: { ...s.roomMessages, [roomId]: mergeMessagesById(older, s.roomMessages[roomId] ?? []) },
          roomHasEarlier: { ...s.roomHasEarlier, [roomId]: rt.previewHistoryPage < 2 },
          loadingEarlier: { ...s.loadingEarlier, [roomId]: false },
        }));
        return;
      }

      if (oldestId <= 0) return;
      set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: true } }));
      try {
        const page = await rt.client.history(roomId, { before: oldestId });
        const hasEarlier = page.chat.length >= HISTORY_PAGE_SIZE;
        set((s) => ({
          roomMessages: { ...s.roomMessages, [roomId]: mergeMessagesById(page.chat, s.roomMessages[roomId] ?? []) },
          roomHasEarlier: { ...s.roomHasEarlier, [roomId]: hasEarlier },
          loadingEarlier: { ...s.loadingEarlier, [roomId]: false },
        }));
        const primaryUrl = get().primaryUrl;
        if (primaryUrl && Array.isArray(page?.chat) && page.chat.length > 0) {
          getDesktopBridge()
            .mirror?.upsertRoomMessages?.(primaryUrl, roomId, sanitizeMessagesForCache(page.chat), { hasEarlier })
            .catch(() => undefined);
        }
      } catch {
        set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: false } }));
      }
    },

    jumpToMessage: async (roomId, messageId) => {
      if (get().activeRoom !== roomId || get().route.kind !== "room") {
        get().selectRoom(roomId);
      }
      let safety = 0;
      while (!(get().roomMessages[roomId] ?? []).some((m) => m.id === messageId) && get().roomHasEarlier[roomId] && safety < 10) {
        await get().loadEarlier(roomId);
        safety += 1;
      }
      const found = (get().roomMessages[roomId] ?? []).some((m) => m.id === messageId);
      if (!found) return false;
      const seq = (get().jumpRequest?.seq ?? 0) + 1;
      set({ jumpRequest: { room: roomId, messageId, seq } });
      return true;
    },

    clearJumpRequest: () => set({ jumpRequest: null }),

    setDraft: (roomId, text) =>
      set((s) => {
        const serverKey = s.connectionMode === "preview" ? null : s.primaryUrl;
        rt.draftsCore.getState().setDraftText(serverKey, roomId, text);
        return {
          drafts: { ...s.drafts, [roomId]: text },
        };
      }),

    addReplyTarget: (roomId, target) =>
      set((s) => ({
        replyTargets: {
          ...s.replyTargets,
          [roomId]: appendReplyTarget(s.replyTargets[roomId] ?? [], target),
        },
      })),

    removeReplyTarget: (roomId, index) =>
      set((s) => ({
        replyTargets: {
          ...s.replyTargets,
          [roomId]: removeReplyTargetAt(s.replyTargets[roomId] ?? [], index),
        },
      })),

    setReplyComment: (roomId, index, comment) =>
      set((s) => ({
        replyTargets: {
          ...s.replyTargets,
          [roomId]: setReplyCommentAt(s.replyTargets[roomId] ?? [], index, comment),
        },
      })),

    clearReplyTargets: (roomId) =>
      set((s) => ({
        replyTargets: { ...s.replyTargets, [roomId]: [] },
      })),

    addAttachment: (roomId, attachment) =>
      set((s) => ({
        attachments: {
          ...s.attachments,
          [roomId]: [...(s.attachments[roomId] ?? []), attachment],
        },
      })),

    updateAttachment: (roomId, id, patch) => {
      if ("previewUrl" in patch) {
        const existing = (get().attachments[roomId] ?? []).find((a) => a.id === id);
        if (existing?.previewUrl && existing.previewUrl !== patch.previewUrl) {
          revokePreviewUrl(existing.previewUrl);
        }
      }
      set((s) => ({
        attachments: {
          ...s.attachments,
          [roomId]: (s.attachments[roomId] ?? []).map((a) => (a.id === id ? { ...a, ...patch } : a)),
        },
      }));
    },

    removeAttachment: (roomId, id) => {
      const removed = (get().attachments[roomId] ?? []).filter((a) => a.id === id);
      revokeAttachmentList(removed);
      set((s) => ({
        attachments: {
          ...s.attachments,
          [roomId]: (s.attachments[roomId] ?? []).filter((a) => a.id !== id),
        },
      }));
    },

    uploadAndAttach: async (roomId, data, name, kind, contentType) => {
      const localId = `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      const mimeType = resolveAttachmentMimeType(data, name, contentType);
      const isHeic = kind === "image" && isHeicFile(name, mimeType);
      const previewUrl = kind === "image" && !isHeic ? createLocalImagePreviewUrl(data, mimeType) : null;

      get().addAttachment(roomId, {
        id: localId,
        name,
        kind,
        mimeType,
        previewUrl,
        uploading: true,
        progress: 0.25,
      });

      const decodeHeicPreview = async () => {
        if (!isHeic) return;
        try {
          const rawBytes = data instanceof Blob ? await readBlobArrayBuffer(data) : data;
          const decoded = await decodeHeicBytesToBlobUrl(`composer:${localId}`, rawBytes);
          if (!decoded.ok) return;
          const stillAttached = (get().attachments[roomId] ?? []).some((a) => a.id === localId);
          if (stillAttached) {
            get().updateAttachment(roomId, localId, { previewUrl: decoded.url });
          } else {
            revokePreviewUrl(decoded.url);
          }
        } catch {
          // Fall back to standard file chip if HEIC decoding fails.
        }
      };

      const activeClient = rt.client;
      if (!activeClient || get().connectionMode === "preview") {
        await decodeHeicPreview();
        get().updateAttachment(roomId, localId, {
          uploading: false,
          progress: 1,
          uploaded: { name, kind, url: `/uploads/${encodeURIComponent(name)}`, path: `uploads/${name}` },
        });
        return;
      }

      const uploadTask = async () => {
        try {
          const uploaded = await activeClient.uploadFile(data, name, mimeType ?? contentType);
          get().updateAttachment(roomId, localId, { uploading: false, progress: 1, uploaded });
        } catch (err) {
          get().updateAttachment(roomId, localId, {
            uploading: false,
            error: err instanceof Error ? err.message : "Upload failed",
          });
        }
      };

      await Promise.all([decodeHeicPreview(), uploadTask()]);
    },

    transcribeAudio: async (data, name, words = []) => {
      if (!rt.client || get().connectionMode === "preview") {
        return "Captured voice dictation note.";
      }
      return rt.client.transcribeAudio(data, name, words);
    },

    appendRoomMessages: (roomId, messages) => {
      if (messages.length === 0) return;
      set((s) => {
        const merged = mergeMessagesById(s.roomMessages[roomId] ?? [], messages);
        return {
          roomMessages: { ...s.roomMessages, [roomId]: merged },
          state: s.state && s.state.room === roomId ? { ...s.state, chat: mergeMessagesById(s.state.chat, messages) } : s.state,
        };
      });
    },
  };
}
