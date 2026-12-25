import { classifyServerFailure, type ServerFailureKind } from "@opensecond/connect/reachability";

export type { ServerFailureKind };

export interface ApiErrorOptions {
  failureKind?: ServerFailureKind;
  cause?: unknown;
}

/** A request that failed: `status` 0 means the server was never reached (network, timeout). */
export class ApiError extends Error {
  readonly failureKind?: ServerFailureKind;

  constructor(
    readonly status: number,
    message: string,
    readonly body?: unknown,
    options?: ApiErrorOptions,
  ) {
    super(message, options?.cause !== undefined ? { cause: options.cause } : undefined);
    this.name = "ApiError";
    this.failureKind = options?.failureKind;
  }

  get unreachable(): boolean {
    return this.status === 0;
  }

  get timedOut(): boolean {
    return this.failureKind === "timeout";
  }

  get homeOfflineConfirmed(): boolean {
    return this.failureKind === "home_offline";
  }
}

/** Classifies an API/transport failure into confirmed home offline, timeout, or transport failure. */
export function failureKindOf(error: unknown): ServerFailureKind {
  if (error instanceof ApiError && error.failureKind) return error.failureKind;
  return classifyServerFailure(error);
}

/** Returns true when `error` is an `ApiError` that never reached the server (`status === 0`). */
export function isUnreachableError(error: unknown): boolean {
  return error instanceof ApiError && error.unreachable;
}

/** Returns true when `error` represents a client or gateway timeout. */
export function isTimeoutApiError(error: unknown): boolean {
  return error instanceof ApiError ? error.timedOut : failureKindOf(error) === "timeout";
}

/** Returns true when the server answered with 404 or 405 (route missing on an older server). */
export function isMissingRouteError(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.status === 405);
}

/** The server's reason in an error body (`{ error }`), if it gave one. */
export function reasonOf(body: unknown): string | undefined {
  if (typeof body !== "object" || body === null || !("error" in body)) return undefined;
  const error = body.error;
  return typeof error === "string" && error !== "" ? error : undefined;
}

/** Machine-readable error code (`stale_fence`, `delegation_cycle`, ...) from an `ApiError` body. */
export function errorCodeOf(error: unknown): string | undefined {
  if (!(error instanceof ApiError)) return undefined;
  const body = error.body;
  if (typeof body !== "object" || body === null || !("code" in body)) return undefined;
  const code = body.code;
  return typeof code === "string" && code !== "" ? code : undefined;
}
