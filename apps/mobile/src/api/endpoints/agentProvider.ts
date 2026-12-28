import { createProvidersClient } from "@opensecond/client-api/endpoints/providers";
import type { OpenSecondHttp } from "../http";

export function agentProviderEndpoints(http: OpenSecondHttp) {
  const client = createProvidersClient(http);
  return {
    /** GET /api/agent/provider: what is saved, without the key. */
    provider: client.getAgentProvider,
    /** PUT /api/agent/provider: checked with the provider first, saved only when it passes. */
    save: client.saveAgentProvider,
    /** DELETE /api/agent/provider: forgets what is saved and every key. */
    forget: client.forgetAgentProvider,
    /** POST /api/agent/provider/test: checked with the provider, nothing saved; answers the models it lists within `timeoutMs`. */
    test: client.testAgentProvider,
  };
}
