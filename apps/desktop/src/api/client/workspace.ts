import { createWorkspaceClient } from "@opensecond/client-api/endpoints/workspace";
import type { CloudVmClient } from "@opensecond/ext-cloud-vm/api";
import type { ScreenSessionClient } from "@opensecond/ext-screen/api";
import { decodeProvisionProgressEvent, decodeWorkspaceMigrationEvent } from "../sse.ts";
import type {
  CloudVmActivityRequest,
  CloudVmSnapshot,
  CreateCloudVmRequest,
  DeleteCloudVmResponse,
  ProvisionProgressEvent,
  ScreenSessionSnapshot,
  ScreenSessionsPage,
  WorkspaceExportRequest,
  WorkspaceExportResult,
  WorkspaceMigrationEvent,
  WorkspaceRestoreResponse,
} from "../types.ts";
import { isProvisionEventClosing, isTerminalMigrationPhase } from "../types.ts";
import {
  SSE_EVENTS,
  WORKSPACE_FINGERPRINT_HEADER,
  WORKSPACE_MIGRATION_SSE_EVENT,
  WORKSPACE_RESTORE_MACHINE_KEY_HEADER,
  WORKSPACE_TRANSFER_KEY_HEADER,
} from "../wire.ts";
import { toHostHttp, toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { enc, type FollowProvisionRunOptions, type FollowWorkspaceMigrationOptions } from "./types.ts";

export function createWorkspaceEndpoints(t: ApiTransport) {
  const shared = createWorkspaceClient(toOpenSecondHttp(t));
  let extClientsPromise: Promise<{ cloudVm: CloudVmClient; screen: ScreenSessionClient }> | null = null;
  const loadExt = () => {
    if (!extClientsPromise) {
      const http = toHostHttp(t);
      extClientsPromise = Promise.all([import("@opensecond/ext-cloud-vm/api"), import("@opensecond/ext-screen/api")]).then(
        ([{ createCloudVmClient }, { createScreenSessionClient }]) => ({
          cloudVm: createCloudVmClient(http),
          screen: createScreenSessionClient(http),
        }),
      );
    }
    return extClientsPromise;
  };
  const vmCall =
    <K extends keyof CloudVmClient>(key: K) =>
    async (...args: Parameters<CloudVmClient[K]>): Promise<Awaited<ReturnType<CloudVmClient[K]>>> =>
      ((await loadExt()).cloudVm[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<CloudVmClient[K]>>;
  const screenCall =
    <K extends keyof ScreenSessionClient>(key: K) =>
    async (...args: Parameters<ScreenSessionClient[K]>): Promise<Awaited<ReturnType<ScreenSessionClient[K]>>> =>
      ((await loadExt()).screen[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<ScreenSessionClient[K]>>;

  return {
    createWorkspaceTransferCode: shared.createTransferCode,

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

    workspaceHandover: shared.handover,
    startWorkspaceMigration: shared.startMigration,
    getWorkspaceMigration: shared.getMigration,

    followWorkspaceMigration(id: string, options: FollowWorkspaceMigrationOptions): Promise<void> {
      return t.followTerminalSse<WorkspaceMigrationEvent>(`/api/workspace/migrations/${enc(id)}/events`, options, {
        eventName: WORKSPACE_MIGRATION_SSE_EVENT,
        decode: decodeWorkspaceMigrationEvent,
        seqOf: (ev) => ev.seq,
        isTerminal: (ev) => isTerminalMigrationPhase(ev.phase),
      });
    },

    getProvisionProviders: shared.getProvisionProviders,
    renderProvisionTemplate: shared.renderProvisionTemplate,
    startProvisionRun: shared.startProvisionRun,
    listProvisionRuns: shared.listProvisionRuns,
    getProvisionRun: shared.getProvisionRun,

    followProvisionRun(id: string, options: FollowProvisionRunOptions): Promise<void> {
      return t.followTerminalSse<ProvisionProgressEvent>(`/api/provisioning/runs/${enc(id)}/events`, options, {
        eventName: SSE_EVENTS.PROVISION,
        decode: decodeProvisionProgressEvent,
        seqOf: (ev) => ev.sequence,
        isTerminal: isProvisionEventClosing,
      });
    },

    destroyProvisionRun: shared.destroyProvisionRun,
    deleteProvisionRun: shared.deleteProvisionRun,

    listCloudVms: vmCall("list"),

    createCloudVm(request: CreateCloudVmRequest): Promise<CloudVmSnapshot> {
      return t.post<CloudVmSnapshot>("cloud/vms", request);
    },

    getCloudVm(id: string, signal?: AbortSignal): Promise<CloudVmSnapshot> {
      return t.get<CloudVmSnapshot>(`cloud/vms/${enc(id)}`, undefined, signal);
    },

    wakeCloudVm: vmCall("wake"),
    sleepCloudVm: vmCall("sleep"),

    cloudVmActivity(id: string, request: CloudVmActivityRequest): Promise<{ ok: boolean; vm: CloudVmSnapshot }> {
      return t.post<{ ok: boolean; vm: CloudVmSnapshot }>(`cloud/vms/${enc(id)}/activity`, request);
    },

    deleteCloudVm(id: string): Promise<DeleteCloudVmResponse> {
      return t.del<DeleteCloudVmResponse>(`cloud/vms/${enc(id)}`);
    },

    listScreenSessions(signal?: AbortSignal): Promise<ScreenSessionsPage> {
      return t.get<ScreenSessionsPage>("screen/sessions", undefined, signal);
    },

    createScreenSession: screenCall("createScreenSession"),

    getScreenSession(id: string, signal?: AbortSignal): Promise<ScreenSessionSnapshot> {
      return t.get<ScreenSessionSnapshot>(`screen/sessions/${enc(id)}`, undefined, signal);
    },

    sendScreenSignal: screenCall("sendScreenSignal"),
    takeoverScreenSession: screenCall("takeoverScreenSession"),
    handbackScreenSession: screenCall("handbackScreenSession"),
    closeScreenSession: screenCall("closeScreenSession"),
  };
}

export type WorkspaceEndpoints = ReturnType<typeof createWorkspaceEndpoints>;
