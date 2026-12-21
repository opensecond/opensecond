import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { BrowserInput } from "@/api";
import { api } from "@/services";
import { queryKeys } from "@/state/query";

/**
 * Your input to OpenSecond's browser (take over, give back, the toolbar). Giving back clears a handoff whether or not one
 * of your devices took it, so dismissing one needs no Take over first.
 */
export function useBrowserInput() {
  const client = useQueryClient();
  return useMutation({
    // A refusal comes as an error status, or as the browser's state with its error in it.
    mutationFn: async (input: BrowserInput) => {
      const after = await api.browser.input(input);
      if (after.error) throw new Error(after.error);
      return after;
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
  });
}
