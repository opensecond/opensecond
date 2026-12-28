import { createAuthClient } from "@opensecond/client-api/endpoints/auth";
import { createStateClient } from "@opensecond/client-api/endpoints/state";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export function createAuthEndpoints(t: ApiTransport) {
  const http = toOpenSecondHttp(t);
  const auth = createAuthClient(http);
  const state = createStateClient(http);
  return {
    health: state.health,
    linkStatement: auth.linkStatement,
    authStatus: auth.status,
    pair: auth.pair,
    mintPairingCode: auth.mintPairingCode,
    getSetup: auth.getSetup,
  };
}

export type AuthEndpoints = ReturnType<typeof createAuthEndpoints>;
