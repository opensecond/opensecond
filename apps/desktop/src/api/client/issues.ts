import { loadTasksDomainApi } from "./tasksApiLazy.ts";
import type { DesktopTasksApi } from "./tasksApiRuntime.ts";
import type { ApiTransport } from "./transport.ts";

/** Space `# issues` tracker endpoints: idempotent channel ensure, duplicate check, tracking, and resolution. */
export function createIssuesEndpoints(t: ApiTransport) {
  const call =
    <K extends keyof DesktopTasksApi["issues"]>(key: K) =>
    async (...args: Parameters<DesktopTasksApi["issues"][K]>): Promise<Awaited<ReturnType<DesktopTasksApi["issues"][K]>>> => {
      const api = await loadTasksDomainApi(t);
      return (api.issues[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<DesktopTasksApi["issues"][K]>>;
    };
  return {
    /** POST /api/issues/channel: ensures the Space's `# issues` channel exists (restoring if archived). */
    ensureIssuesChannel: call("ensureChannel"),
    /** POST /api/issues/check-duplicate: checks candidate text against open issues. */
    checkIssueDuplicate: call("checkDuplicate"),
    /** POST /api/issues/track: tracks a message or report in `# issues` (or pauses when a duplicate matches). */
    trackIssue: call("track"),
    /** POST /api/issues/resolve-duplicate: resolves an inline `issue_duplicate` prompt in `# issues`. */
    resolveIssueDuplicate: call("resolveDuplicate"),
  };
}

export type IssuesEndpoints = ReturnType<typeof createIssuesEndpoints>;
