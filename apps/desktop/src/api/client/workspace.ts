import { decodeProvisionProgressEvent, decodeWorkspaceMigrationEvent } from "../sse.ts";
import type {
  CloseScreenSessionResponse,
  CloudVmActionResponse,
  CloudVmActivityRequest,
  CloudVmSleepRequest,
  CloudVmSnapshot,
  CloudVmWakeRequest,
  CloudVmsPage,
  CreateCloudVmRequest,
  CreateProvisionRunRequest,
  CreateScreenSessionRequest,
  CreateScreenSessionResponse,
  DeleteCloudVmResponse,
  DeleteProvisionRunResponse,
  DestroyProvisionRunRequest,
  DestroyProvisionRunResponse,
  ProvisionProgressEvent,
  ProvisionProvidersResponse,
  ProvisionRunSnapshot,
  ProvisionRunsPage,
  RenderProvisionRequest,
  RenderProvisionResponse,
  ScreenControlActionRequest,
  ScreenControlActionResponse,
  ScreenSessionSnapshot,
  ScreenSessionsPage,
  ScreenSignalRequest,
  ScreenSignalResponse,
  StartMigrationRequest,
  TransferCodeRequest,
  TransferCodeResponse,
  WorkspaceExportRequest,
  WorkspaceExportResult,
  WorkspaceHandoverRequest,
  WorkspaceHandoverResponse,
  WorkspaceMigrationEvent,
  WorkspaceMigrationJob,
  WorkspaceRestoreResponse,
} from "../types.ts";
import { isProvisionEventClosing } from "../types/provisioning.ts";
import { isTerminalMigrationPhase } from "../types/workspaceTransfer.ts";
import {
  PROVIDER_API_TOKEN_HEADER,
  SSE_EVENTS,
  WORKSPACE_FINGERPRINT_HEADER,
  WORKSPACE_MIGRATION_SSE_EVENT,
  WORKSPACE_RESTORE_MACHINE_KEY_HEADER,
  WORKSPACE_TRANSFER_KEY_HEADER,
} from "../wire.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, T60, enc, type FollowProvisionRunOptions, type FollowWorkspaceMigrationOptions } from "./types.ts";

export function createWorkspaceEndpoints(t: ApiTransport) {
  return {
    createWorkspaceTransferCode(request: TransferCodeRequest = {}): Promise<TransferCodeResponse> {
      return t.post<TransferCodeResponse>("workspace/transfer-code", request);
    },

    async exportWorkspaceBundle(request: WorkspaceExportRequest, signal?: AbortSignal): Promise<WorkspaceExportResult> {
      const res = await t.request("/api/workspace/export", {
        method: "POST",
        headers: {
          Accept: "application/octet-stream",
          "Content-Type": "application/json",
        },
        body: JSON.stringify(request),
        timeoutMs: 0,
        ...(signal ? { signal } : {}),
      });
      if (!res.ok) {
        throw await t.readError(res);
      }
      return {
        blob: await res.blob(),
        fingerprint: res.headers.get(WORKSPACE_FINGERPRINT_HEADER),
      };
    },

    async restoreWorkspaceBundle(
      bundle: Blob | ArrayBuffer | Uint8Array,
      options: { transferKey: string; restoreMachineKey?: boolean; signal?: AbortSignal },
    ): Promise<WorkspaceRestoreResponse> {
      const body =
        bundle instanceof Blob ? bundle : bundle instanceof ArrayBuffer ? new Blob([bundle]) : new Blob([new Uint8Array(bundle)]);
      const headers: Record<string, string> = {
        Accept: "application/json",
        "Content-Type": "application/octet-stream",
        [WORKSPACE_TRANSFER_KEY_HEADER]: options.transferKey,
      };
      if (options.restoreMachineKey) {
        headers[WORKSPACE_RESTORE_MACHINE_KEY_HEADER] = "true";
      }
      const res = await t.request("/api/workspace/restore", {
        method: "POST",
        headers,
        body,
        timeoutMs: 0,
        ...(options.signal ? { signal: options.signal } : {}),
      });
      if (!res.ok) {
        throw await t.readError(res);
      }
      return (await res.json()) as WorkspaceRestoreResponse;
    },

    workspaceHandover(request: WorkspaceHandoverRequest): Promise<WorkspaceHandoverResponse> {
      return t.post<WorkspaceHandoverResponse>("workspace/handover", request);
    },

    startWorkspaceMigration(request: StartMigrationRequest): Promise<WorkspaceMigrationJob> {
      return t.post<WorkspaceMigrationJob>("workspace/migrations", request, T30);
    },

    getWorkspaceMigration(id: string, signal?: AbortSignal): Promise<WorkspaceMigrationJob> {
      return t.get<WorkspaceMigrationJob>(`workspace/migrations/${enc(id)}`, undefined, signal);
    },

    followWorkspaceMigration(id: string, options: FollowWorkspaceMigrationOptions): Promise<void> {
      return t.followTerminalSse<WorkspaceMigrationEvent>(`/api/workspace/migrations/${enc(id)}/events`, options, {
        eventName: WORKSPACE_MIGRATION_SSE_EVENT,
        decode: decodeWorkspaceMigrationEvent,
        seqOf: (ev) => ev.seq,
        isTerminal: (ev) => isTerminalMigrationPhase(ev.phase),
      });
    },

    getProvisionProviders(signal?: AbortSignal): Promise<ProvisionProvidersResponse> {
      return t.get<ProvisionProvidersResponse>("provisioning/providers", undefined, signal);
    },

    renderProvisionTemplate(request: RenderProvisionRequest): Promise<RenderProvisionResponse> {
      return t.post<RenderProvisionResponse>("provisioning/render", request, T30);
    },

    startProvisionRun(request: CreateProvisionRunRequest): Promise<ProvisionRunSnapshot> {
      return t.post<ProvisionRunSnapshot>("provisioning/runs", request, T30);
    },

    listProvisionRuns(signal?: AbortSignal): Promise<ProvisionRunsPage> {
      return t.get<ProvisionRunsPage>("provisioning/runs", undefined, signal);
    },

    getProvisionRun(id: string, signal?: AbortSignal): Promise<ProvisionRunSnapshot> {
      return t.get<ProvisionRunSnapshot>(`provisioning/runs/${enc(id)}`, undefined, signal);
    },

    followProvisionRun(id: string, options: FollowProvisionRunOptions): Promise<void> {
      return t.followTerminalSse<ProvisionProgressEvent>(`/api/provisioning/runs/${enc(id)}/events`, options, {
        eventName: SSE_EVENTS.PROVISION,
        decode: decodeProvisionProgressEvent,
        seqOf: (ev) => ev.sequence,
        isTerminal: isProvisionEventClosing,
      });
    },

    destroyProvisionRun(id: string, request: DestroyProvisionRunRequest = {}): Promise<DestroyProvisionRunResponse> {
      return t.post<DestroyProvisionRunResponse>(`provisioning/runs/${enc(id)}/destroy`, request, {
        ...T60,
      });
    },

    async deleteProvisionRun(id: string, options?: { apiToken?: string }): Promise<DeleteProvisionRunResponse> {
      const headers: Record<string, string> = { Accept: "application/json" };
      if (options?.apiToken?.trim()) {
        headers[PROVIDER_API_TOKEN_HEADER] = options.apiToken.trim();
      }
      const res = await t.request(`/api/provisioning/runs/${enc(id)}`, {
        method: "DELETE",
        headers,
        ...T60,
      });
      if (!res.ok) {
        throw await t.readError(res);
      }
      return (await res.json()) as DeleteProvisionRunResponse;
    },

    listCloudVms(signal?: AbortSignal): Promise<CloudVmsPage> {
      return t.get<CloudVmsPage>("cloud/vms", undefined, signal);
    },

    createCloudVm(request: CreateCloudVmRequest): Promise<CloudVmSnapshot> {
      return t.post<CloudVmSnapshot>("cloud/vms", request);
    },

    getCloudVm(id: string, signal?: AbortSignal): Promise<CloudVmSnapshot> {
      return t.get<CloudVmSnapshot>(`cloud/vms/${enc(id)}`, undefined, signal);
    },

    wakeCloudVm(id: string, request: CloudVmWakeRequest = {}): Promise<CloudVmActionResponse> {
      return t.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/wake`, request);
    },

    sleepCloudVm(id: string, request: CloudVmSleepRequest = {}): Promise<CloudVmActionResponse> {
      return t.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/sleep`, request);
    },

    cloudVmActivity(id: string, request: CloudVmActivityRequest): Promise<CloudVmActionResponse> {
      return t.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/activity`, request);
    },

    deleteCloudVm(id: string): Promise<DeleteCloudVmResponse> {
      return t.del<DeleteCloudVmResponse>(`cloud/vms/${enc(id)}`);
    },

    listScreenSessions(signal?: AbortSignal): Promise<ScreenSessionsPage> {
      return t.get<ScreenSessionsPage>("screen/sessions", undefined, signal);
    },

    createScreenSession(request: CreateScreenSessionRequest): Promise<CreateScreenSessionResponse> {
      return t.post<CreateScreenSessionResponse>("screen/sessions", request);
    },

    getScreenSession(id: string, signal?: AbortSignal): Promise<ScreenSessionSnapshot> {
      return t.get<ScreenSessionSnapshot>(`screen/sessions/${enc(id)}`, undefined, signal);
    },

    sendScreenSignal(id: string, request: ScreenSignalRequest): Promise<ScreenSignalResponse> {
      return t.post<ScreenSignalResponse>(`screen/sessions/${enc(id)}/signal`, request);
    },

    takeoverScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
      return t.post<ScreenControlActionResponse>(`screen/sessions/${enc(id)}/takeover`, request);
    },

    handbackScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
      return t.post<ScreenControlActionResponse>(`screen/sessions/${enc(id)}/handback`, request);
    },

    closeScreenSession(id: string): Promise<CloseScreenSessionResponse> {
      return t.del<CloseScreenSessionResponse>(`screen/sessions/${enc(id)}`);
    },
  };
}

export type WorkspaceEndpoints = ReturnType<typeof createWorkspaceEndpoints>;
