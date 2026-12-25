import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { Approval } from "@/api";
import { api } from "@/services";
import { runOptimisticApprovalDecision } from "@/state/optimisticMutations";
import { OneAtATime, type ApprovalAction } from "./decision";

export type { ApprovalAction } from "./decision";

/**
 * Sends a decision or a withdrawal for request `id`, one at a time, applying immediate optimistic
 * cache updates across detail, list, and state counts with clean rollback and 404/409 refresh on error.
 */
export function useDecision(id: number) {
  const client = useQueryClient();
  // One guard for the screen's life: made once, never replaced.
  const [turn] = useState(() => new OneAtATime());
  const mutation = useMutation({
    mutationFn: async (action: ApprovalAction): Promise<Approval> => {
      let failure: unknown = null;
      const updated = await runOptimisticApprovalDecision({
        api,
        queryClient: client,
        id,
        action,
        onError: (_msg, err) => {
          failure = err;
        },
      });
      if (!updated) {
        throw failure ?? new Error("Couldn't record decision.");
      }
      return updated;
    },
    onSettled: () => turn.release(),
  });
  /** Sends `action` if no answer is out (the caller may hold the turn already, for its question); whether it went. */
  const send = (action: ApprovalAction, held = false): boolean => {
    if (!held && !turn.take()) return false;
    mutation.mutate(action);
    return true;
  };
  return { ...mutation, send, turn };
}
