export {
  ApiError,
  errorCodeOf,
  failureKindOf,
  isMissingRouteError,
  isTimeoutApiError,
  isUnreachableError,
  reasonOf,
  type ApiErrorOptions,
} from "@opensecond/client-api/errors";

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
