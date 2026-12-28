// License: PolyForm-Noncommercial-1.0.0

import type {
  AccountJoin,
  AccountJoinAnswer,
  AuthReply,
  AuthStatus,
  LinkStatementRequest,
  PairFinish,
  PairRequest,
  PairStart,
  PairStartAnswer,
  PairingCode,
  RefreshRequest,
  SetupPage,
  SignedLink,
} from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the auth, pairing, setup, and link-statement client helpers. */
export type AuthHttp = Pick<OpenSecondHttp, "get" | "post">;

/** Route for checking sign-in mode and current session status (`GET /api/auth/status`). */
export const AUTH_STATUS_PATH = "/api/auth/status";

/** Route for redeeming a one-time pairing code (`POST /api/auth/pair`). */
export const AUTH_PAIR_PATH = "/api/auth/pair";

/** Route for minting a new one-time pairing code (`POST /api/auth/pair/new`). */
export const AUTH_PAIR_NEW_PATH = "/api/auth/pair/new";

/** Route for rotating a refresh token for a new token pair (`POST /api/auth/refresh`). */
export const AUTH_REFRESH_PATH = "/api/auth/refresh";

/** Route for starting a sealed CPace pairing exchange (`POST /api/auth/pair/sealed/start`). */
export const AUTH_PAIR_SEALED_START_PATH = "/api/auth/pair/sealed/start";

/** Route for finishing a sealed CPace pairing exchange (`POST /api/auth/pair/sealed/finish`). */
export const AUTH_PAIR_SEALED_FINISH_PATH = "/api/auth/pair/sealed/finish";

/** Route for joining a machine using an account token inside a sealed session (`POST /api/auth/pair/sealed/account`). */
export const AUTH_PAIR_SEALED_ACCOUNT_PATH = "/api/auth/pair/sealed/account";

/** Route for reading server setup checklist state (`GET /api/setup`). */
export const SETUP_PATH = "/api/setup";

/** Route for requesting a signed machine link statement (`POST /api/connect/link-statement`). */
export const CONNECT_LINK_STATEMENT_PATH = "/api/connect/link-statement";

/** Timeout used for pairing and sealed pairing requests. */
export const AUTH_PAIR_TIMEOUT_MS = 30_000;

/** Timeout used for refresh token rotation so slow links do not abandon a turned-over token. */
export const AUTH_REFRESH_TIMEOUT_MS = 120_000;

/** Creates a typed client facade bound to `http` covering auth, pairing, sealed pairing, setup, and link-statement routes. */
export function createAuthClient(http: AuthHttp) {
  return {
    /** GET /api/auth/status: reads sign-in mode and whether this request came with a signed-in session. */
    status: (signal?: AbortSignal): Promise<AuthStatus> =>
      http.get<AuthStatus>(AUTH_STATUS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/auth/pair: trades a one-time pairing code for a device session. */
    pair: (request: PairRequest, signal?: AbortSignal): Promise<AuthReply> =>
      http.post<AuthReply>(
        AUTH_PAIR_PATH,
        request,
        signal ? { signal, timeoutMs: AUTH_PAIR_TIMEOUT_MS } : { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      ),
    /** POST /api/auth/pair/new: mints a one-time pairing code (signed-in device only). */
    mintPairingCode: (signal?: AbortSignal): Promise<PairingCode> =>
      http.post<PairingCode>(AUTH_PAIR_NEW_PATH, {}, signal ? { signal } : undefined),
    /** POST /api/auth/refresh: exchanges a refresh token for a fresh access and refresh token pair. */
    refresh: (request: RefreshRequest, signal?: AbortSignal): Promise<AuthReply> =>
      http.post<AuthReply>(
        AUTH_REFRESH_PATH,
        request,
        signal ? { signal, timeoutMs: AUTH_REFRESH_TIMEOUT_MS } : { timeoutMs: AUTH_REFRESH_TIMEOUT_MS },
      ),
    /** POST /api/auth/pair/sealed/start: submits CPace shares for a sealed pairing exchange. */
    sealedPairStart: (request: PairStart, signal?: AbortSignal): Promise<PairStartAnswer> =>
      http.post<PairStartAnswer>(
        AUTH_PAIR_SEALED_START_PATH,
        request,
        signal ? { signal, timeoutMs: AUTH_PAIR_TIMEOUT_MS } : { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      ),
    /** POST /api/auth/pair/sealed/finish: submits confirmation tag and device metadata to finish sealed pairing. */
    sealedPairFinish: (request: PairFinish, signal?: AbortSignal): Promise<AuthReply> =>
      http.post<AuthReply>(
        AUTH_PAIR_SEALED_FINISH_PATH,
        request,
        signal ? { signal, timeoutMs: AUTH_PAIR_TIMEOUT_MS } : { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      ),
    /** POST /api/auth/pair/sealed/account: joins a machine using an account token over a sealed session. */
    sealedPairAccount: (request: AccountJoin, signal?: AbortSignal): Promise<AccountJoinAnswer> =>
      http.post<AccountJoinAnswer>(
        AUTH_PAIR_SEALED_ACCOUNT_PATH,
        request,
        signal ? { signal, timeoutMs: AUTH_PAIR_TIMEOUT_MS } : { timeoutMs: AUTH_PAIR_TIMEOUT_MS },
      ),
    /** GET /api/setup: reads what the server has set up item by item. */
    getSetup: (signal?: AbortSignal): Promise<SetupPage> => http.get<SetupPage>(SETUP_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/connect/link-statement: requests a signed link statement (loopback only on server). */
    linkStatement: (request: LinkStatementRequest, signal?: AbortSignal): Promise<SignedLink> =>
      http.post<SignedLink>(CONNECT_LINK_STATEMENT_PATH, request, signal ? { signal } : undefined),
  };
}

export type AuthClient = ReturnType<typeof createAuthClient>;
