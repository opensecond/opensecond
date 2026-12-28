// License: PolyForm-Noncommercial-1.0.0

import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../errors";
import type { Query } from "../fetch";
import { createOpenSecondHttp, type OpenSecondHttp, type RequestOptions } from "../http";
import * as rootBarrel from "../index";
import { PROVIDER_API_TOKEN_HEADER } from "../wire";
import {
  CHROME_DISCOVERED_PATH,
  CONNECTIONS_CATALOG_PATH,
  CONNECTIONS_IMAP_PATH,
  CONNECTIONS_INBOUND_MEMORY_PATH,
  CONNECTIONS_INBOUND_PATH,
  CONNECTIONS_MCP_PATH,
  CONNECTIONS_MCP_PROBE_PATH,
  CONNECTIONS_OAUTH_START_PATH,
  CONNECTIONS_PATH,
  CONNECTIONS_REQUESTS_PATH,
  CONNECTIONS_REQUEST_TIMEOUT_MS,
  CONNECTIONS_SUGGESTIONS_PATH,
  connectionActivityPath,
  connectionDependenciesPath,
  connectionFlowPath,
  connectionPath,
  connectionReauthPath,
  connectorRequestPath,
  connectorRoutingPath,
  createConnectionsClient,
  inboundClientPath,
  type ConnectionsHttp,
} from "./connections";
import * as endpointsBarrel from "./index";
import {
  AGENT_PROVIDER_CHECK_TIMEOUT_MS,
  AGENT_PROVIDER_PATH,
  AGENT_PROVIDER_TEST_PATH,
  createProvidersClient,
  type ProvidersHttp,
} from "./providers";
import {
  PROVISION_DESTROY_TIMEOUT_MS,
  PROVISION_PROVIDERS_PATH,
  PROVISION_RENDER_PATH,
  PROVISION_RUNS_PATH,
  WORKSPACE_HANDOVER_PATH,
  WORKSPACE_MIGRATIONS_PATH,
  WORKSPACE_REQUEST_TIMEOUT_MS,
  WORKSPACE_TRANSFER_CODE_PATH,
  createWorkspaceClient,
  provisionRunDestroyPath,
  provisionRunPath,
  workspaceMigrationPath,
  type WorkspaceHttp,
} from "./workspace";

interface FakeCall {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "SEND" | "READ_BODY";
  path: string;
  query?: Query;
  body?: unknown;
  options?: unknown;
}

type CombinedFakeHttp = ConnectionsHttp & WorkspaceHttp & ProvidersHttp;

function makeFakeHttp(responder: (call: FakeCall) => unknown = () => ({ ok: true })) {
  const calls: FakeCall[] = [];
  const record = <T>(call: FakeCall): Promise<T> => {
    calls.push(call);
    try {
      return Promise.resolve(responder(call) as T);
    } catch (error) {
      return Promise.reject(error instanceof Error ? error : new Error(String(error)));
    }
  };
  const http: CombinedFakeHttp = {
    get: <T>(path: string, query?: Query, options?: Omit<RequestOptions, "query">) => record<T>({ method: "GET", path, query, options }),
    post: <T>(path: string, json?: unknown, options?: Omit<RequestOptions, "json">) =>
      record<T>({ method: "POST", path, body: json, options }),
    put: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PUT", path, body: json, options }),
    patch: <T>(path: string, json: unknown, options?: Omit<RequestOptions, "json" | "method">) =>
      record<T>({ method: "PATCH", path, body: json, options }),
    delete: <T>(path: string, options?: Omit<RequestOptions, "method">) => record<T>({ method: "DELETE", path, options }),
    send: (path: string, options?: RequestOptions) => record<Response>({ method: "SEND", path, query: options?.query, options }),
    readBody: (response: Response) => response.text().then((text) => (text === "" ? undefined : (JSON.parse(text) as unknown))),
  };
  return { http, calls };
}

interface CapturedFetch {
  url: string;
  method: string;
  headers: Headers;
  rawBody: string | undefined;
  signal: AbortSignal | null | undefined;
}

function makeWireHttp(handler: (req: CapturedFetch) => Response | Promise<Response>): { http: OpenSecondHttp; calls: CapturedFetch[] } {
  const calls: CapturedFetch[] = [];
  const fetch = vi.fn((url: string, init: RequestInit) => {
    const req: CapturedFetch = {
      url,
      method: init.method ?? "GET",
      headers: new Headers(init.headers),
      rawBody: typeof init.body === "string" ? init.body : undefined,
      signal: init.signal,
    };
    calls.push(req);
    return Promise.resolve(handler(req));
  });
  const http = createOpenSecondHttp({
    baseUrl: () => "https://server.example.com",
    fetch,
    auth: {
      accessToken: () => Promise.resolve("tok-track1"),
      currentAccess: () => "tok-track1",
      noteResponse: () => undefined,
    },
  });
  return { http, calls };
}

function jsonResponse(status: number, payload: unknown): Response {
  return new Response(status === 204 ? null : JSON.stringify(payload), {
    status,
    headers: status === 204 ? undefined : { "Content-Type": "application/json" },
  });
}

describe("Track 1 Wave 1B endpoint clients (structural fake http)", () => {
  it("connections client routes all 26 JSON REST methods with exact paths, queries, and timeouts", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp((call) => {
      if (call.method === "SEND" && call.path === CONNECTIONS_MCP_PATH) {
        return jsonResponse(200, { id: "mcp:linear" });
      }
      return { ok: true };
    });
    const connections = createConnectionsClient(http);

    await connections.list();
    await connections.list({ space: undefined, kind: undefined });
    await connections.list({ space: 2, kind: "mcp" }, controller.signal);
    await connections.get("gmail/main", controller.signal);
    await connections.patch("gmail/main", { label: "Work Gmail", paused: true });
    expect(await connections.delete("gmail/main")).toBeUndefined();
    await connections.activity("gmail/main");
    await connections.activity("gmail/main", { before: 42 }, controller.signal);
    await connections.dependencies("gmail/main", controller.signal);
    await connections.reauth("gmail/main");
    await connections.startOAuth({ connector: "gmail", label: "Work" });
    await connections.getFlow("flow/1", controller.signal);
    await connections.probeMcp({ url: "https://mcp.example.com" });
    await connections.probeMcp({ command: "npx", args: ["-y", "srv"] }, controller.signal);
    expect(await connections.addMcp({ url: "https://mcp.example.com", name: "linear" })).toEqual({
      kind: "ready",
      connection: { id: "mcp:linear" },
    });
    await connections.connectImap({ preset: "fastmail", username: "owner@example.com", appPassword: "secret" });
    await connections.catalog();
    await connections.catalog({ category: undefined, q: undefined, space: undefined });
    await connections.catalog({ category: "email", q: "gmail", space: 3 }, controller.signal);
    await connections.suggestions();
    await connections.suggestions({ space: 3 }, controller.signal);
    await connections.listRequests(controller.signal);
    await connections.createRequest({ name: "Linear", url: "https://linear.app" });
    expect(await connections.deleteRequest(9)).toBeUndefined();
    await connections.getRouting("gmail/eu", controller.signal);
    await connections.putRouting("gmail/eu", { priorityOrder: ["a", "b"], replyUsesOriginal: true });
    await connections.patchRouting("gmail/eu", { clearProjectDefaults: ["old"] });
    await connections.listInbound(controller.signal);
    await connections.createInbound({ name: "Desk assistant", spaces: [1, 2] });
    expect(await connections.revokeInbound(12)).toBeUndefined();
    await connections.getInboundMemory(controller.signal);
    await connections.updateInboundMemory({ externalMemoryEnabled: true, allowedSpaces: [1] });
    await connections.listDiscoveredChromeProfiles(controller.signal);

    expect(calls).toEqual([
      { method: "GET", path: CONNECTIONS_PATH, query: undefined, options: undefined },
      { method: "GET", path: CONNECTIONS_PATH, query: undefined, options: undefined },
      { method: "GET", path: CONNECTIONS_PATH, query: { space: 2, kind: "mcp" }, options: { signal: controller.signal } },
      { method: "GET", path: "/api/connections/gmail%2Fmain", query: undefined, options: { signal: controller.signal } },
      { method: "PATCH", path: "/api/connections/gmail%2Fmain", body: { label: "Work Gmail", paused: true }, options: undefined },
      { method: "DELETE", path: "/api/connections/gmail%2Fmain", options: undefined },
      { method: "GET", path: "/api/connections/gmail%2Fmain/activity", query: undefined, options: undefined },
      {
        method: "GET",
        path: "/api/connections/gmail%2Fmain/activity",
        query: { before: 42 },
        options: { signal: controller.signal },
      },
      { method: "GET", path: "/api/connections/gmail%2Fmain/dependencies", query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: "/api/connections/gmail%2Fmain/reauth", body: {}, options: undefined },
      { method: "POST", path: CONNECTIONS_OAUTH_START_PATH, body: { connector: "gmail", label: "Work" }, options: undefined },
      { method: "GET", path: "/api/connections/flows/flow%2F1", query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: CONNECTIONS_MCP_PROBE_PATH,
        body: { url: "https://mcp.example.com" },
        options: { timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: CONNECTIONS_MCP_PROBE_PATH,
        body: { command: "npx", args: ["-y", "srv"] },
        options: { signal: controller.signal, timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS },
      },
      {
        method: "SEND",
        path: CONNECTIONS_MCP_PATH,
        query: undefined,
        options: {
          method: "POST",
          headers: { Accept: "application/json" },
          json: { url: "https://mcp.example.com", name: "linear" },
          timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS,
        },
      },
      {
        method: "POST",
        path: CONNECTIONS_IMAP_PATH,
        body: { preset: "fastmail", username: "owner@example.com", appPassword: "secret" },
        options: { timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: CONNECTIONS_CATALOG_PATH, query: undefined, options: undefined },
      { method: "GET", path: CONNECTIONS_CATALOG_PATH, query: undefined, options: undefined },
      {
        method: "GET",
        path: CONNECTIONS_CATALOG_PATH,
        query: { category: "email", q: "gmail", space: 3 },
        options: { signal: controller.signal },
      },
      { method: "GET", path: CONNECTIONS_SUGGESTIONS_PATH, query: undefined, options: undefined },
      { method: "GET", path: CONNECTIONS_SUGGESTIONS_PATH, query: { space: 3 }, options: { signal: controller.signal } },
      { method: "GET", path: CONNECTIONS_REQUESTS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: CONNECTIONS_REQUESTS_PATH, body: { name: "Linear", url: "https://linear.app" }, options: undefined },
      { method: "DELETE", path: "/api/connections/requests/9", options: undefined },
      { method: "GET", path: "/api/connections/connectors/gmail%2Feu/routing", query: undefined, options: { signal: controller.signal } },
      {
        method: "PUT",
        path: "/api/connections/connectors/gmail%2Feu/routing",
        body: { priorityOrder: ["a", "b"], replyUsesOriginal: true },
        options: undefined,
      },
      {
        method: "PATCH",
        path: "/api/connections/connectors/gmail%2Feu/routing",
        body: { clearProjectDefaults: ["old"] },
        options: undefined,
      },
      { method: "GET", path: CONNECTIONS_INBOUND_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "POST", path: CONNECTIONS_INBOUND_PATH, body: { name: "Desk assistant", spaces: [1, 2] }, options: undefined },
      { method: "DELETE", path: "/api/connections/inbound/12", options: undefined },
      { method: "GET", path: CONNECTIONS_INBOUND_MEMORY_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "PUT",
        path: CONNECTIONS_INBOUND_MEMORY_PATH,
        body: { externalMemoryEnabled: true, allowedSpaces: [1] },
        options: undefined,
      },
      { method: "GET", path: CHROME_DISCOVERED_PATH, query: undefined, options: { signal: controller.signal } },
    ]);
  });

  it("workspace client routes all 11 JSON REST methods with exact paths, headers, defaults, and timeouts", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp((call) => {
      if (call.method === "SEND") {
        return jsonResponse(200, { deleted: true });
      }
      return { ok: true };
    });
    const workspace = createWorkspaceClient(http);

    await workspace.createTransferCode();
    await workspace.createTransferCode({ includeMachineKey: true });
    await workspace.handover({ targetPublicKey: "ed25519:abc", time: 1_700_000_000, token: "hand-tok" });
    await workspace.startMigration({ code: "oswt_1", sourceUrl: "https://src.example.com", promotePrimary: true });
    await workspace.getMigration("mig/1", controller.signal);
    await workspace.getProvisionProviders(controller.signal);
    await workspace.renderProvisionTemplate({ provider: "hetzner", hostname: "node-1" });
    await workspace.startProvisionRun({
      apiToken: "hetz-tok",
      provider: "hetzner",
      hostname: "node-1",
      region: "fsn1",
      size: "cpx21",
      sshPublicKeys: ["ssh-ed25519 AAAA"],
    });
    await workspace.listProvisionRuns(controller.signal);
    await workspace.getProvisionRun("run/1", controller.signal);
    await workspace.destroyProvisionRun("run/1");
    await workspace.destroyProvisionRun("run/1", { apiToken: "hetz-tok" });
    expect(await workspace.deleteProvisionRun("run/1")).toEqual({ deleted: true });
    expect(await workspace.deleteProvisionRun("run/1", { apiToken: "   " })).toEqual({ deleted: true });
    expect(await workspace.deleteProvisionRun("run/1", { apiToken: "  hetz-tok  " })).toEqual({ deleted: true });

    expect(calls).toEqual([
      { method: "POST", path: WORKSPACE_TRANSFER_CODE_PATH, body: {}, options: undefined },
      { method: "POST", path: WORKSPACE_TRANSFER_CODE_PATH, body: { includeMachineKey: true }, options: undefined },
      {
        method: "POST",
        path: WORKSPACE_HANDOVER_PATH,
        body: { targetPublicKey: "ed25519:abc", time: 1_700_000_000, token: "hand-tok" },
        options: undefined,
      },
      {
        method: "POST",
        path: WORKSPACE_MIGRATIONS_PATH,
        body: { code: "oswt_1", sourceUrl: "https://src.example.com", promotePrimary: true },
        options: { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: "/api/workspace/migrations/mig%2F1", query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: PROVISION_PROVIDERS_PATH, query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: PROVISION_RENDER_PATH,
        body: { provider: "hetzner", hostname: "node-1" },
        options: { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: PROVISION_RUNS_PATH,
        body: {
          apiToken: "hetz-tok",
          provider: "hetzner",
          hostname: "node-1",
          region: "fsn1",
          size: "cpx21",
          sshPublicKeys: ["ssh-ed25519 AAAA"],
        },
        options: { timeoutMs: WORKSPACE_REQUEST_TIMEOUT_MS },
      },
      { method: "GET", path: PROVISION_RUNS_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "GET", path: "/api/provisioning/runs/run%2F1", query: undefined, options: { signal: controller.signal } },
      {
        method: "POST",
        path: "/api/provisioning/runs/run%2F1/destroy",
        body: {},
        options: { timeoutMs: PROVISION_DESTROY_TIMEOUT_MS },
      },
      {
        method: "POST",
        path: "/api/provisioning/runs/run%2F1/destroy",
        body: { apiToken: "hetz-tok" },
        options: { timeoutMs: PROVISION_DESTROY_TIMEOUT_MS },
      },
      {
        method: "SEND",
        path: "/api/provisioning/runs/run%2F1",
        query: undefined,
        options: {
          method: "DELETE",
          headers: { Accept: "application/json" },
          timeoutMs: PROVISION_DESTROY_TIMEOUT_MS,
        },
      },
      {
        method: "SEND",
        path: "/api/provisioning/runs/run%2F1",
        query: undefined,
        options: {
          method: "DELETE",
          headers: { Accept: "application/json" },
          timeoutMs: PROVISION_DESTROY_TIMEOUT_MS,
        },
      },
      {
        method: "SEND",
        path: "/api/provisioning/runs/run%2F1",
        query: undefined,
        options: {
          method: "DELETE",
          headers: { Accept: "application/json", [PROVIDER_API_TOKEN_HEADER]: "hetz-tok" },
          timeoutMs: PROVISION_DESTROY_TIMEOUT_MS,
        },
      },
    ]);
  });

  it("providers client covers agent provider get, save, forget, and test with exact verbs and timeouts", async () => {
    const controller = new AbortController();
    const { http, calls } = makeFakeHttp();
    const providers = createProvidersClient(http);
    const req = { provider: "anthropic", apiKey: "sk-ant-1", model: "claude-sonnet-4" };

    await providers.getAgentProvider();
    await providers.getAgentProvider(controller.signal);
    await providers.saveAgentProvider(req);
    await providers.forgetAgentProvider();
    await providers.testAgentProvider(req);
    await providers.testAgentProvider(req, 12_000);

    expect(calls).toEqual([
      { method: "GET", path: AGENT_PROVIDER_PATH, query: undefined, options: undefined },
      { method: "GET", path: AGENT_PROVIDER_PATH, query: undefined, options: { signal: controller.signal } },
      { method: "PUT", path: AGENT_PROVIDER_PATH, body: req, options: { timeoutMs: AGENT_PROVIDER_CHECK_TIMEOUT_MS } },
      { method: "DELETE", path: AGENT_PROVIDER_PATH, options: undefined },
      { method: "POST", path: AGENT_PROVIDER_TEST_PATH, body: req, options: { timeoutMs: AGENT_PROVIDER_CHECK_TIMEOUT_MS } },
      { method: "POST", path: AGENT_PROVIDER_TEST_PATH, body: req, options: { timeoutMs: 12_000 } },
    ]);
  });
});

describe("Track 1 Wave 1B endpoint clients (OpenSecondHttp end-to-end wire)", () => {
  it("addMcp preserves HTTP 202 sign_in vs HTTP 200 ready and throws ApiError on non-2xx", async () => {
    let status = 202;
    let payload: unknown = { id: "flow-1", state: "pending" };
    const { http, calls } = makeWireHttp(() => jsonResponse(status, payload));
    const connections = createConnectionsClient(http);

    expect(await connections.addMcp({ url: "https://mcp.example.com" })).toEqual({
      kind: "sign_in",
      flow: { id: "flow-1", state: "pending" },
    });
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.url).toBe("https://server.example.com/api/connections/mcp");
    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer tok-track1");
    expect(calls[0]?.headers.get("Accept")).toBe("application/json");
    expect(calls[0]?.headers.get("Content-Type")).toBe("application/json");
    expect(JSON.parse(calls[0]?.rawBody ?? "{}")).toEqual({ url: "https://mcp.example.com" });

    status = 200;
    payload = { id: "mcp:docs", connector: "mcp" };
    expect(await connections.addMcp({ url: "https://docs.example.com/mcp", name: "docs" })).toEqual({
      kind: "ready",
      connection: { id: "mcp:docs", connector: "mcp" },
    });

    status = 400;
    payload = { error: "invalid mcp endpoint" };
    await expect(connections.addMcp({ url: "http://bad" })).rejects.toMatchObject({
      name: "ApiError",
      status: 400,
      message: "invalid mcp endpoint",
    });

    status = 502;
    payload = {};
    await expect(connections.addMcp({ url: "https://down.example.com" })).rejects.toMatchObject({
      name: "ApiError",
      status: 502,
      message: "HTTP 502",
    });
  });

  it("deleteProvisionRun forwards trimmed provider token header and propagates ApiError", async () => {
    let status = 200;
    let payload: unknown = { deleted: true };
    const { http, calls } = makeWireHttp(() => jsonResponse(status, payload));
    const workspace = createWorkspaceClient(http);

    expect(await workspace.deleteProvisionRun("run-1", { apiToken: "  secret-tok  " })).toEqual({ deleted: true });
    expect(calls[0]?.method).toBe("DELETE");
    expect(calls[0]?.url).toBe("https://server.example.com/api/provisioning/runs/run-1");
    expect(calls[0]?.headers.get(PROVIDER_API_TOKEN_HEADER)).toBe("secret-tok");
    expect(calls[0]?.headers.get("Accept")).toBe("application/json");
    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer tok-track1");

    expect(await workspace.deleteProvisionRun("run-2")).toEqual({ deleted: true });
    expect(calls[1]?.headers.get(PROVIDER_API_TOKEN_HEADER)).toBeNull();

    status = 409;
    payload = { error: "run still active" };
    const err = await workspace.deleteProvisionRun("run-3").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ status: 409, message: "run still active" });
  });

  it("re-exports connections, workspace, and agent provider symbols from endpoints barrel and package root", () => {
    expect(endpointsBarrel.createConnectionsClient).toBe(createConnectionsClient);
    expect(endpointsBarrel.createWorkspaceClient).toBe(createWorkspaceClient);
    expect(rootBarrel.createConnectionsClient).toBe(createConnectionsClient);
    expect(rootBarrel.createWorkspaceClient).toBe(createWorkspaceClient);

    expect(rootBarrel.CONNECTIONS_PATH).toBe(CONNECTIONS_PATH);
    expect(rootBarrel.CONNECTIONS_OAUTH_START_PATH).toBe(CONNECTIONS_OAUTH_START_PATH);
    expect(rootBarrel.CONNECTIONS_MCP_PROBE_PATH).toBe(CONNECTIONS_MCP_PROBE_PATH);
    expect(rootBarrel.CONNECTIONS_MCP_PATH).toBe(CONNECTIONS_MCP_PATH);
    expect(rootBarrel.CONNECTIONS_IMAP_PATH).toBe(CONNECTIONS_IMAP_PATH);
    expect(rootBarrel.CONNECTIONS_CATALOG_PATH).toBe(CONNECTIONS_CATALOG_PATH);
    expect(rootBarrel.CONNECTIONS_SUGGESTIONS_PATH).toBe(CONNECTIONS_SUGGESTIONS_PATH);
    expect(rootBarrel.CONNECTIONS_REQUESTS_PATH).toBe(CONNECTIONS_REQUESTS_PATH);
    expect(rootBarrel.CONNECTIONS_INBOUND_PATH).toBe(CONNECTIONS_INBOUND_PATH);
    expect(rootBarrel.CONNECTIONS_INBOUND_MEMORY_PATH).toBe(CONNECTIONS_INBOUND_MEMORY_PATH);
    expect(rootBarrel.CHROME_DISCOVERED_PATH).toBe(CHROME_DISCOVERED_PATH);
    expect(rootBarrel.CONNECTIONS_REQUEST_TIMEOUT_MS).toBe(30_000);

    expect(rootBarrel.connectionPath("a/b")).toBe(connectionPath("a/b"));
    expect(rootBarrel.connectionActivityPath("a/b")).toBe(connectionActivityPath("a/b"));
    expect(rootBarrel.connectionDependenciesPath("a/b")).toBe(connectionDependenciesPath("a/b"));
    expect(rootBarrel.connectionReauthPath("a/b")).toBe(connectionReauthPath("a/b"));
    expect(rootBarrel.connectionFlowPath("f/1")).toBe(connectionFlowPath("f/1"));
    expect(rootBarrel.connectorRequestPath(7)).toBe(connectorRequestPath(7));
    expect(rootBarrel.connectorRoutingPath("g/1")).toBe(connectorRoutingPath("g/1"));
    expect(rootBarrel.inboundClientPath(8)).toBe(inboundClientPath(8));

    expect(rootBarrel.WORKSPACE_TRANSFER_CODE_PATH).toBe(WORKSPACE_TRANSFER_CODE_PATH);
    expect(rootBarrel.WORKSPACE_HANDOVER_PATH).toBe(WORKSPACE_HANDOVER_PATH);
    expect(rootBarrel.WORKSPACE_MIGRATIONS_PATH).toBe(WORKSPACE_MIGRATIONS_PATH);
    expect(rootBarrel.PROVISION_PROVIDERS_PATH).toBe(PROVISION_PROVIDERS_PATH);
    expect(rootBarrel.PROVISION_RENDER_PATH).toBe(PROVISION_RENDER_PATH);
    expect(rootBarrel.PROVISION_RUNS_PATH).toBe(PROVISION_RUNS_PATH);
    expect(rootBarrel.WORKSPACE_REQUEST_TIMEOUT_MS).toBe(30_000);
    expect(rootBarrel.PROVISION_DESTROY_TIMEOUT_MS).toBe(60_000);
    expect(rootBarrel.workspaceMigrationPath("m/1")).toBe(workspaceMigrationPath("m/1"));
    expect(rootBarrel.provisionRunPath("r/1")).toBe(provisionRunPath("r/1"));
    expect(rootBarrel.provisionRunDestroyPath("r/1")).toBe(provisionRunDestroyPath("r/1"));

    expect(rootBarrel.AGENT_PROVIDER_PATH).toBe(AGENT_PROVIDER_PATH);
    expect(rootBarrel.AGENT_PROVIDER_TEST_PATH).toBe(AGENT_PROVIDER_TEST_PATH);
    expect(rootBarrel.AGENT_PROVIDER_CHECK_TIMEOUT_MS).toBe(30_000);
  });
});
