import { useMemo } from "react";
import { OpenSecondApiClient } from "@/api/client.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Returns a memoized API client when connected to a live server, or `null` in preview mode. */
export function usePhase3Client(): OpenSecondApiClient | null {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const accessToken = useWorkspace((s) => s.session?.accessToken ?? null);

  return useMemo(() => {
    if (connectionMode === "preview" || !activeUrl) return null;
    // The workspace's own client renews the session on a 401; a page's copy would keep sending a dead token.
    const shared = store.getState().getClient();
    if (shared && shared.getBaseUrl() === activeUrl.replace(/\/+$/, "")) return shared;
    return new OpenSecondApiClient({ baseUrl: activeUrl, accessToken });
  }, [store, connectionMode, activeUrl, accessToken]);
}
