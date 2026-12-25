import type {
  AuthReply,
  AuthStatus,
  HealthResponse,
  LinkStatementRequest,
  PairRequest,
  PairingCode,
  SetupPage,
  SignedLink,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";

export function createAuthEndpoints(t: ApiTransport) {
  return {
    health(signal?: AbortSignal): Promise<HealthResponse> {
      return t.get<HealthResponse>("/health", undefined, { signal, timeoutMs: 12_000 });
    },

    linkStatement(req: LinkStatementRequest): Promise<SignedLink> {
      return t.post<SignedLink>("connect/link-statement", req);
    },

    authStatus(): Promise<AuthStatus> {
      return t.get<AuthStatus>("auth/status");
    },

    pair(req: PairRequest): Promise<AuthReply> {
      return t.post<AuthReply>("auth/pair", req);
    },

    mintPairingCode(): Promise<PairingCode> {
      return t.post<PairingCode>("auth/pair/new", {});
    },

    getSetup(signal?: AbortSignal): Promise<SetupPage> {
      return t.get<SetupPage>("setup", undefined, { signal });
    },
  };
}

export type AuthEndpoints = ReturnType<typeof createAuthEndpoints>;
