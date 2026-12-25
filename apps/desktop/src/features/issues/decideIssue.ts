import type { StoreApi } from "zustand";
import { canonicalThreadRef, tryThreadRoute } from "@/features/chat/sidebar/sendToThread.ts";
import type { WorkspaceState } from "@/state/workspaceStore.ts";
import type { RingIssue } from "./ringsModel.ts";

/**
 * Answers a waiting issue via the canonical thread route (`updateThreadWork`) with fallback to
 * `applySettings({ taskDecide, choice })`. In preview mode, updates the local store directly so
 * the interactive rings and cards work without a server.
 */
export async function decideIssue(
  store: StoreApi<WorkspaceState>,
  target: Pick<RingIssue, "taskId" | "threadRoom">,
  choice: string,
): Promise<void> {
  const state = store.getState();
  const client = state.getClient();
  if (!client || state.connectionMode === "preview") {
    store.setState((cur) => {
      if (!cur.state) return cur;
      const issues = (cur.state.issues ?? []).map((issue) =>
        issue.id === target.taskId
          ? {
              ...issue,
              status: "working" as const,
              action: undefined,
              decision: undefined,
              live: {
                ...(issue.live ?? { alarm: false }),
                state: "running" as const,
                threadGroup: "working" as const,
                threadState: "running" as const,
                doing: choice,
              },
              last: choice,
            }
          : issue,
      );
      return { state: { ...cur.state, issues } };
    });
    return;
  }

  const ref = canonicalThreadRef({
    threadRoomId: target.threadRoom,
    taskId: target.taskId,
    sessionId: null,
  });
  await tryThreadRoute(ref, client.updateThreadWork && ((id) => client.updateThreadWork(id, { decideChoice: choice })), async () => {
    await client.applySettings({ taskDecide: target.taskId, choice });
  });
  await store.getState().refreshRoomState();
}

export function issueConfirmationText(choice: string): string {
  const clean = choice.trim();
  return clean ? `Got it — ${clean}.` : "Done.";
}
