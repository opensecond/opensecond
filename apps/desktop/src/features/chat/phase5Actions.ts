import type { ScheduledMessageItem } from "@opensecond/client-sync/scheduledAndGestures";
import type { StoreApi } from "zustand";
import type { ChatMsg } from "@/api/types.ts";
import type { ComposerAttachment, WorkspaceState } from "@/state/workspaceStore.ts";

interface ApiLike {
  transport?: {
    get?: <T>(path: string) => Promise<T>;
    post?: <T>(path: string, body?: unknown) => Promise<T>;
    del?: <T>(path: string) => Promise<T>;
  };
}

export async function fetchScheduledItems(store: StoreApi<WorkspaceState>, roomId: number): Promise<ScheduledMessageItem[]> {
  const client = store.getState().getClient() as ApiLike | null;
  if (!client?.transport?.get) return [];
  const res = await client.transport.get<{ items?: ScheduledMessageItem[] }>(`/api/rooms/${roomId}/scheduled`);
  return Array.isArray(res?.items) ? res.items : [];
}

export interface ToastPush {
  (toast: { title: string; description?: string; tone?: "info" | "danger" }): void;
}

export async function cancelScheduledItem(
  store: StoreApi<WorkspaceState>,
  id: number,
  onDone: () => void,
  pushToast: ToastPush,
): Promise<void> {
  const client = store.getState().getClient() as ApiLike | null;
  if (!client?.transport?.del) return;
  try {
    await client.transport.del(`/api/scheduled/${id}`);
    onDone();
  } catch (err) {
    pushToast({ title: "Could not cancel scheduled message", description: err instanceof Error ? err.message : undefined, tone: "danger" });
  }
}

export async function scheduleTalkSend(
  store: StoreApi<WorkspaceState>,
  roomId: number,
  text: string,
  attachments: readonly ComposerAttachment[],
  sendAt: string,
  onScheduled: (items: ScheduledMessageItem[]) => void,
  pushToast: ToastPush,
): Promise<void> {
  const client = store.getState().getClient() as ApiLike | null;
  if (!client?.transport?.post) return;
  try {
    const files = attachments.filter((a) => a.uploaded).map((a) => a.uploaded!);
    await client.transport.post("/api/talk", { room: roomId, text, files, sendAt });
    const st = store.getState();
    st.setDraft(roomId, "");
    st.clearReplyTargets(roomId);
    for (const a of attachments) {
      if (a.uploaded) st.removeAttachment(roomId, a.id);
    }
    onScheduled(await fetchScheduledItems(store, roomId));
    pushToast({ title: "Scheduled to send", tone: "info" });
  } catch (err) {
    pushToast({ title: "Could not schedule message", description: err instanceof Error ? err.message : undefined, tone: "danger" });
  }
}

export async function pullBackRoomMessage(
  store: StoreApi<WorkspaceState>,
  roomId: number,
  msg: ChatMsg,
  onPullBackText: (text: string) => void,
): Promise<void> {
  const client = store.getState().getClient() as ApiLike | null;
  if (!client?.transport?.post) return;
  const res = await client.transport.post<{ recalled: boolean; text: string }>(`/api/messages/${msg.id}/pull-back`);
  if (!res?.recalled) return;
  store.setState((cur) => ({
    roomMessages: {
      ...cur.roomMessages,
      [roomId]: (cur.roomMessages[roomId] ?? []).filter((m) => m.id !== msg.id),
    },
    state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: cur.state.chat.filter((m) => m.id !== msg.id) } : cur.state,
  }));
  onPullBackText(res.text ?? msg.text);
  store
    .getState()
    .refreshRoomState(roomId)
    .catch(() => undefined);
}
