// License: PolyForm-Noncommercial-1.0.0

import type {
  ApproveExternalPluginRequest,
  DeleteExternalPluginResponse,
  ExternalPluginProxyRequest,
  ExternalPluginProxyResponse,
  ExternalPluginRecord,
  ExternalPluginsPage,
  InstallExternalPluginRequest,
  InstallExternalPluginResponse,
  PluginsPage,
  ProbeExternalPluginResponse,
  UpdateExternalPluginRequest,
} from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the microkernel plugin registry and external plugin management helpers. */
export type PluginsHttp = Pick<OpenSecondHttp, "get" | "post" | "patch" | "delete">;

/** Route for listing registered microkernel plugins (`GET /api/plugins`). */
export const PLUGINS_PATH = "/api/plugins";

/** Route for listing installed external out-of-process plugins (`GET /api/plugins/external`). */
export const EXTERNAL_PLUGINS_PATH = "/api/plugins/external";

/** Route for probing and installing a loopback external plugin (`POST /api/plugins/external/install`). */
export const EXTERNAL_PLUGIN_INSTALL_PATH = "/api/plugins/external/install";

/** Path helper for `PATCH` / `DELETE /api/plugins/external/{id}`. */
export function externalPluginPath(id: string): string {
  return `${EXTERNAL_PLUGINS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `POST /api/plugins/external/{id}/approve`. */
export function externalPluginApprovePath(id: string): string {
  return `${externalPluginPath(id)}/approve`;
}

/** Path helper for `POST /api/plugins/external/{id}/probe`. */
export function externalPluginProbePath(id: string): string {
  return `${externalPluginPath(id)}/probe`;
}

/** Path helper for `POST /api/plugins/external/{id}/proxy`. */
export function externalPluginProxyPath(id: string): string {
  return `${externalPluginPath(id)}/proxy`;
}

/** Creates a typed client facade bound to `http` covering core microkernel plugin registry and external plugin routes. */
export function createPluginsClient(http: PluginsHttp) {
  return {
    /** GET /api/plugins: lists registered microkernel plugins, health, routes, and declarative UI slots. */
    list: (signal?: AbortSignal): Promise<PluginsPage> => http.get<PluginsPage>(PLUGINS_PATH, undefined, signal ? { signal } : undefined),
    /** GET /api/plugins/external: lists installed external out-of-process plugins. */
    listExternal: (signal?: AbortSignal): Promise<ExternalPluginsPage> =>
      http.get<ExternalPluginsPage>(EXTERNAL_PLUGINS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/plugins/external/install: probes and optionally installs a loopback external plugin fail-closed. */
    installExternal: (request: InstallExternalPluginRequest): Promise<InstallExternalPluginResponse> =>
      http.post<InstallExternalPluginResponse>(EXTERNAL_PLUGIN_INSTALL_PATH, request),
    /** POST /api/plugins/external/{id}/approve: approves declared capabilities for an external plugin. */
    approveExternal: (id: string, request: ApproveExternalPluginRequest = {}): Promise<ExternalPluginRecord> =>
      http.post<ExternalPluginRecord>(externalPluginApprovePath(id), request),
    /** PATCH /api/plugins/external/{id}: enables, disables, or updates config for an external plugin. */
    updateExternal: (id: string, request: UpdateExternalPluginRequest): Promise<ExternalPluginRecord> =>
      http.patch<ExternalPluginRecord>(externalPluginPath(id), request),
    /** POST /api/plugins/external/{id}/probe: runs a live health and manifest probe for an installed external plugin. */
    probeExternal: (id: string): Promise<ProbeExternalPluginResponse> =>
      http.post<ProbeExternalPluginResponse>(externalPluginProbePath(id), {}),
    /** DELETE /api/plugins/external/{id}: uninstalls an external plugin. */
    deleteExternal: (id: string): Promise<DeleteExternalPluginResponse> =>
      http.delete<DeleteExternalPluginResponse>(externalPluginPath(id)),
    /** POST /api/plugins/external/{id}/proxy: invokes a capability-checked scoped HTTP proxy request to an external plugin. */
    proxyExternal: (id: string, request: ExternalPluginProxyRequest, signal?: AbortSignal): Promise<ExternalPluginProxyResponse> =>
      http.post<ExternalPluginProxyResponse>(externalPluginProxyPath(id), request, signal ? { signal } : undefined),
  };
}

export type PluginsClient = ReturnType<typeof createPluginsClient>;
