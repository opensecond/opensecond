import type { ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import {
  decodeConnectionEvent,
  decodeGoalsEvent,
  decodeOnboardingChangedEvent,
  decodePluginLiveEvent,
  decodeProvisionProgressEvent,
  decodeRoomContextEvent,
  decodeRoomNotificationsEvent,
  decodeRoomsEvent,
  decodeRoomStreamEvent,
  decodeTaskLiveEvent,
  decodeWorkspaceMigrationEvent,
  parseSse,
} from "./sse.ts";
import type {
  NewChannel,
  NewExternalConnection,
  NewThreadGuest,
  RoomsEvent,
  RosterChange,
  ScopeView,
  AcpRegistryPage,
  Agent,
  AgentBrainView,
  AgentBrainWrite,
  AgentChange,
  AgentPage,
  AgentPermissions,
  AgentPermissionsRequest,
  AgentProvider,
  AgentSupervisionActionRequest,
  AgentSupervisionActionResponse,
  AgentSupervisionChange,
  AgentsPage,
  AgentsQuery,
  AnchorThread,
  Approval,
  ApprovalDecision,
  ApprovalReply,
  ApprovalsEvent,
  ApprovalsPage,
  ApprovalsQuery,
  ApproveExternalPluginRequest,
  Approver,
  ApproversPage,
  AuthReply,
  AuthStatus,
  BranchTaskReply,
  BranchTaskRequest,
  Branches,
  BriefingsConfigUpdateRequest,
  BriefingsConfigView,
  BriefingsDigestGenerateRequest,
  BriefingsDigestResponse,
  BriefingsSummaryResponse,
  BrowserInfo,
  BuiltinAiTestResult,
  BuiltinAiUpdate,
  BuiltinAiView,
  LabLabel,
  LabLabelRequest,
  LabReplay,
  LabReplayRequest,
  LabScoreboard,
  LabTrace,
  LabTraceQuery,
  BrowserInput,
  BrowserSession,
  CalendarPage,
  ChatFile,
  ChatPage,
  ChromeAction,
  ChromeReply,
  ClaudeCliStatus,
  ComputePoliciesPage,
  ComputePolicyView,
  ComputePolicyWrite,
  ComputePreviewRequest,
  ComputePreviewResponse,
  DarkConfigUpdateRequest,
  DarkConfigView,
  DarkEvent,
  DarkRoom,
  DarkSummaryResponse,
  DeleteExternalPluginResponse,
  DropNodeLinkReply,
  EmberName,
  EmberNameReply,
  OpenSecondState,
  EnvironmentsPage,
  ExternalPluginProxyRequest,
  ExternalPluginProxyResponse,
  ExternalPluginRecord,
  ExternalPluginsPage,
  FactsPage,
  FailoverHistoryPage,
  FailoverHistoryQuery,
  EngineSetupJob,
  EngineSetupRequest,
  SetupEngine,
  CatalogPage,
  CatalogQuery,
  ConnectionActivityPage,
  ConnectionActivityQuery,
  ConnectionDependenciesPage,
  ConnectionEvent,
  ConnectionEventKind,
  ConnectionFlow,
  ConnectionPatch,
  ConnectionsPage,
  ConnectionsQuery,
  ConnectionStart,
  ConnectionView,
  ConnectorRequestView,
  ConnectorRequestWrite,
  ConnectorRequestsPage,
  ConnectorRoutingPatch,
  ConnectorRoutingView,
  ConnectorRoutingWrite,
  DiscoveredChromeProfilesPage,
  ImapConnectRequest,
  InboundClientCreate,
  InboundClientCreated,
  InboundClientsPage,
  InboundMemoryConfig,
  IntakePrivacyConfig,
  IntakePrivacyUpdate,
  McpAddRequest,
  McpAddResult,
  McpProbe,
  McpProbeRequest,
  OnboardingChangedEvent,
  OnboardingOpenStepResponse,
  OnboardingSeedResponse,
  OnboardingStateResponse,
  OnboardingStepAction,
  OnboardingStepId,
  SpaceComputeView,
  SpaceComputeWrite,
  SpacePatch,
  SpacesPage,
  SpaceView,
  SpaceWrite,
  SnoozeNudge,
  SuggestionsPage,
  SuggestionsQuery,
  FocusConfigUpdate,
  FocusConfigView,
  FocusFrameActionRequest,
  FocusRoomStateResponse,
  FocusStepMutationRequest,
  FocusSummaryResponse,
  FolderListing,
  FolderRoots,
  ForgetPreview,
  Goal,
  GoalCompass,
  GoalLinkWrite,
  GoalLinks,
  GoalPatch,
  GoalsEvent,
  HealthConfigUpdateRequest,
  HealthConfigView,
  HealthPluginSummaryResponse,
  HealthResponse,
  InstallExternalPluginRequest,
  InstallExternalPluginResponse,
  Issue,
  JisrConfigUpdateRequest,
  JisrConfigView,
  JisrStatusResponse,
  JobAction,
  JobsPage,
  LinkStatementRequest,
  Live,
  LoopReport,
  MacStatus,
  MachinesPage,
  MemoryConceptLinkView,
  MemoryConfigUpdateRequest,
  MemoryConfigView,
  MemoryConflictResolveRequest,
  MemoryCueActionRequest,
  MemoryGraphLinkRequest,
  MemoryGraphQuery,
  MemoryGraphResponse,
  MemoryGroundingQuery,
  MemoryGroundingResponse,
  MemoryObservationsQuery,
  MemoryObservationsResponse,
  MemoryProfileQuery,
  MemoryProfileResponse,
  MemoryRecallSearchRequest,
  MemoryRecallSearchResponse,
  MemoryRetentionQuery,
  MemoryRetentionResponse,
  MemoryRetentionReviewRequest,
  MemoryRetentionReviewResponse,
  MemoryRevisionReceiptView,
  MemoryRevisionsQuery,
  MemoryRevisionsResponse,
  MemorySummaryResponse,
  MessageTrace,
  NewAgentRequest,
  NewSessionRequest,
  NewSessionResult,
  NewTaskReply,
  NewTaskRequest,
  NodeCard,
  NodeCardResponse,
  NodeLinksResponse,
  NoteSave,
  NoteSaved,
  NotesPage,
  PairRequest,
  PairingCode,
  PerceiveAnalyzeRequest,
  PerceiveAnalyzeResponse,
  PerceiveCalibrationReloadRequest,
  PerceiveCalibrationReloadResponse,
  PerceiveConfigUpdateRequest,
  PerceiveConfigView,
  PerceiveDecisionsQuery,
  PerceiveDecisionsResponse,
  PerceiveFeedbackRequest,
  PerceiveFeedbackResponse,
  PerceiveGrammarResponse,
  PerceiveProbeResponse,
  PerceiveSummaryResponse,
  PinMessageReply,
  PluginLiveEvent,
  PluginsPage,
  PoliciesRequest,
  PoolView,
  PoolWrite,
  PoolsPage,
  ProbeExternalPluginResponse,
  ProposalReply,
  PickerChange,
  PickerPage,
  ProviderCreate,
  ProviderInstance,
  ProviderPatch,
  ProviderPreferences,
  ProviderWrite,
  ProviderRequest,
  ProvidersPage,
  ProviderTest,
  RegistryInstallReply,
  RegistryInstallRequest,
  RegistryUpdateRequest,
  CreateProvisionRunRequest,
  DeleteProvisionRunResponse,
  DestroyProvisionRunRequest,
  DestroyProvisionRunResponse,
  CloudVmActionResponse,
  CloudVmActivityRequest,
  CloudVmSleepRequest,
  CloudVmSnapshot,
  CloudVmWakeRequest,
  CloudVmsPage,
  CreateCloudVmRequest,
  DeleteCloudVmResponse,
  CloseScreenSessionResponse,
  CreateScreenSessionRequest,
  CreateScreenSessionResponse,
  ScreenControlActionRequest,
  ScreenControlActionResponse,
  ScreenSessionSnapshot,
  ScreenSessionsPage,
  ScreenSignalRequest,
  ScreenSignalResponse,
  ProvisionProgressEvent,
  ProvisionProvidersResponse,
  ProvisionRunSnapshot,
  ProvisionRunsPage,
  RenderProvisionRequest,
  RenderProvisionResponse,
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
  Reply,
  RoomContextEvent,
  RoomNotificationPage,
  RoomNotificationPatch,
  RoomNotificationsEvent,
  RoomStreamEvent,
  RoomTargetChange,
  RoomTargetPage,
  RunnerCode,
  RunnerMachine,
  RunnersPage,
  RunnerSession,
  ScheduledPage,
  SessionHead,
  SessionMoved,
  SessionSendResult,
  SessionSettings,
  SessionTranscript,
  SetNodeCardRequest,
  SetNodeLinkReply,
  SetNodeLinkRequest,
  SettingsChange,
  SetupPage,
  SignedLink,
  SwitchAction,
  SwitchPage,
  TalkRequest,
  TalkResult,
  TaskLiveEvent,
  TaskMessageRequest,
  TaskMessageResult,
  TaskPage,
  TaskPatch,
  TasksPage,
  TasksQuery,
  ThreadSteerReply,
  ThreadSteerRequest,
  TrackSessionReply,
  TrackSessionRequest,
  TrustedRequestersPage,
  UpdateExternalPluginRequest,
  WaitlistEntry,
  WakeConfigUpdate,
  WakeConfigView,
  WakeFitApplyRequest,
  WakeFitApplyResponse,
  WakeFitResponse,
  WakeReceiptsResponse,
  WakeSummaryResponse,
  WakeWindowQuery,
  WhatsAppLink,
  WhatsAppRequest,
  WhatsAppState,
  WhatsAppSwitched,
  TeammateImportRequest,
  TeammateImportResult,
} from "./types.ts";
import { isProvisionEventClosing } from "./types/provisioning.ts";
import { isTerminalMigrationPhase } from "./types/workspaceTransfer.ts";
import { needsSignIn, type AuthHandler } from "./sessionKeeper.ts";
import {
  LIVE_STREAM_V4,
  LOOKING_HEADER,
  PROVIDER_API_TOKEN_HEADER,
  SESSION_TASK_ROUTE,
  SSE_EVENTS,
  TASK_PATH,
  WORKSPACE_FINGERPRINT_HEADER,
  WORKSPACE_MIGRATION_SSE_EVENT,
  WORKSPACE_RESTORE_MACHINE_KEY_HEADER,
  WORKSPACE_TRANSFER_KEY_HEADER,
} from "./wire.ts";

export class ApiError extends Error {
  constructor(
    public readonly status: number,
    message: string,
    public readonly body?: unknown,
    public readonly code?: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

/** Machine-readable error code (`space_compute_denied`, `policy_in_use`, ...) returned by newer servers. */
export function apiErrorCode(err: unknown): string | undefined {
  return err instanceof ApiError ? err.code : undefined;
}

/** A route this server doesn't have yet (it is a phase behind the app). */
export function isMissingRoute(err: unknown): boolean {
  return err instanceof ApiError && (err.status === 404 || err.status === 405);
}

export interface ApiClientConfig {
  baseUrl: string;
  accessToken?: string | null;
  fetchImpl?: typeof fetch;
  /** The session to send and renew; without one, `accessToken` is sent as it is and a 401 is the caller's. */
  auth?: AuthHandler | null;
}

export interface FollowRoomLiveOptions {
  room: number;
  signal: AbortSignal;
  idleMs?: number;
  /** The first wait before reconnecting; it doubles with each failure in a row, up to `maxRetryMs`. */
  retryMs?: number;
  maxRetryMs?: number;
  onConnection?: (connected: boolean) => void;
  onStreamEvent?: (event: RoomStreamEvent) => void;
  onLegacyLive?: (live: Live | null) => void;
  onApprovals?: (event: ApprovalsEvent) => void;
  onRoomContext?: (event: RoomContextEvent) => void;
  onRoomNotifications?: (event: RoomNotificationsEvent) => void;
  onRooms?: (event: RoomsEvent) => void;
  onTaskLive?: (event: TaskLiveEvent) => void;
  onGoals?: (event: GoalsEvent) => void;
  onOnboardingChanged?: (event: OnboardingChangedEvent) => void;
  onPluginEvent?: (event: PluginLiveEvent) => void;
  onProvision?: (event: ProvisionProgressEvent) => void;
}

export interface FollowWorkspaceMigrationOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (event: WorkspaceMigrationEvent) => void;
  onConnection?: (connected: boolean) => void;
  onError?: (err: unknown) => void;
}

export interface FollowProvisionRunOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (event: ProvisionProgressEvent) => void;
  onConnection?: (connected: boolean) => void;
  onError?: (err: unknown) => void;
}

export interface FollowConnectionEventsOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (kind: ConnectionEventKind, event: ConnectionEvent) => void;
  onConnection?: (connected: boolean) => void;
}

export type QueryParams = Record<string, string | number | boolean | undefined | null>;

export function fileForSend(file: ChatFile): Required<ChatFile> {
  return {
    name: file.name,
    url: file.url,
    kind: file.kind,
    path: file.path ?? "",
  };
}

/** Complete typed HTTP + SSE v3 client aligned with `crates/opensecond-server/openapi.json`. */
const providerPath = (device: string, id: string) => `/api/providers/${encodeURIComponent(device)}/${encodeURIComponent(id)}`;

export class OpenSecondApiClient {
  private readonly baseUrl: string;
  private accessToken: string | null;
  private readonly auth: AuthHandler | null;
  private readonly fetchFn: typeof fetch;
  private readonly stateCache = new Map<number, { etag: string; state: OpenSecondState }>();
  /** The account sign-in token for Ember Lite, held in memory only and sent with each turn. */
  private liteToken: string | null = null;

  constructor(config: ApiClientConfig) {
    this.baseUrl = config.baseUrl.replace(/\/+$/, "");
    this.accessToken = config.accessToken ?? null;
    this.auth = config.auth ?? null;
    this.fetchFn = config.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  setLiteToken(token: string | null): void {
    this.liteToken = token;
  }

  getBaseUrl(): string {
    return this.baseUrl;
  }

  getAccessToken(): string | null {
    return this.auth ? this.auth.accessToken() : this.accessToken;
  }

  resolveUrl(path: string, query?: QueryParams): string {
    if (/^https?:\/\//i.test(path)) {
      return path;
    }
    const cleanPath = path.startsWith("/") ? path : `/${path}`;
    const u = new URL(`${this.baseUrl}${cleanPath}`);
    if (query) {
      for (const [k, v] of Object.entries(query)) {
        if (v !== undefined && v !== null) {
          u.searchParams.set(k, String(v));
        }
      }
    }
    return u.toString();
  }

  private headers(extra?: Record<string, string>, token = this.getAccessToken()): Record<string, string> {
    const out: Record<string, string> = { ...(extra ?? {}) };
    if (token) {
      out.Authorization = `Bearer ${token}`;
    }
    return out;
  }

  /**
   * After a 401: renews the session when the server asked for a sign-in (`signIn: true`) and there is a session to
   * renew. True when the request should go again with the new token.
   */
  private async renewAfter(res: Response, sentToken: string | null): Promise<boolean> {
    if (res.status !== 401 || !this.auth) return false;
    const body: unknown = await res
      .clone()
      .json()
      .catch(() => undefined);
    if (!needsSignIn(body)) return false;
    return this.auth.renew(sentToken);
  }

  private async request(path: string, init: RequestInit & { query?: QueryParams; timeoutMs?: number } = {}): Promise<Response> {
    const { query, timeoutMs = 20_000, signal: externalSignal, headers: extraHeaders, ...rest } = init;
    const send = async (): Promise<{ res: Response; token: string | null }> => {
      const controller = new AbortController();
      const abort = () => controller.abort();
      externalSignal?.addEventListener("abort", abort, { once: true });
      const timer = timeoutMs > 0 ? setTimeout(abort, timeoutMs) : undefined;
      const token = this.getAccessToken();
      try {
        const res = await this.fetchFn(this.resolveUrl(path, query), {
          ...rest,
          headers: this.headers(extraHeaders as Record<string, string> | undefined, token),
          signal: controller.signal,
        });
        return { res, token };
      } finally {
        if (timer !== undefined) clearTimeout(timer);
        externalSignal?.removeEventListener("abort", abort);
      }
    };
    const first = await send();
    // The sign-in routes answer 401 for themselves; anything else gets one retry on a renewed session.
    if (path.startsWith("/api/auth/") || externalSignal?.aborted || !(await this.renewAfter(first.res, first.token))) {
      return first.res;
    }
    return (await send()).res;
  }

  private async readError(res: Response): Promise<ApiError> {
    let detail = `HTTP ${res.status}`;
    let parsed: unknown;
    let code: string | undefined;
    try {
      parsed = await res.json();
      if (parsed && typeof parsed === "object") {
        if ("error" in parsed && typeof (parsed as { error?: unknown }).error === "string") {
          const msg = (parsed as { error: string }).error;
          if (msg) detail = msg;
        }
        if ("code" in parsed && typeof (parsed as { code?: unknown }).code === "string") {
          const rawCode = (parsed as { code: string }).code;
          if (rawCode) code = rawCode;
        }
      }
    } catch {
      // Keep status line when body is not JSON
    }
    return new ApiError(res.status, detail, parsed, code);
  }

  private async jsonRequest<T>(path: string, init: RequestInit & { query?: QueryParams; timeoutMs?: number } = {}): Promise<T> {
    const hasJsonBody = typeof init.body === "string";
    const res = await this.request(path, {
      ...init,
      headers: {
        Accept: "application/json",
        ...(hasJsonBody ? { "Content-Type": "application/json" } : {}),
        ...(init.headers as Record<string, string> | undefined),
      },
    });
    if (!res.ok) {
      throw await this.readError(res);
    }
    if (res.status === 204) {
      return undefined as T;
    }
    return (await res.json()) as T;
  }

  private get<T>(path: string, query?: QueryParams, options?: { signal?: AbortSignal; timeoutMs?: number }): Promise<T> {
    return this.jsonRequest<T>(path, { method: "GET", query, signal: options?.signal, timeoutMs: options?.timeoutMs });
  }

  private post<T>(path: string, body?: unknown, options?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }): Promise<T> {
    return this.jsonRequest<T>(path, {
      method: "POST",
      query: options?.query,
      signal: options?.signal,
      timeoutMs: options?.timeoutMs,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
  }

  private put<T>(path: string, body?: unknown, options?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }): Promise<T> {
    return this.jsonRequest<T>(path, {
      method: "PUT",
      query: options?.query,
      signal: options?.signal,
      timeoutMs: options?.timeoutMs,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
  }

  private patch<T>(path: string, body?: unknown, options?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }): Promise<T> {
    return this.jsonRequest<T>(path, {
      method: "PATCH",
      query: options?.query,
      signal: options?.signal,
      timeoutMs: options?.timeoutMs,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
  }

  private del<T>(path: string, query?: QueryParams, options?: { signal?: AbortSignal; timeoutMs?: number }): Promise<T> {
    return this.jsonRequest<T>(path, { method: "DELETE", query, signal: options?.signal, timeoutMs: options?.timeoutMs });
  }

  // ---------------------------------------------------------------------------
  // Health, Auth, Pairing, Setup
  // ---------------------------------------------------------------------------

  health(signal?: AbortSignal): Promise<HealthResponse> {
    return this.get<HealthResponse>("/health", undefined, { signal, timeoutMs: 5_000 });
  }

  linkStatement(req: LinkStatementRequest): Promise<SignedLink> {
    return this.post<SignedLink>("/api/connect/link-statement", req);
  }

  authStatus(): Promise<AuthStatus> {
    return this.get<AuthStatus>("/api/auth/status");
  }

  pair(req: PairRequest): Promise<AuthReply> {
    return this.post<AuthReply>("/api/auth/pair", req);
  }

  mintPairingCode(): Promise<PairingCode> {
    return this.post<PairingCode>("/api/auth/pair/new", {});
  }

  getSetup(signal?: AbortSignal): Promise<SetupPage> {
    return this.get<SetupPage>("/api/setup", undefined, { signal });
  }

  // ---------------------------------------------------------------------------
  // State, Live SSE v3 & Theme
  // ---------------------------------------------------------------------------

  async getState(options?: {
    room?: number;
    etag?: string;
    looking?: boolean;
    signal?: AbortSignal;
  }): Promise<{ notModified: true; etag: string | null } | { notModified: false; etag: string | null; state: OpenSecondState }> {
    const reqHeaders: Record<string, string> = { Accept: "application/json" };
    if (options?.etag) reqHeaders["If-None-Match"] = options.etag;
    if (options?.looking) reqHeaders[LOOKING_HEADER] = String(options.room ?? 1);

    const res = await this.request("/api/state", {
      method: "GET",
      query: { room: options?.room },
      headers: reqHeaders,
      signal: options?.signal,
      timeoutMs: 30_000,
    });
    const etag = res.headers.get("ETag");
    if (res.status === 304) return { notModified: true, etag };
    if (!res.ok) throw await this.readError(res);
    const state = (await res.json()) as OpenSecondState;
    if (etag) {
      this.stateCache.set(state.room ?? options?.room ?? 1, { etag, state });
    }
    return { notModified: false, etag, state };
  }

  async getStateCached(room: number, looking: boolean, signal?: AbortSignal): Promise<OpenSecondState> {
    const cached = this.stateCache.get(room);
    const res = await this.getState({ room, etag: cached?.etag, looking, signal });
    if (res.notModified && cached) {
      return cached.state;
    }
    if (!res.notModified) {
      return res.state;
    }
    throw new ApiError(304, "State not modified without cache entry");
  }

  resetStateCache(): void {
    this.stateCache.clear();
  }

  getTheme(): Promise<ThemePage> {
    return this.get<ThemePage>("/api/theme");
  }

  getPlugins(signal?: AbortSignal): Promise<PluginsPage> {
    return this.get<PluginsPage>("/api/plugins", undefined, signal ? { signal } : undefined);
  }

  getFocusState(room = 1, signal?: AbortSignal): Promise<FocusRoomStateResponse> {
    return this.get<FocusRoomStateResponse>("/api/plugins/focus/state", { room }, signal ? { signal } : undefined);
  }

  getFocusSummary(signal?: AbortSignal): Promise<FocusSummaryResponse> {
    return this.get<FocusSummaryResponse>("/api/plugins/focus/summary", undefined, signal ? { signal } : undefined);
  }

  mutateFocusFrame(request: FocusFrameActionRequest): Promise<FocusRoomStateResponse> {
    return this.post<FocusRoomStateResponse>("/api/plugins/focus/frames", request);
  }

  mutateFocusStep(request: FocusStepMutationRequest): Promise<FocusRoomStateResponse> {
    return this.post<FocusRoomStateResponse>("/api/plugins/focus/steps", request);
  }

  /** Turns Focus on or off; answers with its reading status. */
  setFocusConfig(update: FocusConfigUpdate): Promise<FocusConfigView> {
    return this.put<FocusConfigView>("/api/plugins/focus/config", update);
  }

  /** What stays on this computer: local-only chats, sources and rooms. A server a release behind answers 404. */
  getIntakePrivacy(signal?: AbortSignal): Promise<IntakePrivacyConfig> {
    return this.get<IntakePrivacyConfig>("/api/privacy/intake", undefined, signal ? { signal } : undefined);
  }

  /** Replaces the fields given (the rest stay as saved) and answers with the whole list. */
  setIntakePrivacy(update: IntakePrivacyUpdate): Promise<IntakePrivacyConfig> {
    return this.put<IntakePrivacyConfig>("/api/privacy/intake", update);
  }

  /** How the built-in services (Focus, Memory, Guided Setup) run. */
  getBuiltinAi(): Promise<BuiltinAiView> {
    return this.get<BuiltinAiView>("/api/settings/builtin-ai");
  }

  setBuiltinAi(update: BuiltinAiUpdate): Promise<BuiltinAiView> {
    return this.put<BuiltinAiView>("/api/settings/builtin-ai", update);
  }

  /** Tests `update` when given (unsaved values), else the saved setting. */
  testBuiltinAi(update?: BuiltinAiUpdate): Promise<BuiltinAiTestResult> {
    return this.post<BuiltinAiTestResult>("/api/settings/builtin-ai/test", update, { timeoutMs: 45_000 });
  }

  /** Hands the hut the account sign-in token for Ember Lite (`null` on sign-out); the hut keeps it in memory. */
  putLiteToken(token: string | null): Promise<{ signedIn: boolean }> {
    return this.put<{ signedIn: boolean }>("/api/account/lite-token", { token });
  }

  startEngineSetup(machine: string, input: SetupEngine | EngineSetupRequest): Promise<EngineSetupJob> {
    const body = typeof input === "string" ? { engine: input } : input;
    return this.post<EngineSetupJob>(`/api/runners/${encodeURIComponent(machine)}/setup-engine`, body);
  }

  getEngineSetup(machine: string, jobId: string, signal?: AbortSignal): Promise<EngineSetupJob> {
    return this.get<EngineSetupJob>(
      `/api/runners/${encodeURIComponent(machine)}/setup-engine/${encodeURIComponent(jobId)}`,
      undefined,
      signal ? { signal } : undefined,
    );
  }

  getBriefingsSummary(signal?: AbortSignal): Promise<BriefingsSummaryResponse> {
    return this.get<BriefingsSummaryResponse>("/api/plugins/briefings/summary", undefined, signal ? { signal } : undefined);
  }

  updateBriefingsConfig(request: BriefingsConfigUpdateRequest): Promise<BriefingsConfigView> {
    return this.post<BriefingsConfigView>("/api/plugins/briefings/config", request);
  }

  generateBriefingsDigest(request: BriefingsDigestGenerateRequest): Promise<BriefingsDigestResponse> {
    return this.post<BriefingsDigestResponse>("/api/plugins/briefings/digests", request);
  }

  getMemorySummary(signal?: AbortSignal): Promise<MemorySummaryResponse> {
    return this.get<MemorySummaryResponse>("/api/plugins/memory/summary", undefined, signal ? { signal } : undefined);
  }

  getMemoryProfile(params?: MemoryProfileQuery, signal?: AbortSignal): Promise<MemoryProfileResponse> {
    return this.get<MemoryProfileResponse>("/api/plugins/memory/profile", params && { ...params }, signal && { signal });
  }

  updateMemoryConfig(request: MemoryConfigUpdateRequest): Promise<MemoryConfigView> {
    return this.post<MemoryConfigView>("/api/plugins/memory/config", request);
  }

  searchMemoryRecall(request: MemoryRecallSearchRequest, signal?: AbortSignal): Promise<MemoryRecallSearchResponse> {
    return this.post<MemoryRecallSearchResponse>("/api/plugins/memory/search", request, signal && { signal });
  }

  mutateMemoryCue(request: MemoryCueActionRequest): Promise<MemorySummaryResponse> {
    return this.post<MemorySummaryResponse>("/api/plugins/memory/cues", request);
  }

  getMemoryObservations(query?: MemoryObservationsQuery, signal?: AbortSignal): Promise<MemoryObservationsResponse> {
    return this.get<MemoryObservationsResponse>("/api/plugins/memory/observations", query && { ...query }, signal && { signal });
  }

  getMemoryGrounding(query?: MemoryGroundingQuery, signal?: AbortSignal): Promise<MemoryGroundingResponse> {
    return this.get<MemoryGroundingResponse>("/api/plugins/memory/grounding", query && { ...query }, signal && { signal });
  }

  getMemoryRevisions(query?: MemoryRevisionsQuery, signal?: AbortSignal): Promise<MemoryRevisionsResponse> {
    return this.get<MemoryRevisionsResponse>("/api/plugins/memory/revisions", query && { ...query }, signal && { signal });
  }

  resolveMemoryConflict(request: MemoryConflictResolveRequest): Promise<MemoryRevisionReceiptView> {
    return this.post<MemoryRevisionReceiptView>("/api/plugins/memory/conflicts/resolve", request);
  }

  getMemoryGraph(query?: MemoryGraphQuery, signal?: AbortSignal): Promise<MemoryGraphResponse> {
    return this.get<MemoryGraphResponse>("/api/plugins/memory/graph", query && { ...query }, signal && { signal });
  }

  upsertMemoryGraphLink(request: MemoryGraphLinkRequest): Promise<MemoryConceptLinkView> {
    return this.post<MemoryConceptLinkView>("/api/plugins/memory/graph/links", request);
  }

  getMemoryRetention(query?: MemoryRetentionQuery, signal?: AbortSignal): Promise<MemoryRetentionResponse> {
    return this.get<MemoryRetentionResponse>("/api/plugins/memory/retention", query && { ...query }, signal && { signal });
  }

  reviewMemoryRetention(itemId: string, request: MemoryRetentionReviewRequest): Promise<MemoryRetentionReviewResponse> {
    return this.post<MemoryRetentionReviewResponse>(`/api/plugins/memory/retention/${encodeURIComponent(itemId)}/review`, request);
  }

  getHealthPluginSummary(signal?: AbortSignal): Promise<HealthPluginSummaryResponse> {
    return this.get<HealthPluginSummaryResponse>("/api/plugins/health/summary", undefined, signal ? { signal } : undefined);
  }

  updateHealthPluginConfig(request: HealthConfigUpdateRequest): Promise<HealthConfigView> {
    return this.post<HealthConfigView>("/api/plugins/health/config", request);
  }

  getDarkPluginSummary(signal?: AbortSignal): Promise<DarkSummaryResponse> {
    return this.get<DarkSummaryResponse>("/api/plugins/dark/summary", undefined, signal ? { signal } : undefined);
  }

  updateDarkPluginConfig(request: DarkConfigUpdateRequest): Promise<DarkConfigView> {
    return this.post<DarkConfigView>("/api/plugins/dark/config", request);
  }

  /** Developer mode's Lab: the gates' receipts in the window (`GET /api/lab/trace`). */
  getLabTrace(query: LabTraceQuery = {}, signal?: AbortSignal): Promise<LabTrace> {
    return this.get<LabTrace>("/api/lab/trace", { ...query }, signal && { signal });
  }

  labelLabReceipt(request: LabLabelRequest): Promise<LabLabel> {
    return this.post<LabLabel>("/api/lab/labels", request);
  }

  getLabScoreboard(days?: number, signal?: AbortSignal): Promise<LabScoreboard> {
    return this.get<LabScoreboard>("/api/lab/scoreboard", { days }, signal && { signal });
  }

  /** Re-decides the window under candidate thresholds; nothing live changes. */
  replayLab(request: LabReplayRequest): Promise<LabReplay> {
    return this.post<LabReplay>("/api/lab/replay", request);
  }

  getPerceivePluginSummary(signal?: AbortSignal): Promise<PerceiveSummaryResponse> {
    return this.get<PerceiveSummaryResponse>("/api/plugins/perceive/summary", undefined, signal && { signal });
  }

  updatePerceivePluginConfig(request: PerceiveConfigUpdateRequest): Promise<PerceiveConfigView> {
    return this.post<PerceiveConfigView>("/api/plugins/perceive/config", request);
  }

  probePerceivePlugin(signal?: AbortSignal): Promise<PerceiveProbeResponse> {
    return this.get<PerceiveProbeResponse>("/api/plugins/perceive/probe", undefined, signal && { signal });
  }

  reloadPerceiveCalibration(request: PerceiveCalibrationReloadRequest = {}): Promise<PerceiveCalibrationReloadResponse> {
    return this.post<PerceiveCalibrationReloadResponse>("/api/plugins/perceive/calibration/reload", request);
  }

  getPerceiveDecisions(query?: PerceiveDecisionsQuery, signal?: AbortSignal): Promise<PerceiveDecisionsResponse> {
    return this.get<PerceiveDecisionsResponse>("/api/plugins/perceive/decisions", query && { ...query }, signal && { signal });
  }

  analyzePerceive(request: PerceiveAnalyzeRequest): Promise<PerceiveAnalyzeResponse> {
    return this.post<PerceiveAnalyzeResponse>("/api/plugins/perceive/analyze", request);
  }

  submitPerceiveFeedback(request: PerceiveFeedbackRequest): Promise<PerceiveFeedbackResponse> {
    return this.post<PerceiveFeedbackResponse>("/api/plugins/perceive/feedback", request);
  }

  getPerceiveGrammar(signal?: AbortSignal): Promise<PerceiveGrammarResponse> {
    return this.get<PerceiveGrammarResponse>("/api/plugins/perceive/grammar", undefined, signal && { signal });
  }

  getWakeSummary(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeSummaryResponse> {
    return this.get<WakeSummaryResponse>("/api/plugins/wake/summary", query && { ...query }, signal && { signal });
  }

  getWakeReceipts(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeReceiptsResponse> {
    return this.get<WakeReceiptsResponse>("/api/plugins/wake/receipts", query && { ...query }, signal && { signal });
  }

  getWakeFit(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeFitResponse> {
    return this.get<WakeFitResponse>("/api/plugins/wake/fit", query && { ...query }, signal && { signal });
  }

  applyWakeFit(request: WakeFitApplyRequest = {}): Promise<WakeFitApplyResponse> {
    return this.post<WakeFitApplyResponse>("/api/plugins/wake/fit/apply", request);
  }

  updateWakeConfig(request: WakeConfigUpdate): Promise<WakeConfigView> {
    return this.post<WakeConfigView>("/api/plugins/wake/config", request);
  }

  getJisrPluginStatus(signal?: AbortSignal): Promise<JisrStatusResponse> {
    return this.get<JisrStatusResponse>("/api/plugins/jisr/status", undefined, signal && { signal });
  }

  updateJisrPluginConfig(request: JisrConfigUpdateRequest): Promise<JisrConfigView> {
    return this.post<JisrConfigView>("/api/plugins/jisr/config", request);
  }

  getExternalPlugins(signal?: AbortSignal): Promise<ExternalPluginsPage> {
    return this.get<ExternalPluginsPage>("/api/plugins/external", undefined, signal && { signal });
  }

  installExternalPlugin(request: InstallExternalPluginRequest): Promise<InstallExternalPluginResponse> {
    return this.post<InstallExternalPluginResponse>("/api/plugins/external/install", request);
  }

  approveExternalPlugin(id: string, request: ApproveExternalPluginRequest = {}): Promise<ExternalPluginRecord> {
    return this.post<ExternalPluginRecord>(`/api/plugins/external/${encodeURIComponent(id)}/approve`, request);
  }

  updateExternalPlugin(id: string, request: UpdateExternalPluginRequest): Promise<ExternalPluginRecord> {
    return this.patch<ExternalPluginRecord>(`/api/plugins/external/${encodeURIComponent(id)}`, request);
  }

  probeExternalPlugin(id: string): Promise<ProbeExternalPluginResponse> {
    return this.post<ProbeExternalPluginResponse>(`/api/plugins/external/${encodeURIComponent(id)}/probe`);
  }

  deleteExternalPlugin(id: string): Promise<DeleteExternalPluginResponse> {
    return this.del<DeleteExternalPluginResponse>(`/api/plugins/external/${encodeURIComponent(id)}`);
  }

  proxyExternalPlugin(id: string, request: ExternalPluginProxyRequest): Promise<ExternalPluginProxyResponse> {
    return this.post<ExternalPluginProxyResponse>(`/api/plugins/external/${encodeURIComponent(id)}/proxy`, request);
  }

  postTheme(change: ThemeChange): Promise<ThemePage> {
    return this.post<ThemePage>("/api/theme", change);
  }

  async followRoomLive(options: FollowRoomLiveOptions): Promise<void> {
    const { room, signal } = options;
    const retryMs = options.retryMs ?? 2_000;
    const maxRetryMs = options.maxRetryMs ?? 60_000;
    const idleMs = options.idleMs ?? 45_000;
    let failures = 0;
    let retriedRenewal = false;

    while (!signal.aborted) {
      let connected = false;
      let renewed = false;
      const idleController = new AbortController();
      const abortIdle = () => idleController.abort();
      signal.addEventListener("abort", abortIdle);
      let idleTimer: ReturnType<typeof setTimeout> | undefined;

      const resetIdle = () => {
        clearTimeout(idleTimer);
        idleTimer = setTimeout(abortIdle, idleMs);
      };

      try {
        resetIdle();
        const token = this.getAccessToken();
        const res = await this.fetchFn(this.resolveUrl("/api/live", { room, v: LIVE_STREAM_V4 }), {
          headers: this.headers({ Accept: "text/event-stream" }, token),
          signal: idleController.signal,
        });
        if (!res.ok || !res.body) {
          clearTimeout(idleTimer); // a renewal may take longer than the stream's idle limit
          renewed = await this.renewAfter(res, token);
          throw await this.readError(res);
        }

        for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
          if (!connected) {
            connected = true;
            failures = 0;
            retriedRenewal = false;
            options.onConnection?.(true);
          }
          if (msg.event === SSE_EVENTS.APPROVALS) {
            try {
              const evt = JSON.parse(msg.data) as ApprovalsEvent;
              if (typeof evt.id === "number") options.onApprovals?.(evt);
            } catch {
              // Ignore malformed approval event
            }
            continue;
          }
          if (msg.event === SSE_EVENTS.ROOM_NOTIFICATIONS) {
            const evt = decodeRoomNotificationsEvent(msg.data);
            if (evt) options.onRoomNotifications?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.ROOM_CONTEXT) {
            const evt = decodeRoomContextEvent(msg.data);
            if (evt) options.onRoomContext?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.ROOMS) {
            const evt = decodeRoomsEvent(msg.data);
            if (evt) options.onRooms?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.TASK_LIVE) {
            const evt = decodeTaskLiveEvent(msg.data);
            if (evt) options.onTaskLive?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.GOALS) {
            const evt = decodeGoalsEvent(msg.data);
            if (evt) options.onGoals?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.ONBOARDING_CHANGED) {
            const evt = decodeOnboardingChangedEvent(msg.data);
            if (evt) options.onOnboardingChanged?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.PLUGIN_EVENT) {
            const evt = decodePluginLiveEvent(msg.data);
            if (evt) options.onPluginEvent?.(evt);
            continue;
          }
          if (msg.event === SSE_EVENTS.PROVISION) {
            const evt = decodeProvisionProgressEvent(msg.data);
            if (evt) options.onProvision?.(evt);
            continue;
          }
          const decoded = decodeRoomStreamEvent(msg.event, msg.data);
          if (decoded) {
            options.onStreamEvent?.(decoded);
            continue;
          }
          if (msg.event === "message") {
            try {
              options.onLegacyLive?.(JSON.parse(msg.data) as Live | null);
            } catch {
              // Ignore malformed legacy frame
            }
          }
        }
      } catch {
        // Reconnect after retry delay unless aborted
      } finally {
        clearTimeout(idleTimer);
        signal.removeEventListener("abort", abortIdle);
        idleController.abort();
      }

      if (connected) options.onConnection?.(false);
      if (signal.aborted) return;
      // Signed out: nothing to follow until the device is paired again.
      if (this.auth?.isSignedOut()) return;
      // A renewed session goes again at once (once in a row); failures in a row wait longer each time.
      if (renewed && !retriedRenewal) {
        retriedRenewal = true;
        continue;
      }
      retriedRenewal = false;
      failures += 1;
      const waitMs = Math.min(retryMs * 2 ** Math.min(failures - 1, 16), maxRetryMs);

      await new Promise<void>((resolve) => {
        const timer = setTimeout(done, waitMs);
        signal.addEventListener("abort", done, { once: true });
        function done() {
          clearTimeout(timer);
          signal.removeEventListener("abort", done);
          resolve();
        }
      });
    }
  }

  // ---------------------------------------------------------------------------
  // Chat, History, Quoting, Pinning, Queue, Nodes, Traces
  // ---------------------------------------------------------------------------

  history(room: number, page: { before: number } | { after: number }, signal?: AbortSignal): Promise<ChatPage> {
    return this.get<ChatPage>("/api/history", { room, ...page }, { signal, timeoutMs: 30_000 });
  }

  postTalk(body: TalkRequest): Promise<TalkResult> {
    return this.jsonRequest<TalkResult>("/api/talk", {
      method: "POST",
      timeoutMs: 30_000,
      body: JSON.stringify({ ...body, files: body.files.map(fileForSend) }),
      ...(this.liteToken ? { headers: { "X-Ember-Lite-Token": this.liteToken } } : {}),
    });
  }

  steerThread(roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> {
    return this.post<ThreadSteerReply>(
      `/api/rooms/${roomId}/steer`,
      { ...request, files: request.files.map(fileForSend) },
      { timeoutMs: 30_000 },
    );
  }

  branchMessage(messageId: number, request: BranchTaskRequest): Promise<BranchTaskReply> {
    return this.post<BranchTaskReply>(`/api/messages/${messageId}/branch`, request, { timeoutMs: 30_000 });
  }

  /** Starts (`start`) or sets aside (`dismiss`) a task the assistant proposed in a room. */
  settleProposal(roomId: number, proposalId: number, action: "start" | "dismiss"): Promise<ProposalReply> {
    return this.post<ProposalReply>(`/api/rooms/${roomId}/proposals/${proposalId}/${action}`, {}, { timeoutMs: 30_000 });
  }

  pinMessage(messageId: number): Promise<PinMessageReply> {
    return this.post<PinMessageReply>(`/api/messages/${messageId}/pin`, {});
  }

  unpinMessage(messageId: number): Promise<PinMessageReply> {
    return this.del<PinMessageReply>(`/api/messages/${messageId}/pin`);
  }

  markSeen(room: number): Promise<Reply> {
    return this.post<Reply>("/api/seen", { room });
  }

  messageTrace(messageId: number, signal?: AbortSignal): Promise<MessageTrace> {
    return this.get<MessageTrace>(`/api/messages/${messageId}/trace`, undefined, { signal });
  }

  roomCard(room: number): Promise<NodeCardResponse> {
    return this.get<NodeCardResponse>(`/api/rooms/${room}/card`);
  }

  setRoomCard(room: number, request: SetNodeCardRequest): Promise<NodeCard> {
    return this.put<NodeCard>(`/api/rooms/${room}/card`, request);
  }

  roomLinks(room: number): Promise<NodeLinksResponse> {
    return this.get<NodeLinksResponse>(`/api/rooms/${room}/links`);
  }

  setRoomLink(room: number, request: SetNodeLinkRequest): Promise<SetNodeLinkReply> {
    return this.post<SetNodeLinkReply>(`/api/rooms/${room}/links`, request);
  }

  dropRoomLink(room: number, linkId: number): Promise<DropNodeLinkReply> {
    return this.del<DropNodeLinkReply>(`/api/rooms/${room}/links/${linkId}`);
  }

  // ---------------------------------------------------------------------------
  // Channels, rosters, stars and external connections (ADR 0045). A server a phase behind answers 404 here:
  // `isMissingRoute` tells the apps to say so instead of failing quietly.
  // ---------------------------------------------------------------------------

  /** Makes a `#` public or `🔒` private Channel with its first Agents and their modes. */
  createChannel(request: NewChannel): Promise<ScopeView> {
    return this.post<ScopeView>("/api/channels", request);
  }

  /** A room as a Scope: its visibility, roster, star and external connections. */
  roomScope(room: number, signal?: AbortSignal): Promise<ScopeView> {
    return this.get<ScopeView>(`/api/rooms/${room}/scope`, undefined, { signal });
  }

  /** Replaces a Scope's whole roster of Agents and their modes (and, with `visibility`, makes it `#` or `🔒`). */
  setRoomAgents(room: number, change: RosterChange): Promise<ScopeView> {
    return this.put<ScopeView>(`/api/rooms/${room}/agents`, change);
  }

  /** Replaces a Scope's roster with strict Space and principal isolation (`PUT /api/rooms/{id}/roster`). */
  setRoomRoster(room: number, change: RosterChange): Promise<ScopeView> {
    return this.put<ScopeView>(`/api/rooms/${room}/roster`, change);
  }

  /** Invites an Agent into a bounded Thread or Task as an isolated `thread_guest` (`POST /api/rooms/{id}/guests`). */
  inviteRoomGuest(room: number, request: NewThreadGuest): Promise<ScopeView> {
    return this.post<ScopeView>(`/api/rooms/${room}/guests`, request);
  }

  /** Stars (or unstars) a Scope for the person. */
  starRoom(room: number, starred: boolean): Promise<ScopeView> {
    return starred ? this.put<ScopeView>(`/api/rooms/${room}/star`, {}) : this.del<ScopeView>(`/api/rooms/${room}/star`);
  }

  /** Lets someone from outside the Space into a Scope: a guest in a Thread or a Task, or a member of a Channel. */
  addExternalConnection(room: number, request: NewExternalConnection): Promise<ScopeView> {
    return this.post<ScopeView>(`/api/rooms/${room}/external`, request);
  }

  /** Takes an external connection back. */
  removeExternalConnection(id: number): Promise<Reply> {
    return this.del<Reply>(`/api/external/${id}`);
  }

  /** Permanently deletes a channel and its bounded child task threads (`DELETE /api/rooms/{id}`). */
  deleteRoom(room: number): Promise<Reply> {
    return this.del<Reply>(`/api/rooms/${room}`);
  }

  // ---------------------------------------------------------------------------
  // Files, Uploads, Voice Transcription, HTML Reports
  // ---------------------------------------------------------------------------

  async uploadFile(data: Blob | Uint8Array | ArrayBuffer, name: string, contentType = "application/octet-stream"): Promise<ChatFile> {
    const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
    const res = await this.request("/api/uploads", {
      method: "POST",
      query: { name },
      headers: {
        Accept: "application/json",
        "Content-Type": contentType,
      },
      body: body as BodyInit,
      timeoutMs: 600_000,
    });
    if (!res.ok) throw await this.readError(res);
    const reply = (await res.json()) as { ok?: boolean; file?: ChatFile };
    if (!reply.file) throw new ApiError(200, "Upload not stored");
    return reply.file;
  }

  async transcribeAudio(data: Blob | Uint8Array | ArrayBuffer, name: string, words: string[] = []): Promise<string> {
    const MAX_AUDIO_BYTES = 25 * 1024 * 1024;
    const size = data instanceof Blob ? data.size : data.byteLength;
    if (size > MAX_AUDIO_BYTES) {
      throw new Error("Voice recording exceeds the 25 MB limit.");
    }

    const lower = name.toLowerCase();
    const inferredMime = lower.endsWith(".wav")
      ? "audio/wav"
      : lower.endsWith(".mp3")
        ? "audio/mpeg"
        : lower.endsWith(".m4a")
          ? "audio/mp4"
          : lower.endsWith(".ogg")
            ? "audio/ogg"
            : "audio/webm";
    const contentType = data instanceof Blob && data.type ? data.type : inferredMime;
    const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
    const res = await this.request("/api/transcribe", {
      method: "POST",
      query: { name, ...(words.length > 0 ? { words: words.join(", ") } : {}) },
      headers: {
        Accept: "application/json",
        "Content-Type": contentType,
      },
      body: body as BodyInit,
      timeoutMs: 60_000,
    });
    if (!res.ok) throw await this.readError(res);
    const reply = (await res.json()) as { text?: string };
    return reply.text ?? "";
  }

  async fetchBytes(path: string, signal?: AbortSignal): Promise<ArrayBuffer> {
    const res = await this.request(path, { method: "GET", signal, timeoutMs: 60_000 });
    if (!res.ok) throw await this.readError(res);
    return res.arrayBuffer();
  }

  async fetchText(path: string, signal?: AbortSignal): Promise<string> {
    const res = await this.request(path, { method: "GET", signal, timeoutMs: 60_000 });
    if (!res.ok) throw await this.readError(res);
    return res.text();
  }

  // ---------------------------------------------------------------------------
  // Runtime, Models, Accounts, Switches, Settings
  // ---------------------------------------------------------------------------

  applySettings(change: SettingsChange): Promise<Reply & OpenSecondState> {
    return this.post<Reply & OpenSecondState>("/api/settings", change, { timeoutMs: 30_000 });
  }

  getEmberName(signal?: AbortSignal): Promise<EmberName> {
    return this.get<EmberName>("/api/ember/name", undefined, { signal });
  }

  renameEmber(name: string | null): Promise<EmberNameReply> {
    return this.post<EmberNameReply>("/api/ember/name", { name });
  }

  getRoomTarget(room: number, signal?: AbortSignal): Promise<RoomTargetPage> {
    return this.get<RoomTargetPage>(`/api/rooms/${room}/target`, undefined, { signal });
  }

  setRoomTarget(room: number, change: RoomTargetChange): Promise<RoomTargetPage> {
    return this.post<RoomTargetPage>(`/api/rooms/${room}/target`, change);
  }

  getRoomNotifications(room: number, signal?: AbortSignal): Promise<RoomNotificationPage> {
    return this.get<RoomNotificationPage>(`/api/rooms/${room}/notifications`, undefined, { signal });
  }

  patchRoomNotifications(room: number, patch: RoomNotificationPatch): Promise<RoomNotificationPage> {
    return this.patch<RoomNotificationPage>(`/api/rooms/${room}/notifications`, patch);
  }

  getFacts(queryOrSignal?: { spaceId?: number } | AbortSignal, maybeSignal?: AbortSignal): Promise<FactsPage> {
    const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
    const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
    return this.get<FactsPage>(
      "/api/facts",
      query?.spaceId !== undefined ? { spaceId: query.spaceId } : undefined,
      signal ? { signal } : undefined,
    );
  }

  getSwitches(signal?: AbortSignal): Promise<SwitchPage> {
    return this.get<SwitchPage>("/api/switches", undefined, { signal });
  }

  setSwitch(action: SwitchAction): Promise<SwitchPage> {
    return this.post<SwitchPage>("/api/switches", action, { timeoutMs: 30_000 });
  }

  getEnvironments(signal?: AbortSignal): Promise<EnvironmentsPage> {
    return this.get<EnvironmentsPage>("/api/environments", undefined, { signal, timeoutMs: 30_000 });
  }

  checkEnvironment(id: string, kind: string): Promise<EnvironmentsPage> {
    return this.post<EnvironmentsPage>("/api/environments/check", { id, kind }, { timeoutMs: 60_000 });
  }

  chromeAction(action: ChromeAction): Promise<ChromeReply> {
    return this.post<ChromeReply>("/api/chrome", action);
  }

  getMacStatus(signal?: AbortSignal): Promise<MacStatus> {
    return this.get<MacStatus>("/api/mac", undefined, { signal, timeoutMs: 10_000 });
  }

  lockMac(): Promise<Reply> {
    return this.post<Reply>("/api/mac/lock", {}, { timeoutMs: 15_000 });
  }

  getWhatsApp(signal?: AbortSignal): Promise<WhatsAppState> {
    return this.get<WhatsAppState>("/api/whatsapp", undefined, { signal });
  }

  whatsappAction(request: WhatsAppRequest): Promise<WhatsAppLink | WhatsAppSwitched | WhatsAppState> {
    return this.post<WhatsAppLink | WhatsAppSwitched | WhatsAppState>("/api/whatsapp", request, { timeoutMs: 30_000 });
  }

  // ---------------------------------------------------------------------------
  // Tasks & Saved Views (Phase 3 ready)
  // ---------------------------------------------------------------------------

  async listTasks(query: TasksQuery = {}): Promise<Issue[]> {
    const page = await this.get<TasksPage>("/api/tasks", {
      q: query.q ?? "",
      limit: query.limit,
      project: query.project,
      closed: query.closed ? 1 : undefined,
      archived: query.archived ? 1 : undefined,
      area: query.area,
      status: query.status?.join(","),
      owner: query.owner,
      spaceId: query.spaceId,
      channelId: query.channelId,
    });
    return page.tasks;
  }

  createTask(request: NewTaskRequest): Promise<NewTaskReply> {
    return this.post<NewTaskReply>("/api/tasks", request);
  }

  patchTask(id: number, patch: TaskPatch): Promise<Issue> {
    return this.patch<Issue>(`${TASK_PATH}${id}`, patch);
  }

  getTask(id: number, signal?: AbortSignal): Promise<TaskPage> {
    return this.get<TaskPage>(`/api/tasks/${id}`, undefined, { signal });
  }

  renameTask(id: number, title: string): Promise<Issue> {
    return this.patch<Issue>(`${TASK_PATH}${id}`, { title });
  }

  // ---------------------------------------------------------------------------
  // Goals Compass (`/api/goals`)
  // ---------------------------------------------------------------------------

  getGoalsCompass(signal?: AbortSignal): Promise<GoalCompass> {
    return this.get<GoalCompass>("/api/goals/compass", undefined, signal ? { signal } : undefined);
  }

  patchGoal(id: number, patch: GoalPatch): Promise<Goal> {
    return this.patch<Goal>(`/api/goals/${encodeURIComponent(String(id))}`, patch);
  }

  getGoalLinks(id: number, signal?: AbortSignal): Promise<GoalLinks> {
    return this.get<GoalLinks>(`/api/goals/${encodeURIComponent(String(id))}/links`, undefined, signal ? { signal } : undefined);
  }

  putGoalLinks(id: number, links: GoalLinkWrite[]): Promise<GoalLinks> {
    return this.put<GoalLinks>(`/api/goals/${encodeURIComponent(String(id))}/links`, { links });
  }

  addGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
    return this.post<GoalLinks>(`/api/goals/${encodeURIComponent(String(id))}/links`, link);
  }

  deleteGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
    return this.del<GoalLinks>(`/api/goals/${encodeURIComponent(String(id))}/links`, {
      targetKind: link.targetKind,
      targetId: link.targetId,
    });
  }

  snoozeGoalNudge(id: number, body?: SnoozeNudge): Promise<Goal> {
    return this.post<Goal>(`/api/goals/${encodeURIComponent(String(id))}/nudge/snooze`, body ?? {});
  }

  messageTask(id: number, request: TaskMessageRequest): Promise<TaskMessageResult> {
    return this.post<TaskMessageResult>(
      `/api/tasks/${id}/message`,
      { text: request.text, files: request.files.map(fileForSend) },
      { timeoutMs: 30_000 },
    );
  }

  // ---------------------------------------------------------------------------
  // Sessions & Approvals (Phase 3 ready)
  // ---------------------------------------------------------------------------

  async listSessions(filter: { task?: number; room?: number; direct?: boolean } = {}): Promise<RunnerSession[]> {
    const page = await this.get<{ sessions: RunnerSession[] }>("/api/runner/sessions", {
      task: filter.task,
      room: filter.room,
      direct: filter.direct ? 1 : undefined,
    });
    return page.sessions;
  }

  startSession(request: NewSessionRequest): Promise<NewSessionResult> {
    return this.post<NewSessionResult>(
      "/api/runner/sessions",
      { ...request, files: request.files.map(fileForSend) },
      { timeoutMs: 60_000 },
    );
  }

  sessionTranscript(id: string, page: { after: number; limit?: number; agent?: string }): Promise<SessionTranscript> {
    return this.get<SessionTranscript>(`/api/runner/sessions/${encodeURIComponent(id)}/transcript`, page, { timeoutMs: 30_000 });
  }

  sendToSession(id: string, text: string, files: ChatFile[] = []): Promise<SessionSendResult> {
    return this.post<SessionSendResult>(
      `/api/runner/sessions/${encodeURIComponent(id)}/send`,
      { text, files: files.map(fileForSend) },
      { timeoutMs: 30_000 },
    );
  }

  interruptSession(id: string): Promise<Reply & { running?: boolean }> {
    return this.post(`/api/runner/sessions/${encodeURIComponent(id)}/interrupt`, {});
  }

  stopSession(id: string): Promise<Reply & { running?: boolean }> {
    return this.post(`/api/runner/sessions/${encodeURIComponent(id)}/stop`, {});
  }

  sessionSettings(id: string, settings: SessionSettings): Promise<Reply & { session: SessionHead }> {
    return this.post(`/api/runner/sessions/${encodeURIComponent(id)}/settings`, settings);
  }

  moveSessionToTask(id: string, task: number): Promise<SessionMoved> {
    return this.post<SessionMoved>(`/api/runner/sessions/${encodeURIComponent(id)}/${SESSION_TASK_ROUTE}`, { task });
  }

  trackSession(id: string, request: TrackSessionRequest): Promise<TrackSessionReply> {
    return this.post<TrackSessionReply>(`/api/runner/sessions/${encodeURIComponent(id)}/track`, request, { timeoutMs: 30_000 });
  }

  listFolders<P extends string | undefined>(machine: RunnerMachine, path?: P): Promise<P extends string ? FolderListing : FolderRoots> {
    return this.get("/api/runner/folders", { machine, path }, { timeoutMs: 30_000 });
  }

  listBranches(machine: RunnerMachine, cwd: string): Promise<Branches> {
    return this.get<Branches>("/api/runner/branches", { machine, cwd }, { timeoutMs: 30_000 });
  }

  async listApprovals(query: ApprovalsQuery = {}, signal?: AbortSignal): Promise<Approval[]> {
    const page = await this.get<ApprovalsPage>("/api/approvals", { state: query.state, agent: query.agent }, { signal });
    return page.approvals;
  }

  async getApproval(id: number, signal?: AbortSignal): Promise<Approval> {
    const reply = await this.get<ApprovalReply>(`/api/approvals/${id}`, undefined, { signal });
    return reply.approval;
  }

  async decideApproval(id: number, decision: ApprovalDecision, payloadHash: string, reason?: string): Promise<Approval> {
    const reply = await this.post<ApprovalReply>(`/api/approvals/${id}/decision`, {
      decision,
      payloadHash,
      ...(reason ? { reason } : {}),
    });
    return reply.approval;
  }

  async withdrawApproval(id: number, reason?: string): Promise<Approval> {
    const reply = await this.post<ApprovalReply>(`/api/approvals/${id}/withdraw`, reason ? { reason } : {});
    return reply.approval;
  }

  /** Adds a ready-made teammate by its name (`product-friend`); servers without teammates answer 404 or 405. */
  importTeammate(slug: string): Promise<TeammateImportResult> {
    return this.post<TeammateImportResult>("/api/teammates/import", { slug } satisfies TeammateImportRequest, { timeoutMs: 30_000 });
  }

  // ---------------------------------------------------------------------------
  // Phase 4 Domains (Machines, Jobs, Scheduled, Calendar, Notes, Dark, Browser, Agents)
  // ---------------------------------------------------------------------------

  listMachines(signal?: AbortSignal, options: { history?: boolean } = {}): Promise<MachinesPage> {
    return this.get<MachinesPage>("/api/machines", options.history === false ? { history: 0 } : undefined, { signal });
  }

  listJobs(signal?: AbortSignal, options: { fresh?: boolean } = {}): Promise<JobsPage> {
    return this.get<JobsPage>("/api/jobs", options.fresh ? { fresh: 1 } : undefined, { signal });
  }

  stopJob(action: JobAction | { id: string }): Promise<JobsPage | Reply> {
    return this.post<JobsPage | Reply>("/api/jobs/stop", { id: action.id }, { timeoutMs: 30_000 });
  }

  clearJob(id: string): Promise<JobsPage | Reply> {
    return this.post<JobsPage | Reply>("/api/jobs/clear", { id }, { timeoutMs: 30_000 });
  }

  listRunners(signal?: AbortSignal): Promise<RunnersPage> {
    return this.get<RunnersPage>("/api/runners", undefined, { signal });
  }

  createRunnerCode(server?: string | null): Promise<RunnerCode> {
    return this.post<RunnerCode>("/api/runners/codes", server ? { server } : {});
  }

  /** Every provider instance on every device, with its health, and the drivers the server knows. */
  getProviders(signal?: AbortSignal): Promise<ProvidersPage> {
    return this.get<ProvidersPage>("/api/providers", undefined, { signal });
  }

  /** Changes an instance's label, accent (`""` clears it) or whether it may be picked; returns the instance as stored. */
  patchProvider(device: string, id: string, patch: ProviderPatch): Promise<ProviderInstance> {
    return this.patch<ProviderInstance>(providerPath(device, id), patch);
  }

  /** Adds an instance on a device; returns it as stored. */
  createProvider(create: ProviderCreate): Promise<ProviderInstance> {
    return this.post<ProviderInstance>("/api/providers", create);
  }

  /** Rewrites an instance's settings: a key left out keeps its value. */
  putProvider(device: string, id: string, write: ProviderWrite): Promise<ProviderInstance> {
    return this.put<ProviderInstance>(providerPath(device, id), write);
  }

  deleteProvider(device: string, id: string): Promise<void> {
    return this.del<void>(providerPath(device, id));
  }

  /** Searches the host-compatible ACP Registry catalog for `device`. */
  getAcpRegistry(
    params?: { q?: string; device?: string; limit?: number; refresh?: boolean },
    signal?: AbortSignal,
  ): Promise<AcpRegistryPage> {
    return this.get<AcpRegistryPage>("/api/acp-registry", params, signal && { signal });
  }

  /** Installs an ACP Registry agent on `device` (202 approval_required or 201 installed). */
  installRegistryProvider(device: string, body: RegistryInstallRequest): Promise<RegistryInstallReply> {
    return this.post<RegistryInstallReply>(providerPath(device, "registry"), body, { timeoutMs: 120_000 });
  }

  /** Updates an installed ACP Registry agent on `device` (202 approval_required or 200 installed). */
  updateRegistryProvider(device: string, id: string, body: RegistryUpdateRequest): Promise<RegistryInstallReply> {
    return this.post<RegistryInstallReply>(`${providerPath(device, id)}/update`, body, { timeoutMs: 120_000 });
  }

  /** The composer's model picker for a room: instances, their models, favourites and the selection. */
  getPicker(room: number, signal?: AbortSignal): Promise<PickerPage> {
    return this.get<PickerPage>(`/api/rooms/${room}/picker`, undefined, { signal });
  }

  /** Changes a room's selection or favourites; returns the page as the server checked it. */
  putPicker(room: number, change: PickerChange): Promise<PickerPage> {
    return this.put<PickerPage>(`/api/rooms/${room}/picker`, change);
  }

  getPools(signal?: AbortSignal): Promise<PoolsPage> {
    return this.get<PoolsPage>("/api/pools", undefined, { signal });
  }

  getPool(id: string, signal?: AbortSignal): Promise<PoolView> {
    return this.get<PoolView>(`/api/pools/${encodeURIComponent(id)}`, undefined, { signal });
  }

  createPool(body: PoolWrite): Promise<PoolView> {
    return this.post<PoolView>("/api/pools", body);
  }

  updatePool(id: string, body: PoolWrite): Promise<PoolView> {
    return this.put<PoolView>(`/api/pools/${encodeURIComponent(id)}`, body);
  }

  deletePool(id: string): Promise<void> {
    return this.del<void>(`/api/pools/${encodeURIComponent(id)}`);
  }

  getFailoverHistory(query: FailoverHistoryQuery = {}, signal?: AbortSignal): Promise<FailoverHistoryPage> {
    return this.get<FailoverHistoryPage>(
      "/api/pools/failover-history",
      {
        pool: query.pool || undefined,
        instance: query.instance || undefined,
        device: query.device || undefined,
        room: query.room,
        limit: query.limit,
        before: query.before,
      },
      { signal },
    );
  }

  getProviderPreferences(signal?: AbortSignal): Promise<ProviderPreferences> {
    return this.get<ProviderPreferences>("/api/providers/preferences", undefined, { signal });
  }

  saveProviderPreferences(prefs: ProviderPreferences): Promise<ProviderPreferences> {
    return this.put<ProviderPreferences>("/api/providers/preferences", prefs);
  }

  getFactForgetPreview(id: string, signal?: AbortSignal): Promise<ForgetPreview> {
    return this.get<ForgetPreview>("/api/facts/forget", { id }, { signal });
  }

  async exportMemory(signal?: AbortSignal): Promise<ArrayBuffer> {
    return this.fetchBytes("/api/memory/export", signal);
  }

  joinWaitlist(list: string): Promise<WaitlistEntry> {
    return this.put<WaitlistEntry>(`/api/waitlist/${encodeURIComponent(list)}`, undefined);
  }

  getLoopReport(signal?: AbortSignal): Promise<LoopReport> {
    return this.get<LoopReport>("/api/loop", undefined, { signal });
  }

  createAgent(request: NewAgentRequest): Promise<AgentPage> {
    return this.post<AgentPage>("/api/agents", request);
  }

  deleteAgent(id: string): Promise<AgentsPage> {
    return this.del<AgentsPage>(`/api/agents/${encodeURIComponent(id)}`);
  }

  async streamDarkMessage(text: string, options: { signal?: AbortSignal; onEvent: (evt: DarkEvent) => void }): Promise<void> {
    const res = await this.request("/api/dark", {
      method: "POST",
      headers: { Accept: "text/event-stream", "Content-Type": "application/json" },
      body: JSON.stringify({ text }),
      signal: options.signal,
      timeoutMs: 120_000,
    });
    if (!res.ok || !res.body) {
      throw await this.readError(res);
    }
    for await (const msg of parseSse(res.body, { signal: options.signal })) {
      try {
        const evt = JSON.parse(msg.data) as DarkEvent;
        options.onEvent(evt);
      } catch {
        // Ignore malformed dark frame
      }
    }
  }

  async fetchBrowserFrame(signal?: AbortSignal): Promise<Blob | null> {
    const res = await this.request("/api/browser/frame.jpg", {
      method: "GET",
      headers: { "Cache-Control": "no-store" },
      signal,
      timeoutMs: 10_000,
    });
    if (res.status === 404) return null;
    if (!res.ok) throw await this.readError(res);
    return res.blob();
  }

  listScheduled(signal?: AbortSignal): Promise<ScheduledPage> {
    return this.get<ScheduledPage>("/api/scheduled", undefined, { signal });
  }

  getCalendar(from: string, to: string, signal?: AbortSignal): Promise<CalendarPage> {
    return this.get<CalendarPage>("/api/calendar", { from, to }, { signal, timeoutMs: 30_000 });
  }

  listNotes(signal?: AbortSignal): Promise<NotesPage> {
    return this.get<NotesPage>("/api/notes", undefined, { signal });
  }

  saveNote(note: NoteSave): Promise<NoteSaved> {
    return this.post<NoteSaved>("/api/notes", note);
  }

  getDarkRoom(signal?: AbortSignal): Promise<DarkRoom> {
    return this.get<DarkRoom>("/api/dark", undefined, { signal });
  }

  clearDarkRoom(): Promise<Reply> {
    return this.del<Reply>("/api/dark");
  }

  browserSession(device: string): Promise<BrowserSession> {
    return this.get<BrowserSession>("/api/browser/session", { device });
  }

  browserInput(input: BrowserInput): Promise<BrowserInfo> {
    return this.post<BrowserInfo>("/api/browser/input", input);
  }

  async browserUpload(data: Blob | Uint8Array | ArrayBuffer, name: string): Promise<BrowserInfo> {
    const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
    const res = await this.request("/api/browser/upload", {
      method: "POST",
      query: { name },
      headers: { Accept: "application/json", "Content-Type": "application/octet-stream" },
      body: body as BodyInit,
      timeoutMs: 120_000,
    });
    if (!res.ok) throw await this.readError(res);
    return (await res.json()) as BrowserInfo;
  }

  async listAgents(queryOrSignal?: AgentsQuery | AbortSignal, maybeSignal?: AbortSignal): Promise<Agent[]> {
    const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
    const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
    const params = query
      ? {
          space: query.space,
          principalKind: query.principalKind,
          includeGuests: query.includeGuests,
          includeDisabled: query.includeDisabled,
        }
      : undefined;
    const page = await this.get<AgentsPage>("/api/agents", params, signal ? { signal } : undefined);
    return page.agents;
  }

  getAgent(id: string, signal?: AbortSignal): Promise<AgentPage> {
    return this.get<AgentPage>(`/api/agents/${encodeURIComponent(id)}`, undefined, { signal });
  }

  updateAgent(id: string, change: AgentChange): Promise<AgentPage> {
    return this.patch<AgentPage>(`/api/agents/${encodeURIComponent(id)}`, change);
  }

  replaceAgentPolicies(id: string, request: PoliciesRequest): Promise<AgentPage> {
    return this.put<AgentPage>(`/api/agents/${encodeURIComponent(id)}/policies`, request);
  }

  updateAgentSupervision(id: string, change: AgentSupervisionChange): Promise<AgentPage> {
    return this.patch<AgentPage>(`/api/agents/${encodeURIComponent(id)}/supervision`, change);
  }

  agentSupervisionAction(id: string, request: AgentSupervisionActionRequest): Promise<AgentSupervisionActionResponse> {
    return this.post<AgentSupervisionActionResponse>(`/api/agents/${encodeURIComponent(id)}/supervision/action`, request);
  }

  async listApprovers(signal?: AbortSignal): Promise<Approver[]> {
    const page = await this.get<ApproversPage>("/api/approvers", undefined, { signal });
    return page.approvers;
  }

  createApprover(approver: Approver): Promise<Approver> {
    return this.post<Approver>("/api/approvers", approver);
  }

  async deleteApprover(id: string): Promise<Approver[]> {
    const page = await this.del<ApproversPage>(`/api/approvers/${encodeURIComponent(id)}`);
    return page.approvers;
  }

  getTrustedRequesters(signal?: AbortSignal): Promise<TrustedRequestersPage> {
    return this.get<TrustedRequestersPage>("/api/trusted-requesters", undefined, { signal });
  }

  replaceTrustedRequesters(request: TrustedRequestersPage): Promise<TrustedRequestersPage> {
    return this.put<TrustedRequestersPage>("/api/trusted-requesters", request);
  }

  getClaudeCliStatus(query?: { binaryPath?: string; configDir?: string }, signal?: AbortSignal): Promise<ClaudeCliStatus> {
    const params: Record<string, string> = {};
    if (query?.binaryPath?.trim()) params.binaryPath = query.binaryPath.trim();
    if (query?.configDir?.trim()) params.configDir = query.configDir.trim();
    return this.get<ClaudeCliStatus>("/api/agent/provider/claude", Object.keys(params).length > 0 ? params : undefined, {
      signal,
      timeoutMs: 15_000,
    });
  }

  getAgentProvider(signal?: AbortSignal): Promise<AgentProvider> {
    return this.get<AgentProvider>("/api/agent/provider", undefined, { signal });
  }

  saveAgentProvider(request: ProviderRequest): Promise<AgentProvider> {
    return this.put<AgentProvider>("/api/agent/provider", request, { timeoutMs: 30_000 });
  }

  forgetAgentProvider(): Promise<AgentProvider> {
    return this.del<AgentProvider>("/api/agent/provider");
  }

  testAgentProvider(request: ProviderRequest, timeoutMs = 30_000): Promise<ProviderTest> {
    return this.post<ProviderTest>("/api/agent/provider/test", request, { timeoutMs });
  }

  getAgentPermissions(signal?: AbortSignal): Promise<AgentPermissions> {
    return this.get<AgentPermissions>("/api/agent/permissions", undefined, { signal });
  }

  setAgentPermissions(request: AgentPermissionsRequest): Promise<AgentPermissions> {
    return this.put<AgentPermissions>("/api/agent/permissions", request);
  }

  // ---------------------------------------------------------------------------
  // Spaces (`/api/spaces`)
  // ---------------------------------------------------------------------------

  listSpaces(signal?: AbortSignal): Promise<SpacesPage> {
    return this.get<SpacesPage>("/api/spaces", undefined, signal ? { signal } : undefined);
  }

  createSpace(request: SpaceWrite): Promise<SpaceView> {
    return this.post<SpaceView>("/api/spaces", request);
  }

  patchSpace(id: number, patch: SpacePatch): Promise<SpaceView> {
    return this.patch<SpaceView>(`/api/spaces/${encodeURIComponent(String(id))}`, patch);
  }

  deleteSpace(id: number): Promise<void> {
    return this.del<void>(`/api/spaces/${encodeURIComponent(String(id))}`);
  }

  // ---------------------------------------------------------------------------
  // Compute Routing (`/api/compute`, `/api/spaces/{id}/compute`, `/api/agents/{id}/brain`)
  // ---------------------------------------------------------------------------

  listComputePolicies(signal?: AbortSignal): Promise<ComputePoliciesPage> {
    return this.get<ComputePoliciesPage>("/api/compute/policies", undefined, signal ? { signal } : undefined);
  }

  createComputePolicy(policy: ComputePolicyWrite): Promise<ComputePolicyView> {
    return this.post<ComputePolicyView>("/api/compute/policies", policy);
  }

  upsertComputePolicy(id: string, policy: ComputePolicyWrite): Promise<ComputePolicyView> {
    return this.put<ComputePolicyView>(`/api/compute/policies/${encodeURIComponent(id)}`, policy);
  }

  deleteComputePolicy(id: string): Promise<void> {
    return this.del<void>(`/api/compute/policies/${encodeURIComponent(id)}`);
  }

  previewCompute(request: ComputePreviewRequest, signal?: AbortSignal): Promise<ComputePreviewResponse> {
    return this.post<ComputePreviewResponse>("/api/compute/preview", request, signal ? { signal } : undefined);
  }

  getSpaceCompute(spaceId: number, signal?: AbortSignal): Promise<SpaceComputeView> {
    return this.get<SpaceComputeView>(
      `/api/spaces/${encodeURIComponent(String(spaceId))}/compute`,
      undefined,
      signal ? { signal } : undefined,
    );
  }

  putSpaceCompute(spaceId: number, body: SpaceComputeWrite): Promise<SpaceComputeView> {
    return this.put<SpaceComputeView>(`/api/spaces/${encodeURIComponent(String(spaceId))}/compute`, body);
  }

  getAgentBrain(agentId: string, signal?: AbortSignal): Promise<AgentBrainView> {
    return this.get<AgentBrainView>(`/api/agents/${encodeURIComponent(agentId)}/brain`, undefined, signal ? { signal } : undefined);
  }

  putAgentBrain(agentId: string, body: AgentBrainWrite): Promise<AgentBrainView> {
    return this.put<AgentBrainView>(`/api/agents/${encodeURIComponent(agentId)}/brain`, body);
  }

  // ---------------------------------------------------------------------------
  // Connections (`/api/connections`, catalog, inbound MCP, Chrome discovery)
  // ---------------------------------------------------------------------------

  listConnections(query?: ConnectionsQuery, signal?: AbortSignal): Promise<ConnectionsPage> {
    return this.get<ConnectionsPage>(
      "/api/connections",
      query ? { space: query.space, kind: query.kind } : undefined,
      signal ? { signal } : undefined,
    );
  }

  getConnection(id: string, signal?: AbortSignal): Promise<ConnectionView> {
    return this.get<ConnectionView>(`/api/connections/${encodeURIComponent(id)}`, undefined, signal ? { signal } : undefined);
  }

  patchConnection(id: string, patch: ConnectionPatch): Promise<ConnectionView> {
    return this.patch<ConnectionView>(`/api/connections/${encodeURIComponent(id)}`, patch);
  }

  deleteConnection(id: string): Promise<void> {
    return this.del<void>(`/api/connections/${encodeURIComponent(id)}`);
  }

  getConnectionActivity(id: string, query?: ConnectionActivityQuery, signal?: AbortSignal): Promise<ConnectionActivityPage> {
    return this.get<ConnectionActivityPage>(
      `/api/connections/${encodeURIComponent(id)}/activity`,
      query?.before !== undefined ? { before: query.before } : undefined,
      signal ? { signal } : undefined,
    );
  }

  getConnectionDependencies(id: string, signal?: AbortSignal): Promise<ConnectionDependenciesPage> {
    return this.get<ConnectionDependenciesPage>(
      `/api/connections/${encodeURIComponent(id)}/dependencies`,
      undefined,
      signal ? { signal } : undefined,
    );
  }

  reauthConnection(id: string): Promise<ConnectionFlow> {
    return this.post<ConnectionFlow>(`/api/connections/${encodeURIComponent(id)}/reauth`);
  }

  startOAuthConnection(start: ConnectionStart): Promise<ConnectionFlow> {
    return this.post<ConnectionFlow>("/api/connections/oauth/start", start);
  }

  getConnectionFlow(flowId: string, signal?: AbortSignal): Promise<ConnectionFlow> {
    return this.get<ConnectionFlow>(`/api/connections/flows/${encodeURIComponent(flowId)}`, undefined, signal ? { signal } : undefined);
  }

  probeMcpServer(request: McpProbeRequest, signal?: AbortSignal): Promise<McpProbe> {
    return this.post<McpProbe>("/api/connections/mcp/probe", request, { signal, timeoutMs: 30_000 });
  }

  async addMcpConnection(request: McpAddRequest): Promise<McpAddResult> {
    const res = await this.request("/api/connections/mcp", {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
      },
      body: JSON.stringify(request),
      timeoutMs: 30_000,
    });
    if (!res.ok) {
      throw await this.readError(res);
    }
    if (res.status === 202) {
      return { kind: "sign_in", flow: (await res.json()) as ConnectionFlow };
    }
    return { kind: "ready", connection: (await res.json()) as ConnectionView };
  }

  connectImap(request: ImapConnectRequest): Promise<ConnectionView> {
    return this.post<ConnectionView>("/api/connections/imap", request, { timeoutMs: 30_000 });
  }

  getConnectionsCatalog(query?: CatalogQuery, signal?: AbortSignal): Promise<CatalogPage> {
    return this.get<CatalogPage>(
      "/api/connections/catalog",
      query ? { category: query.category, q: query.q, space: query.space } : undefined,
      signal ? { signal } : undefined,
    );
  }

  getConnectionsSuggestions(query?: SuggestionsQuery, signal?: AbortSignal): Promise<SuggestionsPage> {
    return this.get<SuggestionsPage>(
      "/api/connections/suggestions",
      query?.space !== undefined ? { space: query.space } : undefined,
      signal ? { signal } : undefined,
    );
  }

  listConnectorRequests(signal?: AbortSignal): Promise<ConnectorRequestsPage> {
    return this.get<ConnectorRequestsPage>("/api/connections/requests", undefined, signal ? { signal } : undefined);
  }

  createConnectorRequest(request: ConnectorRequestWrite): Promise<ConnectorRequestView> {
    return this.post<ConnectorRequestView>("/api/connections/requests", request);
  }

  deleteConnectorRequest(id: number): Promise<void> {
    return this.del<void>(`/api/connections/requests/${encodeURIComponent(String(id))}`);
  }

  getConnectorRouting(connector: string, signal?: AbortSignal): Promise<ConnectorRoutingView> {
    return this.get<ConnectorRoutingView>(
      `/api/connections/connectors/${encodeURIComponent(connector)}/routing`,
      undefined,
      signal ? { signal } : undefined,
    );
  }

  putConnectorRouting(connector: string, body: ConnectorRoutingWrite): Promise<ConnectorRoutingView> {
    return this.put<ConnectorRoutingView>(`/api/connections/connectors/${encodeURIComponent(connector)}/routing`, body);
  }

  patchConnectorRouting(connector: string, body: ConnectorRoutingPatch): Promise<ConnectorRoutingView> {
    return this.patch<ConnectorRoutingView>(`/api/connections/connectors/${encodeURIComponent(connector)}/routing`, body);
  }

  listInboundClients(signal?: AbortSignal): Promise<InboundClientsPage> {
    return this.get<InboundClientsPage>("/api/connections/inbound", undefined, signal ? { signal } : undefined);
  }

  createInboundClient(request: InboundClientCreate): Promise<InboundClientCreated> {
    return this.post<InboundClientCreated>("/api/connections/inbound", request);
  }

  revokeInboundClient(id: number): Promise<void> {
    return this.del<void>(`/api/connections/inbound/${encodeURIComponent(String(id))}`);
  }

  getInboundMemoryConfig(signal?: AbortSignal): Promise<InboundMemoryConfig> {
    return this.get<InboundMemoryConfig>("/api/connections/inbound/memory", undefined, signal ? { signal } : undefined);
  }

  updateInboundMemoryConfig(config: InboundMemoryConfig): Promise<InboundMemoryConfig> {
    return this.put<InboundMemoryConfig>("/api/connections/inbound/memory", config);
  }

  listDiscoveredChromeProfiles(signal?: AbortSignal): Promise<DiscoveredChromeProfilesPage> {
    return this.get<DiscoveredChromeProfilesPage>("/api/chrome/discovered", undefined, signal ? { signal } : undefined);
  }

  async followConnectionEvents(options: FollowConnectionEventsOptions): Promise<void> {
    const { signal, idleMs = 45_000, retryMs = 1_500, maxRetryMs = 30_000 } = options;
    let failures = 0;

    while (!signal.aborted) {
      let connected = false;
      const idleController = new AbortController();
      const abortIdle = () => idleController.abort();
      signal.addEventListener("abort", abortIdle, { once: true });
      let idleTimer: ReturnType<typeof setTimeout> | undefined;
      const resetIdle = () => {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        idleTimer = setTimeout(abortIdle, idleMs);
      };

      try {
        resetIdle();
        const token = this.getAccessToken();
        const res = await this.fetchFn(this.resolveUrl("/api/connections/events"), {
          headers: this.headers({ Accept: "text/event-stream" }, token),
          signal: idleController.signal,
        });
        if (res.status === 404 || res.status === 405) return;
        const contentType = res.headers.get("content-type") ?? "";
        if (!res.ok || !res.body || !contentType.includes("text/event-stream")) {
          if (res.ok && !contentType.includes("text/event-stream")) return;
          throw await this.readError(res);
        }

        for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
          if (!connected) {
            connected = true;
            failures = 0;
            options.onConnection?.(true);
          }
          const decoded = decodeConnectionEvent(msg.event, msg.data);
          if (decoded) {
            options.onEvent(decoded.kind, decoded.event);
          }
        }
      } catch {
        // Retry with backoff unless aborted or unsupported.
      } finally {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        signal.removeEventListener("abort", abortIdle);
        idleController.abort();
      }

      if (connected) options.onConnection?.(false);
      if (signal.aborted || this.auth?.isSignedOut()) return;

      const wait = Math.min(maxRetryMs, retryMs * 2 ** Math.min(failures, 5));
      failures += 1;
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, wait);
        signal.addEventListener(
          "abort",
          () => {
            clearTimeout(timer);
            resolve();
          },
          { once: true },
        );
      });
    }
  }

  // ---------------------------------------------------------------------------
  // Onboarding (`/api/onboarding`)
  // ---------------------------------------------------------------------------

  getOnboarding(signal?: AbortSignal): Promise<OnboardingStateResponse> {
    return this.get<OnboardingStateResponse>("/api/onboarding", undefined, signal ? { signal } : undefined);
  }

  seedOnboarding(): Promise<OnboardingSeedResponse> {
    return this.post<OnboardingSeedResponse>("/api/onboarding/seed");
  }

  openOnboardingStep(stepId: OnboardingStepId): Promise<OnboardingOpenStepResponse> {
    return this.post<OnboardingOpenStepResponse>(`/api/onboarding/steps/${encodeURIComponent(stepId)}/open`);
  }

  applyOnboardingStepAction(stepId: OnboardingStepId, action: OnboardingStepAction): Promise<OnboardingStateResponse> {
    return this.post<OnboardingStateResponse>(`/api/onboarding/steps/${encodeURIComponent(stepId)}`, { action });
  }

  dismissOnboarding(): Promise<OnboardingStateResponse> {
    return this.post<OnboardingStateResponse>("/api/onboarding/dismiss");
  }

  // ---------------------------------------------------------------------------
  // Sealed Workspace Transfer & Primary Promotion (`/api/workspace/*`)
  // ---------------------------------------------------------------------------

  createWorkspaceTransferCode(request: TransferCodeRequest = {}): Promise<TransferCodeResponse> {
    return this.post<TransferCodeResponse>("/api/workspace/transfer-code", request);
  }

  async exportWorkspaceBundle(request: WorkspaceExportRequest, signal?: AbortSignal): Promise<WorkspaceExportResult> {
    const res = await this.request("/api/workspace/export", {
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
      throw await this.readError(res);
    }
    return {
      blob: await res.blob(),
      fingerprint: res.headers.get(WORKSPACE_FINGERPRINT_HEADER),
    };
  }

  async restoreWorkspaceBundle(
    bundle: Blob | ArrayBuffer | Uint8Array,
    options: { transferKey: string; restoreMachineKey?: boolean; signal?: AbortSignal },
  ): Promise<WorkspaceRestoreResponse> {
    const body = bundle instanceof Blob ? bundle : bundle instanceof ArrayBuffer ? new Blob([bundle]) : new Blob([new Uint8Array(bundle)]);
    const headers: Record<string, string> = {
      Accept: "application/json",
      "Content-Type": "application/octet-stream",
      [WORKSPACE_TRANSFER_KEY_HEADER]: options.transferKey,
    };
    if (options.restoreMachineKey) {
      headers[WORKSPACE_RESTORE_MACHINE_KEY_HEADER] = "true";
    }
    const res = await this.request("/api/workspace/restore", {
      method: "POST",
      headers,
      body,
      timeoutMs: 0,
      ...(options.signal ? { signal: options.signal } : {}),
    });
    if (!res.ok) {
      throw await this.readError(res);
    }
    return (await res.json()) as WorkspaceRestoreResponse;
  }

  workspaceHandover(request: WorkspaceHandoverRequest): Promise<WorkspaceHandoverResponse> {
    return this.post<WorkspaceHandoverResponse>("/api/workspace/handover", request);
  }

  startWorkspaceMigration(request: StartMigrationRequest): Promise<WorkspaceMigrationJob> {
    return this.post<WorkspaceMigrationJob>("/api/workspace/migrations", request, { timeoutMs: 30_000 });
  }

  getWorkspaceMigration(id: string, signal?: AbortSignal): Promise<WorkspaceMigrationJob> {
    return this.get<WorkspaceMigrationJob>(
      `/api/workspace/migrations/${encodeURIComponent(id)}`,
      undefined,
      signal ? { signal } : undefined,
    );
  }

  followWorkspaceMigration(id: string, options: FollowWorkspaceMigrationOptions): Promise<void> {
    return this.followTerminalSse<WorkspaceMigrationEvent>(`/api/workspace/migrations/${encodeURIComponent(id)}/events`, options, {
      eventName: WORKSPACE_MIGRATION_SSE_EVENT,
      decode: decodeWorkspaceMigrationEvent,
      seqOf: (ev) => ev.seq,
      isTerminal: (ev) => isTerminalMigrationPhase(ev.phase),
    });
  }

  // ---------------------------------------------------------------------------
  // Self-Hosted Cloud Provisioner (`/api/provisioning/*`)
  // ---------------------------------------------------------------------------

  getProvisionProviders(signal?: AbortSignal): Promise<ProvisionProvidersResponse> {
    return this.get<ProvisionProvidersResponse>("/api/provisioning/providers", undefined, signal ? { signal } : undefined);
  }

  renderProvisionTemplate(request: RenderProvisionRequest): Promise<RenderProvisionResponse> {
    return this.post<RenderProvisionResponse>("/api/provisioning/render", request, { timeoutMs: 30_000 });
  }

  startProvisionRun(request: CreateProvisionRunRequest): Promise<ProvisionRunSnapshot> {
    return this.post<ProvisionRunSnapshot>("/api/provisioning/runs", request, { timeoutMs: 30_000 });
  }

  listProvisionRuns(signal?: AbortSignal): Promise<ProvisionRunsPage> {
    return this.get<ProvisionRunsPage>("/api/provisioning/runs", undefined, signal ? { signal } : undefined);
  }

  getProvisionRun(id: string, signal?: AbortSignal): Promise<ProvisionRunSnapshot> {
    return this.get<ProvisionRunSnapshot>(`/api/provisioning/runs/${encodeURIComponent(id)}`, undefined, signal ? { signal } : undefined);
  }

  followProvisionRun(id: string, options: FollowProvisionRunOptions): Promise<void> {
    return this.followTerminalSse<ProvisionProgressEvent>(`/api/provisioning/runs/${encodeURIComponent(id)}/events`, options, {
      eventName: SSE_EVENTS.PROVISION,
      decode: decodeProvisionProgressEvent,
      seqOf: (ev) => ev.sequence,
      isTerminal: isProvisionEventClosing,
    });
  }

  destroyProvisionRun(id: string, request: DestroyProvisionRunRequest = {}): Promise<DestroyProvisionRunResponse> {
    return this.post<DestroyProvisionRunResponse>(`/api/provisioning/runs/${encodeURIComponent(id)}/destroy`, request, {
      timeoutMs: 60_000,
    });
  }

  async deleteProvisionRun(id: string, options?: { apiToken?: string }): Promise<DeleteProvisionRunResponse> {
    const headers: Record<string, string> = { Accept: "application/json" };
    if (options?.apiToken?.trim()) {
      headers[PROVIDER_API_TOKEN_HEADER] = options.apiToken.trim();
    }
    const res = await this.request(`/api/provisioning/runs/${encodeURIComponent(id)}`, {
      method: "DELETE",
      headers,
      timeoutMs: 60_000,
    });
    if (!res.ok) {
      throw await this.readError(res);
    }
    return (await res.json()) as DeleteProvisionRunResponse;
  }

  // ---------------------------------------------------------------------------
  // Cloud VMs (`/api/cloud/vms/*`) & Live Screen (`/api/screen/sessions/*`)
  // ---------------------------------------------------------------------------

  listCloudVms(signal?: AbortSignal): Promise<CloudVmsPage> {
    return this.get<CloudVmsPage>("/api/cloud/vms", undefined, signal ? { signal } : undefined);
  }

  createCloudVm(request: CreateCloudVmRequest): Promise<CloudVmSnapshot> {
    return this.post<CloudVmSnapshot>("/api/cloud/vms", request);
  }

  getCloudVm(id: string, signal?: AbortSignal): Promise<CloudVmSnapshot> {
    return this.get<CloudVmSnapshot>(`/api/cloud/vms/${encodeURIComponent(id)}`, undefined, signal ? { signal } : undefined);
  }

  wakeCloudVm(id: string, request: CloudVmWakeRequest = {}): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`/api/cloud/vms/${encodeURIComponent(id)}/wake`, request);
  }

  sleepCloudVm(id: string, request: CloudVmSleepRequest = {}): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`/api/cloud/vms/${encodeURIComponent(id)}/sleep`, request);
  }

  cloudVmActivity(id: string, request: CloudVmActivityRequest): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`/api/cloud/vms/${encodeURIComponent(id)}/activity`, request);
  }

  deleteCloudVm(id: string): Promise<DeleteCloudVmResponse> {
    return this.del<DeleteCloudVmResponse>(`/api/cloud/vms/${encodeURIComponent(id)}`);
  }

  listScreenSessions(signal?: AbortSignal): Promise<ScreenSessionsPage> {
    return this.get<ScreenSessionsPage>("/api/screen/sessions", undefined, signal ? { signal } : undefined);
  }

  createScreenSession(request: CreateScreenSessionRequest): Promise<CreateScreenSessionResponse> {
    return this.post<CreateScreenSessionResponse>("/api/screen/sessions", request);
  }

  getScreenSession(id: string, signal?: AbortSignal): Promise<ScreenSessionSnapshot> {
    return this.get<ScreenSessionSnapshot>(`/api/screen/sessions/${encodeURIComponent(id)}`, undefined, signal ? { signal } : undefined);
  }

  sendScreenSignal(id: string, request: ScreenSignalRequest): Promise<ScreenSignalResponse> {
    return this.post<ScreenSignalResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/signal`, request);
  }

  takeoverScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
    return this.post<ScreenControlActionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/takeover`, request);
  }

  handbackScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
    return this.post<ScreenControlActionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/handback`, request);
  }

  closeScreenSession(id: string): Promise<CloseScreenSessionResponse> {
    return this.del<CloseScreenSessionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}`);
  }

  private async followTerminalSse<T>(
    path: string,
    options: {
      signal: AbortSignal;
      idleMs?: number;
      retryMs?: number;
      maxRetryMs?: number;
      onEvent: (event: T) => void;
      onConnection?: (connected: boolean) => void;
      onError?: (err: unknown) => void;
    },
    spec: {
      eventName: string;
      decode: (data: string) => T | undefined;
      seqOf: (event: T) => number;
      isTerminal: (event: T) => boolean;
    },
  ): Promise<void> {
    const { signal, idleMs = 45_000, retryMs = 1_500, maxRetryMs = 30_000 } = options;
    let failures = 0;
    let lastSeq = -1;
    let retriedRenewal = false;

    while (!signal.aborted) {
      let connected = false;
      let renewed = false;
      const idleController = new AbortController();
      const abortIdle = () => idleController.abort();
      signal.addEventListener("abort", abortIdle, { once: true });
      let idleTimer: ReturnType<typeof setTimeout> | undefined;
      const resetIdle = () => {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        idleTimer = setTimeout(abortIdle, idleMs);
      };

      try {
        resetIdle();
        const token = this.getAccessToken();
        const res = await this.fetchFn(this.resolveUrl(path), {
          headers: this.headers({ Accept: "text/event-stream" }, token),
          signal: idleController.signal,
        });
        if (!res.ok || !res.body) {
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          renewed = await this.renewAfter(res, token);
          const apiErr = await this.readError(res);
          if (!renewed && (res.status === 401 || res.status === 403 || res.status === 404 || res.status === 405)) {
            options.onError?.(apiErr);
            return;
          }
          throw apiErr;
        }
        const contentType = res.headers.get("content-type") ?? "";
        if (!contentType.includes("text/event-stream")) {
          options.onError?.(new ApiError(res.status, "Expected text/event-stream response"));
          return;
        }

        for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
          if (!connected) {
            connected = true;
            failures = 0;
            retriedRenewal = false;
            options.onConnection?.(true);
          }
          if (msg.event !== spec.eventName && msg.event !== "message") continue;
          const decoded = spec.decode(msg.data);
          if (!decoded) continue;
          const seq = spec.seqOf(decoded);
          if (seq <= lastSeq) continue;
          lastSeq = seq;
          options.onEvent(decoded);
          if (spec.isTerminal(decoded)) {
            options.onConnection?.(false);
            return;
          }
        }
      } catch (err) {
        if (!signal.aborted && !renewed && failures >= 3) {
          options.onError?.(err);
        }
      } finally {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        signal.removeEventListener("abort", abortIdle);
        idleController.abort();
      }

      if (connected) options.onConnection?.(false);
      if (signal.aborted || this.auth?.isSignedOut()) return;
      if (renewed && !retriedRenewal) {
        retriedRenewal = true;
        continue;
      }
      retriedRenewal = false;
      const wait = Math.min(maxRetryMs, retryMs * 2 ** Math.min(failures, 5));
      failures += 1;
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, wait);
        signal.addEventListener(
          "abort",
          () => {
            clearTimeout(timer);
            resolve();
          },
          { once: true },
        );
      });
    }
  }
}

export type { AnchorThread };
