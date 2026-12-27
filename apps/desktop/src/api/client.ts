import { ApiTransport, createBaseMethods } from "./client/transport.ts";
import { createAgentsEndpoints, type AgentsEndpoints } from "./client/agents.ts";
import { createAuthEndpoints, type AuthEndpoints } from "./client/auth.ts";
import { createChatEndpoints, type ChatEndpoints } from "./client/chat.ts";
import { createConnectionsEndpoints, type ConnectionsEndpoints } from "./client/connections.ts";
import { createIssuesEndpoints, type IssuesEndpoints } from "./client/issues.ts";
import { createMemoryEndpoints, type MemoryEndpoints } from "./client/memory.ts";
import { createOpsEndpoints, type OpsEndpoints } from "./client/ops.ts";
import { createPluginsEndpoints, type PluginsEndpoints } from "./client/plugins.ts";
import { createProvidersEndpoints, type ProvidersEndpoints } from "./client/providers.ts";
import { createSessionsEndpoints, type SessionsEndpoints } from "./client/sessions.ts";
import { createSettingsEndpoints, type SettingsEndpoints } from "./client/settings.ts";
import { createStateEndpoints, type StateEndpoints } from "./client/state.ts";
import { createThreadsEndpoints, type ThreadsEndpoints } from "./client/threads.ts";
import { createWorkItemsEndpoints, type WorkItemsEndpoints } from "./client/workItems.ts";
import { createWorkspaceEndpoints, type WorkspaceEndpoints } from "./client/workspace.ts";
import type { ApiClientBase, ApiClientConfig } from "./client/types.ts";
import type { AnchorThread } from "./types.ts";

export { ApiError, apiErrorCode, isMissingRoute } from "./client/errors.ts";
export type { SetLiveFocusResult } from "@opensecond/client-api/liveFocus";
export type { DesktopFollowHomeLiveOptions } from "./client/homeLiveLazy.ts";
export {
  fileForSend,
  type ApiClientConfig,
  type FollowConnectionEventsOptions,
  type FollowProvisionRunOptions,
  type FollowRoomLiveOptions,
  type FollowWorkspaceMigrationOptions,
  type QueryParams,
} from "./client/types.ts";

/** Complete typed HTTP + SSE v3 client aligned with `crates/opensecond-server/openapi.json`. */
export type OpenSecondApiClient = ApiClientBase &
  AuthEndpoints &
  StateEndpoints &
  PluginsEndpoints &
  OpsEndpoints &
  IssuesEndpoints &
  MemoryEndpoints &
  ChatEndpoints &
  SettingsEndpoints &
  ThreadsEndpoints &
  WorkItemsEndpoints &
  SessionsEndpoints &
  ProvidersEndpoints &
  AgentsEndpoints &
  ConnectionsEndpoints &
  WorkspaceEndpoints;

class OpenSecondApiClientImpl {
  constructor(config: ApiClientConfig) {
    const transport = new ApiTransport(config);
    const groups = [
      createBaseMethods(transport),
      createAuthEndpoints(transport),
      createStateEndpoints(transport),
      createPluginsEndpoints(transport),
      createOpsEndpoints(transport),
      createIssuesEndpoints(transport),
      createMemoryEndpoints(transport),
      createChatEndpoints(transport),
      createSettingsEndpoints(transport),
      createThreadsEndpoints(transport),
      createWorkItemsEndpoints(transport),
      createSessionsEndpoints(transport),
      createProvidersEndpoints(transport),
      createAgentsEndpoints(transport),
      createConnectionsEndpoints(transport),
      createWorkspaceEndpoints(transport),
    ];
    for (const group of groups) {
      Object.assign(this, group);
    }
  }
}

export const OpenSecondApiClient: new (config: ApiClientConfig) => OpenSecondApiClient = OpenSecondApiClientImpl as unknown as new (
  config: ApiClientConfig,
) => OpenSecondApiClient;

export type { AnchorThread };
