// License: PolyForm-Noncommercial-1.0.0

import type {
  CreateProvisionRunRequest,
  DeleteProvisionRunResponse,
  DestroyProvisionRunRequest,
  DestroyProvisionRunResponse,
  ProvisionProvidersResponse,
  ProvisionRunSnapshot,
  ProvisionRunsPage,
  RenderProvisionRequest,
  RenderProvisionResponse,
  StartMigrationRequest,
  TransferCodeRequest,
  TransferCodeResponse,
  WorkspaceHandoverRequest,
  WorkspaceHandoverResponse,
  WorkspaceMigrationJob,
} from "@opensecond/api-types";
import { ApiError, reasonOf } from "../errors";
import type { OpenSecondHttp } from "../http";
import { PROVIDER_API_TOKEN_HEADER } from "../wire";

/** Structural HTTP surface required by workspace transfer, migration, and provisioning REST helpers. */
export type WorkspaceHttp = Pick<OpenSecondHttp, "get" | "post" | "send" | "readBody">;

/** Route for creating a workspace transfer code (`POST /api/workspace/transfer-code`). */
export const WORKSPACE_TRANSFER_CODE_PATH = "/api/workspace/transfer-code";

/** Route for executing workspace handover (`POST /api/workspace/handover`). */
export const WORKSPACE_HANDOVER_PATH = "/api/workspace/handover";

/** Route for starting workspace migrations (`POST /api/workspace/migrations`). */
export const WORKSPACE_MIGRATIONS_PATH = "/api/workspace/migrations";

/** Route for listing provisioning providers (`GET /api/provisioning/providers`). */
export const PROVISION_PROVIDERS_PATH = "/api/provisioning/providers";

/** Route for rendering a provisioning template (`POST /api/provisioning/render`). */
export const PROVISION_RENDER_PATH = "/api/provisioning/render";

/** Route for listing or starting provisioning runs (`GET` / `POST /api/provisioning/runs`). */
export const PROVISION_RUNS_PATH = "/api/provisioning/runs";

/** Timeout used for starting workspace migrations, rendering templates, and starting provision runs. */
export const WORKSPACE_REQUEST_TIMEOUT_MS = 30_000;

/** Timeout used for destroying or deleting provisioning runs. */
export const PROVISION_DESTROY_TIMEOUT_MS = 60_000;

/** Path helper for `GET /api/workspace/migrations/{id}`. */
export function workspaceMigrationPath(id: string): string {
  return `${WORKSPACE_MIGRATIONS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `GET` / `DELETE /api/provisioning/runs/{id}`. */
export function provisionRunPath(id: string): string {
  return `${PROVISION_RUNS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `POST /api/provisioning/runs/{id}/destroy`. */
export function provisionRunDestroyPath(id: string): string {
  return `${provisionRunPath(id)}/destroy`;
}

/** Creates a typed client facade bound to `http` covering JSON REST workspace transfer, migration, and provisioning endpoints. */
export function createWorkspaceClient(http: WorkspaceHttp) {
  return {
    /** POST /api/workspace/transfer-code: generates a workspace transfer code. */
    createTransferCode: (request: TransferCodeRequest = {}): Promise<TransferCodeResponse> =>
      http.post<TransferCodeResponse>(WORKSPACE_TRANSFER_CODE_PATH, request),
    /** POST /api/workspace/handover: hands workspace ownership over to a target server. */
    handover: (request: WorkspaceHandoverRequest): Promise<WorkspaceHandoverResponse> =>
      http.post<WorkspaceHandoverResponse>(WORKSPACE_HANDOVER_PATH, request),
    /** POST /api/workspace/migrations: starts a workspace migration job. */
    startMigration: (request: StartMigrationRequest): Promise<WorkspaceMigrationJob> =>
      http.post<WorkspaceMigrationJob>(WORKSPACE_MIGRATIONS_PATH, request, { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS }),
    /** GET /api/workspace/migrations/{id}: reads the status of a workspace migration job. */
    getMigration: (id: string, signal?: AbortSignal): Promise<WorkspaceMigrationJob> =>
      http.get<WorkspaceMigrationJob>(workspaceMigrationPath(id), undefined, signal ? { signal } : undefined),
    /** GET /api/provisioning/providers: lists supported cloud provisioning providers. */
    getProvisionProviders: (signal?: AbortSignal): Promise<ProvisionProvidersResponse> =>
      http.get<ProvisionProvidersResponse>(PROVISION_PROVIDERS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/provisioning/render: renders a provisioning template without creating infrastructure. */
    renderProvisionTemplate: (request: RenderProvisionRequest): Promise<RenderProvisionResponse> =>
      http.post<RenderProvisionResponse>(PROVISION_RENDER_PATH, request, { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS }),
    /** POST /api/provisioning/runs: starts a provisioning run. */
    startProvisionRun: (request: CreateProvisionRunRequest): Promise<ProvisionRunSnapshot> =>
      http.post<ProvisionRunSnapshot>(PROVISION_RUNS_PATH, request, { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS }),
    /** GET /api/provisioning/runs: lists provisioning runs. */
    listProvisionRuns: (signal?: AbortSignal): Promise<ProvisionRunsPage> =>
      http.get<ProvisionRunsPage>(PROVISION_RUNS_PATH, undefined, signal ? { signal } : undefined),
    /** GET /api/provisioning/runs/{id}: reads one provisioning run snapshot. */
    getProvisionRun: (id: string, signal?: AbortSignal): Promise<ProvisionRunSnapshot> =>
      http.get<ProvisionRunSnapshot>(provisionRunPath(id), undefined, signal ? { signal } : undefined),
    /** POST /api/provisioning/runs/{id}/destroy: tears down infrastructure created by a provisioning run. */
    destroyProvisionRun: (id: string, request: DestroyProvisionRunRequest = {}): Promise<DestroyProvisionRunResponse> =>
      http.post<DestroyProvisionRunResponse>(provisionRunDestroyPath(id), request, { timeoutMs: PROVISION_DESTROY_TIMEOUT_MS }),
    /** DELETE /api/provisioning/runs/{id}: deletes a provisioning run record, optionally forwarding `PROVIDER_API_TOKEN_HEADER`. */
    deleteProvisionRun: async (id: string, options?: { apiToken?: string }): Promise<DeleteProvisionRunResponse> => {
      const headers: Record<string, string> = { Accept: "application/json" };
      const apiToken = options?.apiToken?.trim();
      if (apiToken) {
        headers[PROVIDER_API_TOKEN_HEADER] = apiToken;
      }
      const response = await http.send(provisionRunPath(id), {
        method: "DELETE",
        headers,
        timeoutMs: PROVISION_DESTROY_TIMEOUT_MS,
      });
      const body = await http.readBody(response);
      if (!response.ok) {
        throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
      }
      return body as DeleteProvisionRunResponse;
    },
  };
}

export type WorkspaceClient = ReturnType<typeof createWorkspaceClient>;
