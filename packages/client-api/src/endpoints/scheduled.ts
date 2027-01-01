// License: PolyForm-Noncommercial-1.0.0

import type { ScheduledPage } from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the scheduled items client helpers. */
export type ScheduledHttp = Pick<OpenSecondHttp, "get">;

/** Route for listing scheduled items (`GET /api/scheduled`). */
export const SCHEDULED_PATH = "/api/scheduled";

/** GET /api/scheduled: lists everything with a next scheduled run. */
export function getScheduled(http: ScheduledHttp, signal?: AbortSignal): Promise<ScheduledPage> {
  return http.get<ScheduledPage>(SCHEDULED_PATH, undefined, signal ? { signal } : undefined);
}

/** Creates a typed client facade bound to `http` covering scheduled items endpoints. */
export function createScheduledClient(http: ScheduledHttp) {
  return {
    /** GET /api/scheduled: lists everything with a next scheduled run. */
    list: (signal?: AbortSignal): Promise<ScheduledPage> => getScheduled(http, signal),
    /** GET /api/scheduled: alias matching the prior `listScheduled` facade method. */
    listScheduled: (signal?: AbortSignal): Promise<ScheduledPage> => getScheduled(http, signal),
  };
}

export type ScheduledClient = ReturnType<typeof createScheduledClient>;
