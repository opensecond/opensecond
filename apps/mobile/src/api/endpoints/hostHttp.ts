import type { HostHttpClient, HostHttpOptions } from "@opensecond/client-kernel/host";
import type { OpenSecondHttp, RequestOptions } from "../http";

function toRequestOptions(options?: HostHttpOptions): Pick<RequestOptions, "query" | "signal" | "timeoutMs"> {
  return {
    ...(options?.query !== undefined ? { query: { ...options.query } } : {}),
    ...(options?.signal !== undefined ? { signal: options.signal } : {}),
    ...(options?.timeoutMs !== undefined ? { timeoutMs: options.timeoutMs } : {}),
  };
}

/** Adapts mobile's [`OpenSecondHttp`] transport to the framework-neutral [`HostHttpClient`] extension port. */
export function toHostHttp(http: OpenSecondHttp): HostHttpClient {
  return {
    get<T>(path: string, options?: HostHttpOptions): Promise<T> {
      const reqOpts: Omit<RequestOptions, "query"> = {
        ...(options?.signal !== undefined ? { signal: options.signal } : {}),
        ...(options?.timeoutMs !== undefined ? { timeoutMs: options.timeoutMs } : {}),
      };
      return http.get<T>(path, options?.query !== undefined ? { ...options.query } : undefined, reqOpts);
    },
    post<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      return http.post<T>(path, body, toRequestOptions(options));
    },
    put<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      return http.put<T>(path, body, toRequestOptions(options));
    },
    patch<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T> {
      return http.patch<T>(path, body, toRequestOptions(options));
    },
    delete<T>(path: string, options?: HostHttpOptions): Promise<T> {
      return http.delete<T>(path, toRequestOptions(options));
    },
  };
}
