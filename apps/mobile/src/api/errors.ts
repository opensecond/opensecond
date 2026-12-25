import { classifyServerFailure, type ServerFailureKind } from "@opensecond/connect";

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

/**
 * This phone's secure storage (Keychain, Android Keystore) couldn't be read or written: before the first unlock after a
 * restart, or an entry the Keystore can no longer decrypt after a restore. Nothing was cached: the next call reads again.
 */
export class StorageError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = "StorageError";
  }
}

/** The server's reason in an error body (`{ error }`), if it gave one. */
export function reasonOf(body: unknown): string | undefined {
  if (typeof body !== "object" || body === null || !("error" in body)) return undefined;
  const error = (body as { error: unknown }).error;
  return typeof error === "string" && error !== "" ? error : undefined;
}

/** Machine-readable error code (`stale_fence`, `delegation_cycle`, ...) from an `ApiError` body. */
export function errorCodeOf(error: unknown): string | undefined {
  if (!(error instanceof ApiError)) return undefined;
  const body = error.body;
  if (typeof body !== "object" || body === null || !("code" in body)) return undefined;
  const code = (body as { code: unknown }).code;
  return typeof code === "string" && code !== "" ? code : undefined;
}
