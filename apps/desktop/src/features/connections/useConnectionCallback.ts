import { useEffect, useState } from "react";
import { CUSTOM_CLIENT_CALLBACK } from "@/api/connectionCallback.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

function callback(base?: string | null) {
  if (!base) return null;
  try {
    const url = new URL(base);
    if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) return null;
    return url.origin + url.pathname.replace(/\/+$/, "") + CUSTOM_CLIENT_CALLBACK;
  } catch {
    return null;
  }
}

export function useConnectionCallback() {
  const client = useWorkspace((s) => s.getClient());
  const home = useWorkspace((s) => s.primaryUrl ?? s.activeUrl);
  const [redirect, setRedirect] = useState<string | null>(null);

  useEffect(() => {
    setRedirect(null);
    if (!client) return;
    let current = true;
    // The inbound resource uses the same public base as the OAuth broker, even
    // when this desktop reaches Home over a different local address.
    void client
      .listInboundClients()
      .then(({ resource }) => {
        if (current && resource?.endsWith("/mcp/external")) {
          setRedirect(callback(resource.slice(0, -"/mcp/external".length)));
        }
      })
      .catch(() => undefined);
    return () => {
      current = false;
    };
  }, [client]);

  return { uri: redirect ?? callback(home), confirmed: Boolean(redirect) };
}
