import type { StoreApi } from "zustand";
import type { AgentDmResponse, AgentRow, SpinOutThreadRequest } from "@/api/types.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { agentDmRoomId } from "@/features/shell/sidebarRooms.ts";
import type { WorkspaceState } from "@/state/workspaceStore.ts";

export interface OpenAgentDmOptions {
  spinOutThread?: SpinOutThreadRequest;
  message?: string;
}

/**
 * Opens an Agent's private 1:1 `direct` DM room, lazily calling `POST /api/agents/{id}/dm`
 * when `dmRoomId` is null or when spinning out a bounded Thread under the DM.
 */
export async function openOrCreateAgentDm(
  store: StoreApi<WorkspaceState>,
  agent: Pick<AgentRow, "id" | "name" | "dmRoomId" | "room">,
  options: OpenAgentDmOptions = {},
): Promise<AgentDmResponse | null> {
  const existingDmId = agentDmRoomId(agent);
  const state = store.getState();

  if (!options.spinOutThread && !options.message && existingDmId != null) {
    state.selectRoom(existingDmId);
    return { agentId: agent.id, dmRoomId: existingDmId, created: false };
  }

  const client = state.connectionMode === "preview" ? null : state.getClient();
  if (!client) {
    const fallbackRoom = existingDmId ?? 1;
    state.selectRoom(fallbackRoom);
    return { agentId: agent.id, dmRoomId: fallbackRoom, created: false };
  }

  const res = await client.openAgentDm(agent.id, {
    ...(options.message ? { message: options.message } : {}),
    ...(options.spinOutThread ? { spinOutThread: options.spinOutThread } : {}),
  });

  if (typeof state.refreshRoomState === "function") {
    await state.refreshRoomState(res.dmRoomId ?? undefined).catch(() => undefined);
  }
  if (res.dmRoomId != null) {
    store.getState().selectRoom(res.dmRoomId);
  }
  if (res.threadId != null) {
    openThreadInPane(store, {
      kind: "threadRoom",
      threadRoomId: res.threadId,
      ...(res.dmRoomId != null ? { hostRoomId: res.dmRoomId } : {}),
    });
  }
  return res;
}
