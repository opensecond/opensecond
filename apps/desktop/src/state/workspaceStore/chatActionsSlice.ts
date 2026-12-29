import { isLoopbackUrl } from "@opensecond/connect/reachability";
import { ApiError } from "@/api/client.ts";
import { isTransportFailure } from "@/api/failover.ts";
import type { BusySendMode, ChatMsg, PinnedMessage, QueuedMessage, TalkRequest } from "@/api/types.ts";
import { prepareMentionTextForSend, type MentionTagEntry } from "@/features/chat/mentionTags.ts";
import {
  clearDesktopOpsOutbox,
  removeOpsOutboxEntry,
  writeOpsOutboxChange,
  type DesktopOpsOutboxEntry,
  type DesktopOpsReportPayload,
} from "@/features/chat/opsOutbox.ts";
import { hasQuoteComment, queuedPreviewOf, replyTargetsToChatQuotes, replyTargetsToQuoteInputs } from "@/features/chat/quoteTargets.ts";
import { roomRoster, rosterName, spaceAgents } from "@/features/shell/channels.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { getDesktopBridge, isElectronMirrorBridge } from "@/platform/bridge.ts";
import { desktopPerf } from "../clientPerf.ts";
import { persistWorkspaceSnapshot } from "../offlineCache.ts";
import { PREVIEW_LIVE_TURN } from "../previewFixtures.ts";
import { mergeMessagesById, revokeAttachmentList, syncMessagePinFlags } from "./helpers.ts";
import type { FailedOutgoing, WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

function isRetryableSendFailure(err: unknown, offlineNow: boolean): boolean {
  if (offlineNow) return true;
  if (err instanceof ApiError && err.status >= 400 && err.status < 500 && err.status !== 408) return false;
  return isTransportFailure(err);
}

function outboxKeyForFailed(item: FailedOutgoing): string {
  return item.clientId ?? item.localId;
}

function persistFailedOutgoing(primaryUrl: string | null, roomId: number, item: FailedOutgoing): void {
  if (!primaryUrl) return;
  const mirror = getDesktopBridge().mirror;
  const clientId = outboxKeyForFailed(item);
  const status = item.retryable ? "pending" : "failed";
  if (mirror?.enqueueOutbox) {
    mirror
      .enqueueOutbox({
        serverUrl: primaryUrl,
        clientId,
        kind: "send_message",
        roomId,
        payload: item,
        status,
        lastError: item.error,
      })
      .catch(() => undefined);
    return;
  }
  if (mirror?.markOutboxRetry) {
    mirror
      .markOutboxRetry({
        serverUrl: primaryUrl,
        clientId,
        lastError: item.error,
        status,
      })
      .catch(() => undefined);
  }
}

function removeFailedOutgoing(primaryUrl: string | null, item: FailedOutgoing): void {
  if (!primaryUrl) return;
  const removeOutbox = getDesktopBridge().mirror?.removeOutbox;
  if (!removeOutbox) return;
  removeOutbox(primaryUrl, outboxKeyForFailed(item)).catch(() => undefined);
}

type ChatActionsSlice = Pick<
  WorkspaceState,
  | "sendMessage"
  | "sendPrompt"
  | "dropQuickReplies"
  | "retryFailedSend"
  | "dismissFailedSend"
  | "enqueueOpsReport"
  | "updateAndResendOpsReport"
  | "drainOpsOutbox"
  | "retryOpsReport"
  | "discardOpsReport"
  | "clearOpsOutbox"
  | "interruptTurn"
  | "pinMessage"
  | "unpinMessage"
  | "setBusySendMode"
  | "setShowContextIndicator"
  | "applyRoomContextEvent"
  | "cancelQueued"
  | "editQueued"
  | "runQueuedNow"
>;

export function createChatActionsSlice(
  rt: WorkspaceRuntime,
  set: WorkspaceSet,
  get: WorkspaceGet,
  sync: WorkspaceSyncController,
): ChatActionsSlice {
  return {
    sendMessage: async (roomId, overrideMode) => {
      const s = get();
      const mainRoom = listSidebarRooms(s.state?.rooms ?? [], s.state?.agents).mainRoom?.id ?? 1;
      const agents = spaceAgents(s.state, mainRoom);
      const room = s.state?.rooms?.find((r) => r.id === roomId);
      const roster = roomRoster(room);
      const entries: MentionTagEntry[] = [
        ...roster.map((r) => ({ id: r.agent, name: rosterName(r, agents) })),
        ...agents.map((a) => ({ id: a.id, name: a.name })),
        ...(room?.externalConnections ?? []).map((p) => ({
          id: p.address,
          name: p.name?.trim() || p.address.split("@")[0] || p.address,
        })),
      ];
      const text = prepareMentionTextForSend(s.drafts[roomId] ?? "", entries);
      const roomAttachments = s.attachments[roomId] ?? [];
      const readyFiles = roomAttachments.filter((a) => a.uploaded).map((a) => a.uploaded!);
      const targets = s.replyTargets[roomId] ?? [];
      if (!text && readyFiles.length === 0 && !hasQuoteComment(targets)) return false;
      if (s.sendingRooms[roomId]) return false;

      const wireQuotes = replyTargetsToQuoteInputs(targets);
      const firstQuote = wireQuotes[0];
      const isWorkingNow = Boolean(rt.liveStore.getState().byRoom[roomId] || (s.state?.room === roomId && s.state.busy));
      const mode: BusySendMode | undefined = overrideMode ?? (isWorkingNow ? s.busySendMode : undefined);

      const req: TalkRequest = {
        room: roomId,
        text,
        files: readyFiles,
        ...(firstQuote ? { replyTo: firstQuote.messageId } : {}),
        ...(firstQuote?.excerpt ? { replyQuote: firstQuote.excerpt } : {}),
        ...(wireQuotes.length > 0 ? { quotes: wireQuotes } : {}),
        ...(mode ? { mode } : {}),
      };

      set((cur) => {
        const serverKey = cur.connectionMode === "preview" ? null : cur.primaryUrl;
        rt.draftsCore.getState().clearDraft(serverKey, roomId);
        return {
          sendingRooms: { ...cur.sendingRooms, [roomId]: true },
          drafts: { ...cur.drafts, [roomId]: "" },
          replyTargets: { ...cur.replyTargets, [roomId]: [] },
          attachments: { ...cur.attachments, [roomId]: [] },
        };
      });
      revokeAttachmentList(roomAttachments);

      if (!rt.client || s.connectionMode === "preview") {
        const newId = Date.now();
        const chatQuotes = replyTargetsToChatQuotes(targets);
        const newMsg: ChatMsg = {
          id: newId,
          mine: true,
          time: "Now",
          at: new Date().toISOString(),
          text,
          files: readyFiles.length > 0 ? readyFiles : undefined,
          reply: chatQuotes[0],
          quotes: chatQuotes.length > 0 ? chatQuotes : undefined,
        };
        set((cur) => {
          const existing = cur.roomMessages[roomId] ?? [];
          const queueBehind = isWorkingNow && (mode ?? "queue") === "queue";
          // Queued, it waits in the tray only: it joins the chat when its turn starts.
          const nextMsgs = queueBehind ? existing : mergeMessagesById(existing, [newMsg]);
          const queuedText = queuedPreviewOf(text, chatQuotes, readyFiles);
          const nextQueued = queueBehind
            ? [...(cur.queuedByRoom[roomId] ?? []), { id: newId, text: queuedText, fullText: text, at: new Date().toISOString() }]
            : [];
          if (isWorkingNow && mode === "interrupt") {
            rt.liveStore.getState().set(roomId, null);
          }
          return {
            sendingRooms: { ...cur.sendingRooms, [roomId]: false },
            roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
            queuedByRoom: { ...cur.queuedByRoom, [roomId]: nextQueued },
            state: cur.state ? { ...cur.state, chat: nextMsgs, queued: nextQueued, busy: queueBehind } : cur.state,
          };
        });
        return true;
      }

      const myConnectGen = rt.connectGeneration;
      const sendStartedAt = Date.now();
      const queueBehind = isWorkingNow && (mode ?? "queue") === "queue";
      const optimisticId = rt.nextOptimisticId;
      rt.nextOptimisticId -= 1;
      const clientId = `desktop-${sendStartedAt.toString(36)}-${Math.abs(optimisticId).toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
      const baseMaxRealId = (s.roomMessages[roomId] ?? []).reduce((max, m) => (m.id > max ? m.id : max), 0);
      rt.optimisticMeta.set(optimisticId, {
        clientId,
        roomId,
        text,
        fileCount: readyFiles.length,
        baseMaxRealId,
        queued: queueBehind,
      });

      const chatQuotes = replyTargetsToChatQuotes(targets);
      const sentAtIso = new Date(sendStartedAt).toISOString();
      const reqWithClientId: TalkRequest = { ...req, clientId };

      if (queueBehind) {
        const queuedText = queuedPreviewOf(text, chatQuotes, readyFiles);
        const optimisticQueued = { id: optimisticId, text: queuedText, fullText: text, at: sentAtIso };
        set((cur) => {
          const nextQueued = [...(cur.queuedByRoom[roomId] ?? []), optimisticQueued];
          return {
            queuedByRoom: { ...cur.queuedByRoom, [roomId]: nextQueued },
            state: cur.state && cur.state.room === roomId ? { ...cur.state, queued: nextQueued } : cur.state,
          };
        });
      } else {
        const optimisticMsg: ChatMsg = {
          id: optimisticId,
          mine: true,
          time: "Now",
          at: sentAtIso,
          text,
          files: readyFiles.length > 0 ? readyFiles : undefined,
          reply: chatQuotes[0],
          quotes: chatQuotes.length > 0 ? chatQuotes : undefined,
        };
        set((cur) => {
          const nextMsgs = mergeMessagesById(cur.roomMessages[roomId] ?? [], [optimisticMsg]);
          return {
            roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
            state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: nextMsgs } : cur.state,
          };
        });
      }

      desktopPerf.recordSpan("send_optimistic", Date.now() - sendStartedAt, { roomId, queued: queueBehind });
      const endSendAck = desktopPerf.startSpan("send_ack", { roomId, queued: queueBehind });

      try {
        // One way in for every room, Task Scopes included: the server answers a Task's own chat like any Channel's
        // (and an older server still hands a thread's message to its run).
        const reply = await rt.client.postTalk(reqWithClientId);
        endSendAck({ ok: true, ...(reply?.id != null ? { messageId: reply.id } : {}) });

        if (!queueBehind && typeof reply?.id === "number" && reply.id > 0) {
          const serverId = reply.id;
          rt.optimisticMeta.delete(optimisticId);
          set((cur) => {
            const promote = (msgs: readonly ChatMsg[]): ChatMsg[] => {
              const hasReal = msgs.some((m) => m.id === serverId);
              const updated = hasReal
                ? msgs.filter((m) => m.id !== optimisticId)
                : msgs.map((m) => (m.id === optimisticId ? { ...m, id: serverId } : m));
              return mergeMessagesById([], updated);
            };
            const nextMsgs = promote(cur.roomMessages[roomId] ?? []);
            return {
              roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
              state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: promote(cur.state.chat) } : cur.state,
            };
          });
        } else if (queueBehind && typeof reply?.queued === "number" && reply.queued > 0) {
          const serverQueuedId = reply.queued;
          rt.optimisticMeta.delete(optimisticId);
          set((cur) => {
            const promoteQueued = (list: readonly QueuedMessage[]): QueuedMessage[] => {
              const hasReal = list.some((q) => q.id === serverQueuedId);
              return hasReal
                ? list.filter((q) => q.id !== optimisticId)
                : list.map((q) => (q.id === optimisticId ? { ...q, id: serverQueuedId } : q));
            };
            const nextQueued = promoteQueued(cur.queuedByRoom[roomId] ?? []);
            return {
              queuedByRoom: { ...cur.queuedByRoom, [roomId]: nextQueued },
              state: cur.state && cur.state.room === roomId ? { ...cur.state, queued: nextQueued } : cur.state,
            };
          });
        }

        set((cur) => ({ sendingRooms: { ...cur.sendingRooms, [roomId]: false } }));
        await get().refreshRoomState(roomId);
        return true;
      } catch (err) {
        endSendAck({ ok: false });
        rt.optimisticMeta.delete(optimisticId);
        const offlineNow =
          get().connectionMode === "no_internet" ||
          (!isLoopbackUrl(get().activeUrl) && typeof navigator !== "undefined" && navigator.onLine === false);
        const retryable = isRetryableSendFailure(err, offlineNow);
        const errMsg = offlineNow ? "Waiting for internet…" : err instanceof Error ? err.message : "Failed to send message";
        const failedItem: FailedOutgoing = {
          localId: `fail-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
          clientId,
          retryable,
          room: roomId,
          text,
          files: readyFiles,
          replyTo: firstQuote?.messageId,
          replyQuote: firstQuote?.excerpt ?? undefined,
          quotes: wireQuotes.length > 0 ? wireQuotes : undefined,
          replyTargets: targets.length > 0 ? [...targets] : undefined,
          mode,
          error: errMsg,
          at: new Date().toISOString(),
        };
        set((cur) => {
          if (queueBehind) {
            const nextQueued = (cur.queuedByRoom[roomId] ?? []).filter((q) => q.id !== optimisticId);
            return {
              sendingRooms: { ...cur.sendingRooms, [roomId]: false },
              queuedByRoom: { ...cur.queuedByRoom, [roomId]: nextQueued },
              state: cur.state && cur.state.room === roomId ? { ...cur.state, queued: nextQueued } : cur.state,
              failedSends: { ...cur.failedSends, [roomId]: [...(cur.failedSends[roomId] ?? []), failedItem] },
            };
          }
          const nextMsgs = (cur.roomMessages[roomId] ?? []).filter((m) => m.id !== optimisticId);
          return {
            sendingRooms: { ...cur.sendingRooms, [roomId]: false },
            roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
            state:
              cur.state && cur.state.room === roomId
                ? { ...cur.state, chat: cur.state.chat.filter((m) => m.id !== optimisticId) }
                : cur.state,
            failedSends: { ...cur.failedSends, [roomId]: [...(cur.failedSends[roomId] ?? []), failedItem] },
          };
        });
        if (myConnectGen === rt.connectGeneration) {
          persistFailedOutgoing(get().primaryUrl, roomId, failedItem);
        }
        return false;
      }
    },

    sendPrompt: async (roomId, rawText) => {
      const text = rawText.trim();
      if (!text) return false;
      const s = get();
      if (!rt.client || s.connectionMode === "preview") {
        const newId = Date.now();
        const newMsg: ChatMsg = {
          id: newId,
          mine: true,
          time: "Now",
          at: new Date().toISOString(),
          text,
        };
        set((cur) => {
          const existing = cur.roomMessages[roomId] ?? [];
          const nextMsgs = mergeMessagesById(existing, [newMsg]);
          return {
            roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
            state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: nextMsgs } : cur.state,
          };
        });
        return true;
      }
      const mode = rt.liveStore.getState().byRoom[roomId] || (s.state?.room === roomId && s.state.busy) ? s.busySendMode : undefined;
      if (s.state?.thread?.room === roomId && mode !== "interrupt") {
        await rt.client.steerThread(roomId, { text, files: [] });
      } else {
        await rt.client.postTalk({ room: roomId, text, files: [], ...(mode ? { mode } : {}) });
      }
      await get().refreshRoomState(roomId);
      return true;
    },

    dropQuickReplies: (roomId, messageId) =>
      set((cur) => {
        const drop = (msgs: ChatMsg[]) => msgs.map((m) => (m.id === messageId ? { ...m, suggestedReplies: undefined } : m));
        return {
          roomMessages: { ...cur.roomMessages, [roomId]: drop(cur.roomMessages[roomId] ?? []) },
          state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: drop(cur.state.chat) } : cur.state,
        };
      }),

    retryFailedSend: async (roomId, localId) => {
      const curState = get();
      const failed = (curState.failedSends[roomId] ?? []).find((f) => f.localId === localId);
      if (!failed) return false;
      if (!rt.client) {
        get().dismissFailedSend(roomId, localId);
        get().setDraft(roomId, failed.text);
        if (failed.replyTargets && failed.replyTargets.length > 0) {
          for (const target of failed.replyTargets) {
            get().addReplyTarget(roomId, target);
          }
        }
        return get().sendMessage(roomId, failed.mode);
      }
      const myConnectGen = rt.connectGeneration;
      const serverUrl = curState.primaryUrl;
      set((s) => ({
        failedSends: {
          ...s.failedSends,
          [roomId]: (s.failedSends[roomId] ?? []).filter((f) => f.localId !== localId),
        },
      }));
      try {
        const legacyQuote = failed.replyQuote ?? failed.quotes?.[0]?.excerpt;
        const legacyReplyTo = failed.replyTo ?? failed.quotes?.[0]?.messageId;
        if (get().state?.thread?.room === roomId && failed.mode !== "interrupt") {
          await rt.client.steerThread(roomId, {
            text: failed.text,
            files: failed.files,
            ...(legacyReplyTo !== undefined ? { replyTo: legacyReplyTo } : {}),
            ...(legacyQuote !== undefined ? { replyQuote: legacyQuote } : {}),
            ...(failed.quotes && failed.quotes.length > 0 ? { quotes: failed.quotes } : {}),
          });
        } else {
          await rt.client.postTalk({
            room: roomId,
            text: failed.text,
            files: failed.files,
            ...(failed.clientId ? { clientId: failed.clientId } : {}),
            ...(legacyReplyTo !== undefined ? { replyTo: legacyReplyTo } : {}),
            ...(legacyQuote !== undefined ? { replyQuote: legacyQuote } : {}),
            ...(failed.quotes && failed.quotes.length > 0 ? { quotes: failed.quotes } : {}),
            ...(failed.mode !== undefined ? { mode: failed.mode } : {}),
          });
        }
        if (myConnectGen === rt.connectGeneration) {
          removeFailedOutgoing(serverUrl, failed);
        }
        await get().refreshRoomState(roomId);
        return true;
      } catch (err) {
        if (myConnectGen !== rt.connectGeneration) return false;
        const offlineNow =
          get().connectionMode === "no_internet" ||
          (!isLoopbackUrl(get().activeUrl) && typeof navigator !== "undefined" && navigator.onLine === false);
        const retryable = isRetryableSendFailure(err, offlineNow);
        const errMsg = err instanceof Error ? err.message : "Retry failed";
        const updatedFailed: FailedOutgoing = { ...failed, error: errMsg, retryable };
        set((cur) => ({
          failedSends: {
            ...cur.failedSends,
            [roomId]: [...(cur.failedSends[roomId] ?? []), updatedFailed],
          },
        }));
        persistFailedOutgoing(serverUrl, roomId, updatedFailed);
        return false;
      }
    },

    dismissFailedSend: (roomId, localId) => {
      let removed: FailedOutgoing | undefined;
      let primaryUrl: string | null = null;
      set((s) => {
        primaryUrl = s.primaryUrl;
        const list = s.failedSends[roomId] ?? [];
        removed = list.find((f) => f.localId === localId);
        return {
          failedSends: {
            ...s.failedSends,
            [roomId]: list.filter((f) => f.localId !== localId),
          },
        };
      });
      if (removed) {
        removeFailedOutgoing(primaryUrl, removed);
      }
    },

    interruptTurn: async (roomId) => {
      if (!rt.client || get().connectionMode === "preview") {
        rt.liveStore.getState().set(roomId, null);
        set((s) => ({
          liveTurn: null,
          state: s.state ? { ...s.state, busy: false, live: null } : s.state,
        }));
        return;
      }
      const reply = await rt.client.applySettings({ room: roomId, interrupt: true });
      sync.applyServerState(reply);
    },

    pinMessage: async (roomId, messageId) => {
      const s = get();
      const prevPinned = s.pinnedByRoom[roomId] ?? [];
      const prevMsgs = s.roomMessages[roomId] ?? [];
      const msg = prevMsgs.find((m) => m.id === messageId);
      if (!msg || msg.event) return;

      const optimisticEntry: PinnedMessage = {
        id: msg.id,
        mine: msg.mine,
        at: msg.at ?? new Date().toISOString(),
        pinnedAt: new Date().toISOString(),
        text: msg.text.replace(/\s+/g, " ").trim().slice(0, 160),
        file: msg.files?.[0] ?? null,
      };
      const nextPinned = [optimisticEntry, ...prevPinned.filter((p) => p.id !== messageId)];
      set((cur) => ({
        pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: nextPinned },
        roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], nextPinned) },
      }));

      if (!rt.client || s.connectionMode === "preview") return;
      try {
        const res = await rt.client.pinMessage(messageId);
        const pinned = res.pinned ?? [];
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [res.room]: pinned },
          roomMessages: {
            ...cur.roomMessages,
            [res.room]: syncMessagePinFlags(cur.roomMessages[res.room] ?? [], pinned),
          },
        }));
      } catch (err) {
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: prevPinned },
          roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], prevPinned) },
        }));
        throw err;
      }
    },

    unpinMessage: async (roomId, messageId) => {
      const s = get();
      const prevPinned = s.pinnedByRoom[roomId] ?? [];
      const nextPinned = prevPinned.filter((p) => p.id !== messageId);
      set((cur) => ({
        pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: nextPinned },
        roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], nextPinned) },
      }));

      if (!rt.client || s.connectionMode === "preview") return;
      try {
        const res = await rt.client.unpinMessage(messageId);
        const pinned = res.pinned ?? [];
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [res.room]: pinned },
          roomMessages: {
            ...cur.roomMessages,
            [res.room]: syncMessagePinFlags(cur.roomMessages[res.room] ?? [], pinned),
          },
        }));
      } catch (err) {
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: prevPinned },
          roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], prevPinned) },
        }));
        throw err;
      }
    },

    setBusySendMode: async (mode) => {
      const prev = get().busySendMode;
      set({ busySendMode: mode });
      if (!rt.client || get().connectionMode === "preview") {
        set((s) => ({ state: s.state ? { ...s.state, busySendMode: mode } : s.state }));
        return;
      }
      try {
        const reply = await rt.client.applySettings({ room: get().activeRoom, busySendMode: mode });
        sync.applyServerState(reply);
      } catch (err) {
        set({ busySendMode: prev });
        throw err;
      }
    },

    setShowContextIndicator: async (show) => {
      const prev = get().showContextIndicator;
      set((s) => ({
        showContextIndicator: show,
        state: s.state ? { ...s.state, showContextIndicator: show } : s.state,
      }));
      if (!rt.client || get().connectionMode === "preview") return;
      try {
        const reply = await rt.client.applySettings({ room: get().activeRoom, showContextIndicator: show });
        sync.applyServerState(reply);
      } catch (err) {
        set((s) => ({
          showContextIndicator: prev,
          state: s.state ? { ...s.state, showContextIndicator: prev } : s.state,
        }));
        throw err;
      }
    },

    applyRoomContextEvent: (event) => {
      const nextContext = event.context ?? null;
      set((s) => ({
        roomContextByRoom: { ...s.roomContextByRoom, [event.room]: nextContext },
        state: s.state && s.state.room === event.room ? { ...s.state, roomContext: nextContext } : s.state,
      }));
      const next = get();
      if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
        persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
      }
    },

    cancelQueued: async (roomId, messageId) => {
      const prevQueued = get().queuedByRoom[roomId] ?? [];
      const nextQueued = prevQueued.filter((q) => q.id !== messageId);
      set((s) => ({
        queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued },
      }));
      if (!rt.client || get().connectionMode === "preview") return;
      try {
        const reply = await rt.client.applySettings({ queueCancel: { room: roomId, message: messageId } });
        sync.applyServerState(reply);
      } catch (err) {
        set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
        throw err;
      }
    },

    editQueued: async (roomId, messageId, text) => {
      const prevQueued = get().queuedByRoom[roomId] ?? [];
      const nextQueued = prevQueued.map((q) =>
        q.id === messageId ? { ...q, text: queuedPreviewOf(text, [], []) || q.text, fullText: text } : q,
      );
      set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued } }));
      if (!rt.client || get().connectionMode === "preview") return;
      try {
        const reply = await rt.client.applySettings({ queueEdit: { room: roomId, message: messageId, text } });
        sync.applyServerState(reply);
      } catch (err) {
        set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
        throw err;
      }
    },

    runQueuedNow: async (roomId, messageId) => {
      const prevQueued = get().queuedByRoom[roomId] ?? [];
      const item = prevQueued.find((q) => q.id === messageId);
      const nextQueued = prevQueued.filter((q) => q.id !== messageId);
      set((s) => ({
        queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued },
      }));
      if (!rt.client || get().connectionMode === "preview") {
        if (item) {
          rt.liveStore.getState().set(roomId, {
            ...PREVIEW_LIVE_TURN,
            turn: (PREVIEW_LIVE_TURN.turn ?? 14) + 1,
            doing: `Running "${item.text.slice(0, 48)}" now`,
            text: `Switched immediately to your queued request: **${item.text}**`,
          });
        }
        return;
      }
      try {
        const reply = await rt.client.applySettings({ queueRunNow: { room: roomId, message: messageId } });
        sync.applyServerState(reply);
      } catch (err) {
        set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
        throw err;
      }
    },

    enqueueOpsReport: (payload) => {
      const entry: DesktopOpsOutboxEntry = { clientId: payload.clientReportId, status: "pending", lastError: null, payload };
      const next: Record<number, DesktopOpsOutboxEntry> = { ...get().opsOutboxByMessage, [payload.messageId]: entry };
      writeOpsOutboxChange(get().primaryUrl, next, { kind: "put", entry });
      set({ opsOutboxByMessage: next });
      const mode = get().connectionMode;
      if ((rt.client ?? get().getClient()) && (mode === "live" || mode === "fallback")) {
        get()
          .drainOpsOutbox()
          .catch(() => undefined);
      }
    },

    updateAndResendOpsReport: (messageId, payload: DesktopOpsReportPayload) => {
      get().enqueueOpsReport(messageId === payload.messageId ? payload : { ...payload, messageId });
    },

    retryOpsReport: (messageId) => {
      const existing = get().opsOutboxByMessage[messageId];
      if (!existing) return;
      const hadReview = existing.payload.reviewReason != null;
      const cleanPayload: DesktopOpsReportPayload = hadReview
        ? { ...existing.payload, reviewReason: undefined, reviewMessage: undefined, reviewPayload: undefined }
        : existing.payload;
      const updated: DesktopOpsOutboxEntry = { ...existing, status: "pending", lastError: null, payload: cleanPayload };
      const next: Record<number, DesktopOpsOutboxEntry> = { ...get().opsOutboxByMessage, [messageId]: updated };
      writeOpsOutboxChange(get().primaryUrl, next, { kind: hadReview ? "put" : "retry", entry: updated });
      set({ opsOutboxByMessage: next });
      get()
        .drainOpsOutbox()
        .catch(() => undefined);
    },

    discardOpsReport: (messageId) => {
      const next = { ...get().opsOutboxByMessage };
      delete next[messageId];
      writeOpsOutboxChange(get().primaryUrl, next, { kind: "remove", messageId });
      set({ opsOutboxByMessage: next });
    },

    clearOpsOutbox: () => {
      const primaryUrl = get().primaryUrl;
      if (isElectronMirrorBridge()) {
        for (const rawId of Object.keys(get().opsOutboxByMessage)) {
          const msgId = Number(rawId);
          if (Number.isFinite(msgId) && msgId > 0) {
            removeOpsOutboxEntry(primaryUrl, msgId);
          }
        }
      }
      clearDesktopOpsOutbox(primaryUrl);
      set({ opsOutboxByMessage: {} });
    },

    drainOpsOutbox: async () => {
      const client = rt.client ?? get().getClient();
      const mode = get().connectionMode;
      if (!client || mode === "preview" || mode === "signed_out" || mode === "no_internet" || mode === "offline") return;
      const pendingEntries = Object.values(get().opsOutboxByMessage).filter((e) => e.status === "pending");
      if (pendingEntries.length === 0) return;
      const { drainOpsOutboxEntries } = await import("@/features/chat/opsOutboxDrain.ts");
      await drainOpsOutboxEntries({ client, get, set });
    },
  };
}
