// License: PolyForm-Noncommercial-1.0.0

import type {
  EngineSetupJob,
  EngineSetupRequest,
  JobsPage,
  LiveActivityRegistration,
  MacStatus,
  MachinesPage,
  NewRunnerCode,
  PushAddress,
  PushRegistration,
  Reply,
  RunnerCode,
  RunnersPage,
  SetupEngine,
} from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";
import { SETTINGS_PATH } from "./settings";

/** Structural HTTP surface required by device push, live-activity, machines, Mac, runners, engine setup, and jobs helpers. */
export type DevicesHttp = Pick<OpenSecondHttp, "get" | "post" | "delete">;

/** Options for listing runner machines (`GET /api/machines`). */
export interface MachinesListOptions {
  history?: boolean;
}

/** Options for listing background jobs (`GET /api/jobs`). */
export interface JobsListOptions {
  fresh?: boolean;
}

/** Route for registering a phone's push notification address (`POST /api/devices`). */
export const DEVICES_PATH = "/api/devices";

/** Route for registering or removing iOS Live Activity push tokens (`POST` / `DELETE /api/push/live-activity`). */
export const LIVE_ACTIVITY_PATH = "/api/push/live-activity";

/** Route for reading runner machine capacity and telemetry samples (`GET /api/machines`). */
export const MACHINES_PATH = "/api/machines";

/** Route for reading the owner's Mac status (`GET /api/mac`). */
export const MAC_PATH = "/api/mac";

/** Route for locking the owner's Mac screen (`POST /api/mac/lock`). */
export const MAC_LOCK_PATH = "/api/mac/lock";

/** Route for listing paired runners (`GET /api/runners`). */
export const RUNNERS_PATH = "/api/runners";

/** Route for minting a one-time runner pairing code (`POST /api/runners/codes`). */
export const RUNNER_CODES_PATH = "/api/runners/codes";

/** Route for listing background jobs across runner machines (`GET /api/jobs`). */
export const JOBS_PATH = "/api/jobs";

/** Route for stopping a background job (`POST /api/jobs/stop`). */
export const JOBS_STOP_PATH = "/api/jobs/stop";

/** Timeout for `GET /api/mac`. */
export const DEVICES_MAC_TIMEOUT_MS = 10_000;

/** Timeout for `POST /api/mac/lock`. */
export const DEVICES_MAC_LOCK_TIMEOUT_MS = 15_000;

/** Timeout for `POST /api/runners/{machine}/setup-engine`. */
export const DEVICES_ENGINE_SETUP_TIMEOUT_MS = 30_000;

/** Timeout for `POST /api/jobs/stop`. */
export const DEVICES_JOB_ACTION_TIMEOUT_MS = 30_000;

/** Path helper for `DELETE /api/runners/{name}`. */
export function runnerPath(name: string): string {
  return `${RUNNERS_PATH}/${encodeURIComponent(name)}`;
}

/** Path helper for `POST /api/runners/{machine}/setup-engine`. */
export function runnerSetupEnginePath(machine: string): string {
  return `${RUNNERS_PATH}/${encodeURIComponent(machine)}/setup-engine`;
}

/** Path helper for `GET /api/runners/{machine}/setup-engine/{job_id}`. */
export function runnerSetupEngineJobPath(machine: string, jobId: string): string {
  return `${runnerSetupEnginePath(machine)}/${encodeURIComponent(jobId)}`;
}

/** Creates a typed client facade bound to `http` covering devices, push, machines, Mac, runners, engine setup, and jobs routes. */
export function createDevicesClient(http: DevicesHttp) {
  return {
    /** POST /api/devices: registers an APNs or FCM push token for the signed-in device. */
    registerPush: (address: PushAddress | PushRegistration): Promise<Reply> => http.post<Reply>(DEVICES_PATH, address),
    /** POST /api/push/live-activity: registers an iOS Live Activity start or update token. */
    registerLiveActivity: (registration: LiveActivityRegistration): Promise<Reply> => http.post<Reply>(LIVE_ACTIVITY_PATH, registration),
    /** DELETE /api/push/live-activity: removes one activity token or all tokens for this device when `activityKey` is omitted. */
    removeLiveActivity: (activityKey?: string): Promise<Reply> =>
      http.delete<Reply>(LIVE_ACTIVITY_PATH, activityKey !== undefined ? { query: { activityKey } } : undefined),
    /** POST /api/settings (`authRevoke`): signs out and revokes a device session on the server. */
    revokeDevice: (device: number): Promise<Reply> => http.post<Reply>(SETTINGS_PATH, { authRevoke: device }),
    /** GET /api/machines: lists runner machines and optionally omits 5-minute history samples. */
    listMachines: async (options: MachinesListOptions = {}, signal?: AbortSignal): Promise<MachinesPage> => {
      const includeHistory = options.history !== false;
      const page = await http.get<MachinesPage>(
        MACHINES_PATH,
        includeHistory ? undefined : { history: 0 },
        signal ? { signal } : undefined,
      );
      return includeHistory
        ? page
        : { ...page, machines: page.machines.map((machine) => ({ ...machine, history: machine.history ?? [] })) };
    },
    /** GET /api/mac: reads Mac online, lock, and idle status. */
    getMacStatus: (signal?: AbortSignal): Promise<MacStatus> =>
      http.get<MacStatus>(
        MAC_PATH,
        undefined,
        signal ? { signal, timeoutMs: DEVICES_MAC_TIMEOUT_MS } : { timeoutMs: DEVICES_MAC_TIMEOUT_MS },
      ),
    /** POST /api/mac/lock: locks the Mac's screen immediately. */
    lockMac: (): Promise<Reply> => http.post<Reply>(MAC_LOCK_PATH, {}, { timeoutMs: DEVICES_MAC_LOCK_TIMEOUT_MS }),
    /** GET /api/runners: lists known runners and pairing metadata. */
    listRunners: (signal?: AbortSignal): Promise<RunnersPage> =>
      http.get<RunnersPage>(RUNNERS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/runners/codes: mints a one-time pairing code for a new runner. */
    createRunnerCode: (request: NewRunnerCode = {}): Promise<RunnerCode> => http.post<RunnerCode>(RUNNER_CODES_PATH, request),
    /** DELETE /api/runners/{name}: forgets a paired runner. */
    forgetRunner: async (name: string): Promise<void> => {
      await http.delete<unknown>(runnerPath(name));
    },
    /** POST /api/runners/{machine}/setup-engine: starts guided engine setup on a runner machine. */
    startEngineSetup: (machine: string, input: SetupEngine | EngineSetupRequest): Promise<EngineSetupJob> => {
      const body: EngineSetupRequest = typeof input === "string" ? { engine: input } : input;
      return http.post<EngineSetupJob>(runnerSetupEnginePath(machine), body, { timeoutMs: DEVICES_ENGINE_SETUP_TIMEOUT_MS });
    },
    /** GET /api/runners/{machine}/setup-engine/{job_id}: reads guided engine setup job status. */
    getEngineSetup: (machine: string, jobId: string, signal?: AbortSignal): Promise<EngineSetupJob> =>
      http.get<EngineSetupJob>(runnerSetupEngineJobPath(machine, jobId), undefined, signal ? { signal } : undefined),
    /** GET /api/jobs: lists background jobs running across runner machines. */
    listJobs: (options: JobsListOptions = {}, signal?: AbortSignal): Promise<JobsPage> =>
      http.get<JobsPage>(JOBS_PATH, options.fresh ? { fresh: 1 } : undefined, signal ? { signal } : undefined),
    /** POST /api/jobs/stop: stops a running background job by id. */
    stopJob: (id: string): Promise<Reply> => http.post<Reply>(JOBS_STOP_PATH, { id }, { timeoutMs: DEVICES_JOB_ACTION_TIMEOUT_MS }),
  };
}

export type DevicesClient = ReturnType<typeof createDevicesClient>;
