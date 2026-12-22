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
  AgentDmRequest,
  AgentDmResponse,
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
  AssignThreadRequest,
  AssignThreadResponse,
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
  CancelDelegationRequest,
  CancelDelegationResponse,
  DelegationGroupListResponse,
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
  CreateThreadRequest,
  SendThreadMessageReply,
  SendThreadMessageRequest,
  ThreadDetail,
  ThreadListQuery,
  ThreadListResponse,
  UpdateThreadRequest,
  UpdateThreadWorkRequest,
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

const filesFor = (f?: ChatFile[]) => (f ? f.map(fileForSend) : []);

export function fileForSend(file: ChatFile): Required<ChatFile> {
  return {
    name: file.name,
    url: file.url,
    kind: file.kind,
    path: file.path ?? "",
  };
}

/** Complete typed HTTP + SSE v3 client aligned with `crates/opensecond-server/openapi.json`. */
const enc = encodeURIComponent;
const providerPath = (device: string, id: string) => `/api/providers/${enc(device)}/${enc(id)}`;

const T30 = { timeoutMs: 30_000 };
const T60 = { timeoutMs: 60_000 };
const T120 = { timeoutMs: 120_000 };
type RequestOpts = AbortSignal | { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number };
const normOpts = (o?: RequestOpts) => (o instanceof AbortSignal ? { signal: o } : o);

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
    const urlPath = path.startsWith("/") ? path : `/api/${path}`;
    const res = await this.request(urlPath, {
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

  private send<T>(method: string, path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, {
      method,
      query: o?.query,
      signal: o?.signal,
      timeoutMs: o?.timeoutMs,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
  }

  private get<T>(path: string, query?: QueryParams, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, { method: "GET", query, signal: o?.signal, timeoutMs: o?.timeoutMs });
  }

  private post<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("POST", path, body, options);
  }

  private put<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("PUT", path, body, options);
  }

  private patch<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("PATCH", path, body, options);
  }

  private del<T>(path: string, query?: QueryParams, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, { method: "DELETE", query, signal: o?.signal, timeoutMs: o?.timeoutMs });
  }

  // ---------------------------------------------------------------------------
  // Health, Auth, Pairing, Setup
  // ---------------------------------------------------------------------------

  health(signal?: AbortSignal): Promise<HealthResponse> {
    return this.get<HealthResponse>("/health", undefined, { signal, timeoutMs: 5_000 });
  }

  linkStatement(req: LinkStatementRequest): Promise<SignedLink> {
    return this.post<SignedLink>("connect/link-statement", req);
  }

  authStatus(): Promise<AuthStatus> {
    return this.get<AuthStatus>("auth/status");
  }

  pair(req: PairRequest): Promise<AuthReply> {
    return this.post<AuthReply>("auth/pair", req);
  }

  mintPairingCode(): Promise<PairingCode> {
    return this.post<PairingCode>("auth/pair/new", {});
  }

  getSetup(signal?: AbortSignal): Promise<SetupPage> {
    return this.get<SetupPage>("setup", undefined, { signal });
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
      ...T30,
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
    return this.get<ThemePage>("theme");
  }

  getPlugins(signal?: AbortSignal): Promise<PluginsPage> {
    return this.get<PluginsPage>("plugins", undefined, signal);
  }

  getFocusState(room = 1, signal?: AbortSignal): Promise<FocusRoomStateResponse> {
    return this.get<FocusRoomStateResponse>("plugins/focus/state", { room }, signal);
  }

  getFocusSummary(signal?: AbortSignal): Promise<FocusSummaryResponse> {
    return this.get<FocusSummaryResponse>("plugins/focus/summary", undefined, signal);
  }

  mutateFocusFrame(request: FocusFrameActionRequest): Promise<FocusRoomStateResponse> {
    return this.post<FocusRoomStateResponse>("plugins/focus/frames", request);
  }

  mutateFocusStep(request: FocusStepMutationRequest): Promise<FocusRoomStateResponse> {
    return this.post<FocusRoomStateResponse>("plugins/focus/steps", request);
  }

  /** Turns Focus on or off; answers with its reading status. */
  setFocusConfig(update: FocusConfigUpdate): Promise<FocusConfigView> {
    return this.put<FocusConfigView>("plugins/focus/config", update);
  }

  /** What stays on this computer: local-only chats, sources and rooms. A server a release behind answers 404. */
  getIntakePrivacy(signal?: AbortSignal): Promise<IntakePrivacyConfig> {
    return this.get<IntakePrivacyConfig>("privacy/intake", undefined, signal);
  }

  /** Replaces the fields given (the rest stay as saved) and answers with the whole list. */
  setIntakePrivacy(update: IntakePrivacyUpdate): Promise<IntakePrivacyConfig> {
    return this.put<IntakePrivacyConfig>("privacy/intake", update);
  }

  /** How the built-in services (Focus, Memory, Guided Setup) run. */
  getBuiltinAi(): Promise<BuiltinAiView> {
    return this.get<BuiltinAiView>("settings/builtin-ai");
  }

  setBuiltinAi(update: BuiltinAiUpdate): Promise<BuiltinAiView> {
    return this.put<BuiltinAiView>("settings/builtin-ai", update);
  }

  /** Tests `update` when given (unsaved values), else the saved setting. */
  testBuiltinAi(update?: BuiltinAiUpdate): Promise<BuiltinAiTestResult> {
    return this.post<BuiltinAiTestResult>("settings/builtin-ai/test", update, { timeoutMs: 45_000 });
  }

  /** Hands the hut the account sign-in token for Ember Lite (`null` on sign-out); the hut keeps it in memory. */
  putLiteToken(token: string | null): Promise<{ signedIn: boolean }> {
    return this.put<{ signedIn: boolean }>("account/lite-token", { token });
  }

  startEngineSetup(machine: string, input: SetupEngine | EngineSetupRequest): Promise<EngineSetupJob> {
    const body = typeof input === "string" ? { engine: input } : input;
    return this.post<EngineSetupJob>(`runners/${enc(machine)}/setup-engine`, body);
  }

  getEngineSetup(machine: string, jobId: string, signal?: AbortSignal): Promise<EngineSetupJob> {
    return this.get<EngineSetupJob>(`runners/${enc(machine)}/setup-engine/${enc(jobId)}`, undefined, signal);
  }

  getBriefingsSummary(signal?: AbortSignal): Promise<BriefingsSummaryResponse> {
    return this.get<BriefingsSummaryResponse>("plugins/briefings/summary", undefined, signal);
  }

  updateBriefingsConfig(request: BriefingsConfigUpdateRequest): Promise<BriefingsConfigView> {
    return this.post<BriefingsConfigView>("plugins/briefings/config", request);
  }

  generateBriefingsDigest(request: BriefingsDigestGenerateRequest): Promise<BriefingsDigestResponse> {
    return this.post<BriefingsDigestResponse>("plugins/briefings/digests", request);
  }

  getMemorySummary(signal?: AbortSignal): Promise<MemorySummaryResponse> {
    return this.get<MemorySummaryResponse>("plugins/memory/summary", undefined, signal);
  }

  getMemoryProfile(params?: MemoryProfileQuery, signal?: AbortSignal): Promise<MemoryProfileResponse> {
    return this.get<MemoryProfileResponse>("plugins/memory/profile", params && { ...params }, signal && { signal });
  }

  updateMemoryConfig(request: MemoryConfigUpdateRequest): Promise<MemoryConfigView> {
    return this.post<MemoryConfigView>("plugins/memory/config", request);
  }

  searchMemoryRecall(request: MemoryRecallSearchRequest, signal?: AbortSignal): Promise<MemoryRecallSearchResponse> {
    return this.post<MemoryRecallSearchResponse>("plugins/memory/search", request, signal && { signal });
  }

  mutateMemoryCue(request: MemoryCueActionRequest): Promise<MemorySummaryResponse> {
    return this.post<MemorySummaryResponse>("plugins/memory/cues", request);
  }

  getMemoryObservations(query?: MemoryObservationsQuery, signal?: AbortSignal): Promise<MemoryObservationsResponse> {
    return this.get<MemoryObservationsResponse>("plugins/memory/observations", query && { ...query }, signal && { signal });
  }

  getMemoryGrounding(query?: MemoryGroundingQuery, signal?: AbortSignal): Promise<MemoryGroundingResponse> {
    return this.get<MemoryGroundingResponse>("plugins/memory/grounding", query && { ...query }, signal && { signal });
  }

  getMemoryRevisions(query?: MemoryRevisionsQuery, signal?: AbortSignal): Promise<MemoryRevisionsResponse> {
    return this.get<MemoryRevisionsResponse>("plugins/memory/revisions", query && { ...query }, signal && { signal });
  }

  resolveMemoryConflict(request: MemoryConflictResolveRequest): Promise<MemoryRevisionReceiptView> {
    return this.post<MemoryRevisionReceiptView>("plugins/memory/conflicts/resolve", request);
  }

  getMemoryGraph(query?: MemoryGraphQuery, signal?: AbortSignal): Promise<MemoryGraphResponse> {
    return this.get<MemoryGraphResponse>("plugins/memory/graph", query && { ...query }, signal && { signal });
  }

  upsertMemoryGraphLink(request: MemoryGraphLinkRequest): Promise<MemoryConceptLinkView> {
    return this.post<MemoryConceptLinkView>("plugins/memory/graph/links", request);
  }

  getMemoryRetention(query?: MemoryRetentionQuery, signal?: AbortSignal): Promise<MemoryRetentionResponse> {
    return this.get<MemoryRetentionResponse>("plugins/memory/retention", query && { ...query }, signal && { signal });
  }

  reviewMemoryRetention(itemId: string, request: MemoryRetentionReviewRequest): Promise<MemoryRetentionReviewResponse> {
    return this.post<MemoryRetentionReviewResponse>(`plugins/memory/retention/${enc(itemId)}/review`, request);
  }

  getHealthPluginSummary(signal?: AbortSignal): Promise<HealthPluginSummaryResponse> {
    return this.get<HealthPluginSummaryResponse>("plugins/health/summary", undefined, signal);
  }

  updateHealthPluginConfig(request: HealthConfigUpdateRequest): Promise<HealthConfigView> {
    return this.post<HealthConfigView>("plugins/health/config", request);
  }

  getDarkPluginSummary(signal?: AbortSignal): Promise<DarkSummaryResponse> {
    return this.get<DarkSummaryResponse>("plugins/dark/summary", undefined, signal);
  }

  updateDarkPluginConfig(request: DarkConfigUpdateRequest): Promise<DarkConfigView> {
    return this.post<DarkConfigView>("plugins/dark/config", request);
  }

  /** Developer mode's Lab: the gates' receipts in the window (`GET /api/lab/trace`). */
  getLabTrace(query: LabTraceQuery = {}, signal?: AbortSignal): Promise<LabTrace> {
    return this.get<LabTrace>("lab/trace", { ...query }, signal && { signal });
  }

  labelLabReceipt(request: LabLabelRequest): Promise<LabLabel> {
    return this.post<LabLabel>("lab/labels", request);
  }

  getLabScoreboard(days?: number, signal?: AbortSignal): Promise<LabScoreboard> {
    return this.get<LabScoreboard>("lab/scoreboard", { days }, signal && { signal });
  }

  /** Re-decides the window under candidate thresholds; nothing live changes. */
  replayLab(request: LabReplayRequest): Promise<LabReplay> {
    return this.post<LabReplay>("lab/replay", request);
  }

  getPerceivePluginSummary(signal?: AbortSignal): Promise<PerceiveSummaryResponse> {
    return this.get<PerceiveSummaryResponse>("plugins/perceive/summary", undefined, signal && { signal });
  }

  updatePerceivePluginConfig(request: PerceiveConfigUpdateRequest): Promise<PerceiveConfigView> {
    return this.post<PerceiveConfigView>("plugins/perceive/config", request);
  }

  probePerceivePlugin(signal?: AbortSignal): Promise<PerceiveProbeResponse> {
    return this.get<PerceiveProbeResponse>("plugins/perceive/probe", undefined, signal && { signal });
  }

  reloadPerceiveCalibration(request: PerceiveCalibrationReloadRequest = {}): Promise<PerceiveCalibrationReloadResponse> {
    return this.post<PerceiveCalibrationReloadResponse>("plugins/perceive/calibration/reload", request);
  }

  getPerceiveDecisions(query?: PerceiveDecisionsQuery, signal?: AbortSignal): Promise<PerceiveDecisionsResponse> {
    return this.get<PerceiveDecisionsResponse>("plugins/perceive/decisions", query && { ...query }, signal && { signal });
  }

  analyzePerceive(request: PerceiveAnalyzeRequest): Promise<PerceiveAnalyzeResponse> {
    return this.post<PerceiveAnalyzeResponse>("plugins/perceive/analyze", request);
  }

  submitPerceiveFeedback(request: PerceiveFeedbackRequest): Promise<PerceiveFeedbackResponse> {
    return this.post<PerceiveFeedbackResponse>("plugins/perceive/feedback", request);
  }

  getPerceiveGrammar(signal?: AbortSignal): Promise<PerceiveGrammarResponse> {
    return this.get<PerceiveGrammarResponse>("plugins/perceive/grammar", undefined, signal && { signal });
  }

  getWakeSummary(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeSummaryResponse> {
    return this.get<WakeSummaryResponse>("plugins/wake/summary", query && { ...query }, signal && { signal });
  }

  getWakeReceipts(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeReceiptsResponse> {
    return this.get<WakeReceiptsResponse>("plugins/wake/receipts", query && { ...query }, signal && { signal });
  }

  getWakeFit(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeFitResponse> {
    return this.get<WakeFitResponse>("plugins/wake/fit", query && { ...query }, signal && { signal });
  }

  applyWakeFit(request: WakeFitApplyRequest = {}): Promise<WakeFitApplyResponse> {
    return this.post<WakeFitApplyResponse>("plugins/wake/fit/apply", request);
  }

  updateWakeConfig(request: WakeConfigUpdate): Promise<WakeConfigView> {
    return this.post<WakeConfigView>("plugins/wake/config", request);
  }

  getJisrPluginStatus(signal?: AbortSignal): Promise<JisrStatusResponse> {
    return this.get<JisrStatusResponse>("plugins/jisr/status", undefined, signal && { signal });
  }

  updateJisrPluginConfig(request: JisrConfigUpdateRequest): Promise<JisrConfigView> {
    return this.post<JisrConfigView>("plugins/jisr/config", request);
  }

  getExternalPlugins(signal?: AbortSignal): Promise<ExternalPluginsPage> {
    return this.get<ExternalPluginsPage>("plugins/external", undefined, signal && { signal });
  }

  installExternalPlugin(request: InstallExternalPluginRequest): Promise<InstallExternalPluginResponse> {
    return this.post<InstallExternalPluginResponse>("plugins/external/install", request);
  }

  approveExternalPlugin(id: string, request: ApproveExternalPluginRequest = {}): Promise<ExternalPluginRecord> {
    return this.post<ExternalPluginRecord>(`plugins/external/${enc(id)}/approve`, request);
  }

  updateExternalPlugin(id: string, request: UpdateExternalPluginRequest): Promise<ExternalPluginRecord> {
    return this.patch<ExternalPluginRecord>(`plugins/external/${enc(id)}`, request);
  }

  probeExternalPlugin(id: string): Promise<ProbeExternalPluginResponse> {
    return this.post<ProbeExternalPluginResponse>(`plugins/external/${enc(id)}/probe`);
  }

  deleteExternalPlugin(id: string): Promise<DeleteExternalPluginResponse> {
    return this.del<DeleteExternalPluginResponse>(`plugins/external/${enc(id)}`);
  }

  proxyExternalPlugin(id: string, request: ExternalPluginProxyRequest): Promise<ExternalPluginProxyResponse> {
    return this.post<ExternalPluginProxyResponse>(`plugins/external/${enc(id)}/proxy`, request);
  }

  postTheme(change: ThemeChange): Promise<ThemePage> {
    return this.post<ThemePage>("theme", change);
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
    return this.get<ChatPage>("history", { room, ...page }, { signal, ...T30 });
  }

  postTalk(body: TalkRequest): Promise<TalkResult> {
    return this.jsonRequest<TalkResult>("talk", {
      method: "POST",
      ...T30,
      body: JSON.stringify({ ...body, files: filesFor(body.files) }),
      ...(this.liteToken ? { headers: { "X-Ember-Lite-Token": this.liteToken } } : {}),
    });
  }

  steerThread(roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> {
    return this.post<ThreadSteerReply>(`rooms/${roomId}/steer`, { ...request, files: filesFor(request.files) }, T30);
  }

  branchMessage(messageId: number, request: BranchTaskRequest): Promise<BranchTaskReply> {
    return this.post<BranchTaskReply>(`messages/${messageId}/branch`, request, T30);
  }

  /** Starts (`start`) or sets aside (`dismiss`) a task the assistant proposed in a room. */
  settleProposal(roomId: number, proposalId: number, action: "start" | "dismiss"): Promise<ProposalReply> {
    return this.post<ProposalReply>(`rooms/${roomId}/proposals/${proposalId}/${action}`, {}, T30);
  }

  pinMessage(messageId: number): Promise<PinMessageReply> {
    return this.post<PinMessageReply>(`messages/${messageId}/pin`, {});
  }

  unpinMessage(messageId: number): Promise<PinMessageReply> {
    return this.del<PinMessageReply>(`messages/${messageId}/pin`);
  }

  markSeen(room: number): Promise<Reply> {
    return this.post<Reply>("seen", { room });
  }

  messageTrace(messageId: number, signal?: AbortSignal): Promise<MessageTrace> {
    return this.get<MessageTrace>(`messages/${messageId}/trace`, undefined, { signal });
  }

  roomCard(room: number): Promise<NodeCardResponse> {
    return this.get<NodeCardResponse>(`rooms/${room}/card`);
  }

  setRoomCard(room: number, request: SetNodeCardRequest): Promise<NodeCard> {
    return this.put<NodeCard>(`rooms/${room}/card`, request);
  }

  roomLinks(room: number): Promise<NodeLinksResponse> {
    return this.get<NodeLinksResponse>(`rooms/${room}/links`);
  }

  setRoomLink(room: number, request: SetNodeLinkRequest): Promise<SetNodeLinkReply> {
    return this.post<SetNodeLinkReply>(`rooms/${room}/links`, request);
  }

  dropRoomLink(room: number, linkId: number): Promise<DropNodeLinkReply> {
    return this.del<DropNodeLinkReply>(`rooms/${room}/links/${linkId}`);
  }

  // ---------------------------------------------------------------------------
  // Channels, rosters, stars and external connections (ADR 0045). A server a phase behind answers 404 here:
  // `isMissingRoute` tells the apps to say so instead of failing quietly.
  // ---------------------------------------------------------------------------

  /** Makes a `#` public or `🔒` private Channel with its first Agents and their modes. */
  createChannel(request: NewChannel): Promise<ScopeView> {
    return this.post<ScopeView>("channels", request);
  }

  /** A room as a Scope: its visibility, roster, star and external connections. */
  roomScope(room: number, signal?: AbortSignal): Promise<ScopeView> {
    return this.get<ScopeView>(`rooms/${room}/scope`, undefined, { signal });
  }

  /** Replaces a Scope's whole roster of Agents and their modes (and, with `visibility`, makes it `#` or `🔒`). */
  setRoomAgents(room: number, change: RosterChange): Promise<ScopeView> {
    return this.put<ScopeView>(`rooms/${room}/agents`, change);
  }

  /** Replaces a Scope's roster with strict Space and principal isolation (`PUT /api/rooms/{id}/roster`). */
  setRoomRoster(room: number, change: RosterChange): Promise<ScopeView> {
    return this.put<ScopeView>(`rooms/${room}/roster`, change);
  }

  /** Invites an Agent into a bounded Thread or Task as an isolated `thread_guest` (`POST /api/rooms/{id}/guests`). */
  inviteRoomGuest(room: number, request: NewThreadGuest): Promise<ScopeView> {
    return this.post<ScopeView>(`rooms/${room}/guests`, request);
  }

  /** Stars (or unstars) a Scope for the person. */
  starRoom(room: number, starred: boolean): Promise<ScopeView> {
    return starred ? this.put<ScopeView>(`rooms/${room}/star`, {}) : this.del<ScopeView>(`rooms/${room}/star`);
  }

  /** Lets someone from outside the Space into a Scope: a guest in a Thread or a Task, or a member of a Channel. */
  addExternalConnection(room: number, request: NewExternalConnection): Promise<ScopeView> {
    return this.post<ScopeView>(`rooms/${room}/external`, request);
  }

  /** Takes an external connection back. */
  removeExternalConnection(id: number): Promise<Reply> {
    return this.del<Reply>(`external/${id}`);
  }

  /** Permanently deletes a channel and its bounded child task threads (`DELETE /api/rooms/{id}`). */
  deleteRoom(room: number): Promise<Reply> {
    return this.del<Reply>(`rooms/${room}`);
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
      ...T60,
    });
    if (!res.ok) throw await this.readError(res);
    const reply = (await res.json()) as { text?: string };
    return reply.text ?? "";
  }

  async fetchBytes(path: string, signal?: AbortSignal): Promise<ArrayBuffer> {
    const res = await this.request(path, { method: "GET", signal, ...T60 });
    if (!res.ok) throw await this.readError(res);
    return res.arrayBuffer();
  }

  async fetchText(path: string, signal?: AbortSignal): Promise<string> {
    const res = await this.request(path, { method: "GET", signal, ...T60 });
    if (!res.ok) throw await this.readError(res);
    return res.text();
  }

  // ---------------------------------------------------------------------------
  // Runtime, Models, Accounts, Switches, Settings
  // ---------------------------------------------------------------------------

  applySettings(change: SettingsChange): Promise<Reply & OpenSecondState> {
    return this.post<Reply & OpenSecondState>("settings", change, T30);
  }

  getEmberName(signal?: AbortSignal): Promise<EmberName> {
    return this.get<EmberName>("ember/name", undefined, { signal });
  }

  renameEmber(name: string | null): Promise<EmberNameReply> {
    return this.post<EmberNameReply>("ember/name", { name });
  }

  getRoomTarget(room: number, signal?: AbortSignal): Promise<RoomTargetPage> {
    return this.get<RoomTargetPage>(`rooms/${room}/target`, undefined, { signal });
  }

  setRoomTarget(room: number, change: RoomTargetChange): Promise<RoomTargetPage> {
    return this.post<RoomTargetPage>(`rooms/${room}/target`, change);
  }

  getRoomNotifications(room: number, signal?: AbortSignal): Promise<RoomNotificationPage> {
    return this.get<RoomNotificationPage>(`rooms/${room}/notifications`, undefined, { signal });
  }

  patchRoomNotifications(room: number, patch: RoomNotificationPatch): Promise<RoomNotificationPage> {
    return this.patch<RoomNotificationPage>(`rooms/${room}/notifications`, patch);
  }

  getFacts(queryOrSignal?: { spaceId?: number } | AbortSignal, maybeSignal?: AbortSignal): Promise<FactsPage> {
    const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
    const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
    return this.get<FactsPage>("facts", query?.spaceId !== undefined ? { spaceId: query.spaceId } : undefined, signal);
  }

  getSwitches(signal?: AbortSignal): Promise<SwitchPage> {
    return this.get<SwitchPage>("switches", undefined, { signal });
  }

  setSwitch(action: SwitchAction): Promise<SwitchPage> {
    return this.post<SwitchPage>("switches", action, T30);
  }

  getEnvironments(signal?: AbortSignal): Promise<EnvironmentsPage> {
    return this.get<EnvironmentsPage>("environments", undefined, { signal, ...T30 });
  }

  checkEnvironment(id: string, kind: string): Promise<EnvironmentsPage> {
    return this.post<EnvironmentsPage>("environments/check", { id, kind }, T60);
  }

  chromeAction(action: ChromeAction): Promise<ChromeReply> {
    return this.post<ChromeReply>("chrome", action);
  }

  getMacStatus(signal?: AbortSignal): Promise<MacStatus> {
    return this.get<MacStatus>("mac", undefined, { signal, timeoutMs: 10_000 });
  }

  lockMac(): Promise<Reply> {
    return this.post<Reply>("mac/lock", {}, { timeoutMs: 15_000 });
  }

  getWhatsApp(signal?: AbortSignal): Promise<WhatsAppState> {
    return this.get<WhatsAppState>("whatsapp", undefined, { signal });
  }

  whatsappAction(request: WhatsAppRequest): Promise<WhatsAppLink | WhatsAppSwitched | WhatsAppState> {
    return this.post<WhatsAppLink | WhatsAppSwitched | WhatsAppState>("whatsapp", request, T30);
  }

  // ---------------------------------------------------------------------------
  // Canonical Threads (`/api/threads/*`)
  // ---------------------------------------------------------------------------

  listThreads(query: ThreadListQuery = {}, signal?: AbortSignal): Promise<ThreadListResponse> {
    return this.get<ThreadListResponse>("threads", query as QueryParams, signal);
  }

  createThread(request: CreateThreadRequest): Promise<ThreadDetail> {
    return this.post<ThreadDetail>("threads", request);
  }

  getThread(id: string | number, signal?: AbortSignal): Promise<ThreadDetail> {
    return this.get<ThreadDetail>(`threads/${enc(id)}`, undefined, signal);
  }

  updateThread(id: string | number, patch: UpdateThreadRequest): Promise<ThreadDetail> {
    return this.patch<ThreadDetail>(`threads/${enc(id)}`, patch);
  }

  sendThreadMessage(id: string | number, request: SendThreadMessageRequest): Promise<SendThreadMessageReply> {
    return this.post<SendThreadMessageReply>(`threads/${enc(id)}/messages`, { ...request, files: filesFor(request.files) }, T30);
  }

  updateThreadWork(id: string | number, patch: UpdateThreadWorkRequest): Promise<ThreadDetail> {
    return this.patch<ThreadDetail>(`threads/${enc(id)}/work`, patch);
  }

  assignThread(id: string | number, request: AssignThreadRequest): Promise<AssignThreadResponse> {
    return this.post<AssignThreadResponse>(`threads/${enc(id)}/assign`, request);
  }

  listThreadDelegations(id: string | number, signal?: AbortSignal): Promise<DelegationGroupListResponse> {
    return this.get<DelegationGroupListResponse>(`threads/${enc(id)}/delegations`, undefined, signal);
  }

  cancelThreadDelegation(id: string | number, request: CancelDelegationRequest = { mode: "cascade" }): Promise<CancelDelegationResponse> {
    return this.post<CancelDelegationResponse>(`threads/${enc(id)}/delegation/cancel`, request);
  }

  // ---------------------------------------------------------------------------
  // Tasks & Saved Views (Phase 3 ready)
  // ---------------------------------------------------------------------------

  async listTasks(query: TasksQuery = {}): Promise<Issue[]> {
    const page = await this.get<TasksPage>("tasks", {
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
    return this.post<NewTaskReply>("tasks", request);
  }

  patchTask(id: number, patch: TaskPatch): Promise<Issue> {
    return this.patch<Issue>(`${TASK_PATH}${id}`, patch);
  }

  getTask(id: number, signal?: AbortSignal): Promise<TaskPage> {
    return this.get<TaskPage>(`tasks/${id}`, undefined, { signal });
  }

  renameTask(id: number, title: string): Promise<Issue> {
    return this.patch<Issue>(`${TASK_PATH}${id}`, { title });
  }

  // ---------------------------------------------------------------------------
  // Goals Compass (`/api/goals`)
  // ---------------------------------------------------------------------------

  getGoalsCompass(signal?: AbortSignal): Promise<GoalCompass> {
    return this.get<GoalCompass>("goals/compass", undefined, signal);
  }

  patchGoal(id: number, patch: GoalPatch): Promise<Goal> {
    return this.patch<Goal>(`goals/${enc(id)}`, patch);
  }

  getGoalLinks(id: number, signal?: AbortSignal): Promise<GoalLinks> {
    return this.get<GoalLinks>(`goals/${enc(id)}/links`, undefined, signal);
  }

  putGoalLinks(id: number, links: GoalLinkWrite[]): Promise<GoalLinks> {
    return this.put<GoalLinks>(`goals/${enc(id)}/links`, { links });
  }

  addGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
    return this.post<GoalLinks>(`goals/${enc(id)}/links`, link);
  }

  deleteGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
    return this.del<GoalLinks>(`goals/${enc(id)}/links`, {
      targetKind: link.targetKind,
      targetId: link.targetId,
    });
  }

  snoozeGoalNudge(id: number, body?: SnoozeNudge): Promise<Goal> {
    return this.post<Goal>(`goals/${enc(id)}/nudge/snooze`, body ?? {});
  }

  messageTask(id: number, request: TaskMessageRequest): Promise<TaskMessageResult> {
    return this.post<TaskMessageResult>(`tasks/${id}/message`, { text: request.text, files: filesFor(request.files) }, T30);
  }

  // ---------------------------------------------------------------------------
  // Sessions & Approvals (Phase 3 ready)
  // ---------------------------------------------------------------------------

  async listSessions(filter: { task?: number; room?: number; direct?: boolean } = {}): Promise<RunnerSession[]> {
    const page = await this.get<{ sessions: RunnerSession[] }>("runner/sessions", {
      task: filter.task,
      room: filter.room,
      direct: filter.direct ? 1 : undefined,
    });
    return page.sessions;
  }

  startSession(request: NewSessionRequest): Promise<NewSessionResult> {
    return this.post<NewSessionResult>("runner/sessions", { ...request, files: filesFor(request.files) }, T60);
  }

  sessionTranscript(id: string, page: { after: number; limit?: number; agent?: string }): Promise<SessionTranscript> {
    return this.get<SessionTranscript>(`runner/sessions/${enc(id)}/transcript`, page, T30);
  }

  sendToSession(id: string, text: string, files: ChatFile[] = []): Promise<SessionSendResult> {
    return this.post<SessionSendResult>(`runner/sessions/${enc(id)}/send`, { text, files: filesFor(files) }, T30);
  }

  interruptSession(id: string): Promise<Reply & { running?: boolean }> {
    return this.post(`runner/sessions/${enc(id)}/interrupt`, {});
  }

  stopSession(id: string): Promise<Reply & { running?: boolean }> {
    return this.post(`runner/sessions/${enc(id)}/stop`, {});
  }

  sessionSettings(id: string, settings: SessionSettings): Promise<Reply & { session: SessionHead }> {
    return this.post(`runner/sessions/${enc(id)}/settings`, settings);
  }

  moveSessionToTask(id: string, task: number): Promise<SessionMoved> {
    return this.post<SessionMoved>(`runner/sessions/${enc(id)}/${SESSION_TASK_ROUTE}`, { task });
  }

  trackSession(id: string, request: TrackSessionRequest): Promise<TrackSessionReply> {
    return this.post<TrackSessionReply>(`runner/sessions/${enc(id)}/track`, request, T30);
  }

  listFolders<P extends string | undefined>(machine: RunnerMachine, path?: P): Promise<P extends string ? FolderListing : FolderRoots> {
    return this.get("runner/folders", { machine, path }, T30);
  }

  listBranches(machine: RunnerMachine, cwd: string): Promise<Branches> {
    return this.get<Branches>("runner/branches", { machine, cwd }, T30);
  }

  async listApprovals(query: ApprovalsQuery = {}, signal?: AbortSignal): Promise<Approval[]> {
    const page = await this.get<ApprovalsPage>("approvals", { state: query.state, agent: query.agent }, { signal });
    return page.approvals;
  }

  async getApproval(id: number, signal?: AbortSignal): Promise<Approval> {
    const reply = await this.get<ApprovalReply>(`approvals/${id}`, undefined, { signal });
    return reply.approval;
  }

  async decideApproval(id: number, decision: ApprovalDecision, payloadHash: string, reason?: string): Promise<Approval> {
    const reply = await this.post<ApprovalReply>(`approvals/${id}/decision`, {
      decision,
      payloadHash,
      ...(reason ? { reason } : {}),
    });
    return reply.approval;
  }

  async withdrawApproval(id: number, reason?: string): Promise<Approval> {
    const reply = await this.post<ApprovalReply>(`approvals/${id}/withdraw`, reason ? { reason } : {});
    return reply.approval;
  }

  /** Adds a ready-made teammate by its name (`product-friend`); servers without teammates answer 404 or 405. */
  importTeammate(slug: string): Promise<TeammateImportResult> {
    return this.post<TeammateImportResult>("teammates/import", { slug } satisfies TeammateImportRequest, T30);
  }

  // ---------------------------------------------------------------------------
  // Phase 4 Domains (Machines, Jobs, Scheduled, Calendar, Notes, Dark, Browser, Agents)
  // ---------------------------------------------------------------------------

  listMachines(signal?: AbortSignal, options: { history?: boolean } = {}): Promise<MachinesPage> {
    return this.get<MachinesPage>("machines", options.history === false ? { history: 0 } : undefined, { signal });
  }

  listJobs(signal?: AbortSignal, options: { fresh?: boolean } = {}): Promise<JobsPage> {
    return this.get<JobsPage>("jobs", options.fresh ? { fresh: 1 } : undefined, { signal });
  }

  stopJob(action: JobAction | { id: string }): Promise<JobsPage | Reply> {
    return this.post<JobsPage | Reply>("jobs/stop", { id: action.id }, T30);
  }

  clearJob(id: string): Promise<JobsPage | Reply> {
    return this.post<JobsPage | Reply>("jobs/clear", { id }, T30);
  }

  listRunners(signal?: AbortSignal): Promise<RunnersPage> {
    return this.get<RunnersPage>("runners", undefined, { signal });
  }

  createRunnerCode(server?: string | null): Promise<RunnerCode> {
    return this.post<RunnerCode>("runners/codes", server ? { server } : {});
  }

  /** Every provider instance on every device, with its health, and the drivers the server knows. */
  getProviders(signal?: AbortSignal): Promise<ProvidersPage> {
    return this.get<ProvidersPage>("providers", undefined, { signal });
  }

  /** Changes an instance's label, accent (`""` clears it) or whether it may be picked; returns the instance as stored. */
  patchProvider(device: string, id: string, patch: ProviderPatch): Promise<ProviderInstance> {
    return this.patch<ProviderInstance>(providerPath(device, id), patch);
  }

  /** Adds an instance on a device; returns it as stored. */
  createProvider(create: ProviderCreate): Promise<ProviderInstance> {
    return this.post<ProviderInstance>("providers", create);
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
    return this.get<AcpRegistryPage>("acp-registry", params, signal && { signal });
  }

  /** Installs an ACP Registry agent on `device` (202 approval_required or 201 installed). */
  installRegistryProvider(device: string, body: RegistryInstallRequest): Promise<RegistryInstallReply> {
    return this.post<RegistryInstallReply>(providerPath(device, "registry"), body, T120);
  }

  /** Updates an installed ACP Registry agent on `device` (202 approval_required or 200 installed). */
  updateRegistryProvider(device: string, id: string, body: RegistryUpdateRequest): Promise<RegistryInstallReply> {
    return this.post<RegistryInstallReply>(`${providerPath(device, id)}/update`, body, T120);
  }

  /** The composer's model picker for a room: instances, their models, favourites and the selection. */
  getPicker(room: number, signal?: AbortSignal): Promise<PickerPage> {
    return this.get<PickerPage>(`rooms/${room}/picker`, undefined, { signal });
  }

  /** Changes a room's selection or favourites; returns the page as the server checked it. */
  putPicker(room: number, change: PickerChange): Promise<PickerPage> {
    return this.put<PickerPage>(`rooms/${room}/picker`, change);
  }

  getPools(signal?: AbortSignal): Promise<PoolsPage> {
    return this.get<PoolsPage>("pools", undefined, { signal });
  }

  getPool(id: string, signal?: AbortSignal): Promise<PoolView> {
    return this.get<PoolView>(`pools/${enc(id)}`, undefined, { signal });
  }

  createPool(body: PoolWrite): Promise<PoolView> {
    return this.post<PoolView>("pools", body);
  }

  updatePool(id: string, body: PoolWrite): Promise<PoolView> {
    return this.put<PoolView>(`pools/${enc(id)}`, body);
  }

  deletePool(id: string): Promise<void> {
    return this.del<void>(`pools/${enc(id)}`);
  }

  getFailoverHistory(query: FailoverHistoryQuery = {}, signal?: AbortSignal): Promise<FailoverHistoryPage> {
    return this.get<FailoverHistoryPage>(
      "pools/failover-history",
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
    return this.get<ProviderPreferences>("providers/preferences", undefined, { signal });
  }

  saveProviderPreferences(prefs: ProviderPreferences): Promise<ProviderPreferences> {
    return this.put<ProviderPreferences>("providers/preferences", prefs);
  }

  getFactForgetPreview(id: string, signal?: AbortSignal): Promise<ForgetPreview> {
    return this.get<ForgetPreview>("facts/forget", { id }, { signal });
  }

  async exportMemory(signal?: AbortSignal): Promise<ArrayBuffer> {
    return this.fetchBytes("/api/memory/export", signal);
  }

  joinWaitlist(list: string): Promise<WaitlistEntry> {
    return this.put<WaitlistEntry>(`waitlist/${enc(list)}`, undefined);
  }

  getLoopReport(signal?: AbortSignal): Promise<LoopReport> {
    return this.get<LoopReport>("loop", undefined, { signal });
  }

  createAgent(request: NewAgentRequest): Promise<AgentPage> {
    return this.post<AgentPage>("agents", request);
  }

  deleteAgent(id: string): Promise<AgentsPage> {
    return this.del<AgentsPage>(`agents/${enc(id)}`);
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
    return this.get<ScheduledPage>("scheduled", undefined, { signal });
  }

  getCalendar(from: string, to: string, signal?: AbortSignal): Promise<CalendarPage> {
    return this.get<CalendarPage>("calendar", { from, to }, { signal, ...T30 });
  }

  listNotes(signal?: AbortSignal): Promise<NotesPage> {
    return this.get<NotesPage>("notes", undefined, { signal });
  }

  saveNote(note: NoteSave): Promise<NoteSaved> {
    return this.post<NoteSaved>("notes", note);
  }

  getDarkRoom(signal?: AbortSignal): Promise<DarkRoom> {
    return this.get<DarkRoom>("dark", undefined, { signal });
  }

  clearDarkRoom(): Promise<Reply> {
    return this.del<Reply>("dark");
  }

  browserSession(device: string): Promise<BrowserSession> {
    return this.get<BrowserSession>("browser/session", { device });
  }

  browserInput(input: BrowserInput): Promise<BrowserInfo> {
    return this.post<BrowserInfo>("browser/input", input);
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
    const page = await this.get<AgentsPage>("agents", params, signal);
    return page.agents;
  }

  getAgent(id: string, signal?: AbortSignal): Promise<AgentPage> {
    return this.get<AgentPage>(`agents/${enc(id)}`, undefined, { signal });
  }

  getAgentDm(id: string, signal?: AbortSignal): Promise<AgentDmResponse> {
    return this.get<AgentDmResponse>(`agents/${enc(id)}/dm`, undefined, { signal });
  }

  openAgentDm(id: string, request: AgentDmRequest = {}): Promise<AgentDmResponse> {
    return this.post<AgentDmResponse>(`agents/${enc(id)}/dm`, request);
  }

  updateAgent(id: string, change: AgentChange): Promise<AgentPage> {
    return this.patch<AgentPage>(`agents/${enc(id)}`, change);
  }

  replaceAgentPolicies(id: string, request: PoliciesRequest): Promise<AgentPage> {
    return this.put<AgentPage>(`agents/${enc(id)}/policies`, request);
  }

  updateAgentSupervision(id: string, change: AgentSupervisionChange): Promise<AgentPage> {
    return this.patch<AgentPage>(`agents/${enc(id)}/supervision`, change);
  }

  agentSupervisionAction(id: string, request: AgentSupervisionActionRequest): Promise<AgentSupervisionActionResponse> {
    return this.post<AgentSupervisionActionResponse>(`agents/${enc(id)}/supervision/action`, request);
  }

  async listApprovers(signal?: AbortSignal): Promise<Approver[]> {
    const page = await this.get<ApproversPage>("approvers", undefined, { signal });
    return page.approvers;
  }

  createApprover(approver: Approver): Promise<Approver> {
    return this.post<Approver>("approvers", approver);
  }

  async deleteApprover(id: string): Promise<Approver[]> {
    const page = await this.del<ApproversPage>(`approvers/${enc(id)}`);
    return page.approvers;
  }

  getTrustedRequesters(signal?: AbortSignal): Promise<TrustedRequestersPage> {
    return this.get<TrustedRequestersPage>("trusted-requesters", undefined, { signal });
  }

  replaceTrustedRequesters(request: TrustedRequestersPage): Promise<TrustedRequestersPage> {
    return this.put<TrustedRequestersPage>("trusted-requesters", request);
  }

  getClaudeCliStatus(query?: { binaryPath?: string; configDir?: string }, signal?: AbortSignal): Promise<ClaudeCliStatus> {
    const params: Record<string, string> = {};
    if (query?.binaryPath?.trim()) params.binaryPath = query.binaryPath.trim();
    if (query?.configDir?.trim()) params.configDir = query.configDir.trim();
    return this.get<ClaudeCliStatus>("agent/provider/claude", Object.keys(params).length > 0 ? params : undefined, {
      signal,
      timeoutMs: 15_000,
    });
  }

  getAgentProvider(signal?: AbortSignal): Promise<AgentProvider> {
    return this.get<AgentProvider>("agent/provider", undefined, { signal });
  }

  saveAgentProvider(request: ProviderRequest): Promise<AgentProvider> {
    return this.put<AgentProvider>("agent/provider", request, T30);
  }

  forgetAgentProvider(): Promise<AgentProvider> {
    return this.del<AgentProvider>("agent/provider");
  }

  testAgentProvider(request: ProviderRequest, timeoutMs = 30_000): Promise<ProviderTest> {
    return this.post<ProviderTest>("agent/provider/test", request, { timeoutMs });
  }

  getAgentPermissions(signal?: AbortSignal): Promise<AgentPermissions> {
    return this.get<AgentPermissions>("agent/permissions", undefined, { signal });
  }

  setAgentPermissions(request: AgentPermissionsRequest): Promise<AgentPermissions> {
    return this.put<AgentPermissions>("agent/permissions", request);
  }

  // ---------------------------------------------------------------------------
  // Spaces (`/api/spaces`)
  // ---------------------------------------------------------------------------

  listSpaces(signal?: AbortSignal): Promise<SpacesPage> {
    return this.get<SpacesPage>("spaces", undefined, signal);
  }

  createSpace(request: SpaceWrite): Promise<SpaceView> {
    return this.post<SpaceView>("spaces", request);
  }

  patchSpace(id: number, patch: SpacePatch): Promise<SpaceView> {
    return this.patch<SpaceView>(`spaces/${enc(id)}`, patch);
  }

  deleteSpace(id: number): Promise<void> {
    return this.del<void>(`spaces/${enc(id)}`);
  }

  // ---------------------------------------------------------------------------
  // Compute Routing (`/api/compute`, `/api/spaces/{id}/compute`, `/api/agents/{id}/brain`)
  // ---------------------------------------------------------------------------

  listComputePolicies(signal?: AbortSignal): Promise<ComputePoliciesPage> {
    return this.get<ComputePoliciesPage>("compute/policies", undefined, signal);
  }

  createComputePolicy(policy: ComputePolicyWrite): Promise<ComputePolicyView> {
    return this.post<ComputePolicyView>("compute/policies", policy);
  }

  upsertComputePolicy(id: string, policy: ComputePolicyWrite): Promise<ComputePolicyView> {
    return this.put<ComputePolicyView>(`compute/policies/${enc(id)}`, policy);
  }

  deleteComputePolicy(id: string): Promise<void> {
    return this.del<void>(`compute/policies/${enc(id)}`);
  }

  previewCompute(request: ComputePreviewRequest, signal?: AbortSignal): Promise<ComputePreviewResponse> {
    return this.post<ComputePreviewResponse>("compute/preview", request, signal);
  }

  getSpaceCompute(spaceId: number, signal?: AbortSignal): Promise<SpaceComputeView> {
    return this.get<SpaceComputeView>(`spaces/${enc(spaceId)}/compute`, undefined, signal);
  }

  putSpaceCompute(spaceId: number, body: SpaceComputeWrite): Promise<SpaceComputeView> {
    return this.put<SpaceComputeView>(`spaces/${enc(spaceId)}/compute`, body);
  }

  getAgentBrain(agentId: string, signal?: AbortSignal): Promise<AgentBrainView> {
    return this.get<AgentBrainView>(`agents/${enc(agentId)}/brain`, undefined, signal);
  }

  putAgentBrain(agentId: string, body: AgentBrainWrite): Promise<AgentBrainView> {
    return this.put<AgentBrainView>(`agents/${enc(agentId)}/brain`, body);
  }

  // ---------------------------------------------------------------------------
  // Connections (`/api/connections`, catalog, inbound MCP, Chrome discovery)
  // ---------------------------------------------------------------------------

  listConnections(query?: ConnectionsQuery, signal?: AbortSignal): Promise<ConnectionsPage> {
    return this.get<ConnectionsPage>("connections", query ? { space: query.space, kind: query.kind } : undefined, signal);
  }

  getConnection(id: string, signal?: AbortSignal): Promise<ConnectionView> {
    return this.get<ConnectionView>(`connections/${enc(id)}`, undefined, signal);
  }

  patchConnection(id: string, patch: ConnectionPatch): Promise<ConnectionView> {
    return this.patch<ConnectionView>(`connections/${enc(id)}`, patch);
  }

  deleteConnection(id: string): Promise<void> {
    return this.del<void>(`connections/${enc(id)}`);
  }

  getConnectionActivity(id: string, query?: ConnectionActivityQuery, signal?: AbortSignal): Promise<ConnectionActivityPage> {
    return this.get<ConnectionActivityPage>(
      `connections/${enc(id)}/activity`,
      query?.before !== undefined ? { before: query.before } : undefined,
      signal,
    );
  }

  getConnectionDependencies(id: string, signal?: AbortSignal): Promise<ConnectionDependenciesPage> {
    return this.get<ConnectionDependenciesPage>(`connections/${enc(id)}/dependencies`, undefined, signal);
  }

  reauthConnection(id: string): Promise<ConnectionFlow> {
    return this.post<ConnectionFlow>(`connections/${enc(id)}/reauth`);
  }

  startOAuthConnection(start: ConnectionStart): Promise<ConnectionFlow> {
    return this.post<ConnectionFlow>("connections/oauth/start", start);
  }

  getConnectionFlow(flowId: string, signal?: AbortSignal): Promise<ConnectionFlow> {
    return this.get<ConnectionFlow>(`connections/flows/${enc(flowId)}`, undefined, signal);
  }

  probeMcpServer(request: McpProbeRequest, signal?: AbortSignal): Promise<McpProbe> {
    return this.post<McpProbe>("connections/mcp/probe", request, { signal, ...T30 });
  }

  async addMcpConnection(request: McpAddRequest): Promise<McpAddResult> {
    const res = await this.request("/api/connections/mcp", {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/json",
      },
      body: JSON.stringify(request),
      ...T30,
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
    return this.post<ConnectionView>("connections/imap", request, T30);
  }

  getConnectionsCatalog(query?: CatalogQuery, signal?: AbortSignal): Promise<CatalogPage> {
    return this.get<CatalogPage>(
      "connections/catalog",
      query ? { category: query.category, q: query.q, space: query.space } : undefined,
      signal,
    );
  }

  getConnectionsSuggestions(query?: SuggestionsQuery, signal?: AbortSignal): Promise<SuggestionsPage> {
    return this.get<SuggestionsPage>("connections/suggestions", query?.space !== undefined ? { space: query.space } : undefined, signal);
  }

  listConnectorRequests(signal?: AbortSignal): Promise<ConnectorRequestsPage> {
    return this.get<ConnectorRequestsPage>("connections/requests", undefined, signal);
  }

  createConnectorRequest(request: ConnectorRequestWrite): Promise<ConnectorRequestView> {
    return this.post<ConnectorRequestView>("connections/requests", request);
  }

  deleteConnectorRequest(id: number): Promise<void> {
    return this.del<void>(`connections/requests/${enc(id)}`);
  }

  getConnectorRouting(connector: string, signal?: AbortSignal): Promise<ConnectorRoutingView> {
    return this.get<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, undefined, signal);
  }

  putConnectorRouting(connector: string, body: ConnectorRoutingWrite): Promise<ConnectorRoutingView> {
    return this.put<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, body);
  }

  patchConnectorRouting(connector: string, body: ConnectorRoutingPatch): Promise<ConnectorRoutingView> {
    return this.patch<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, body);
  }

  listInboundClients(signal?: AbortSignal): Promise<InboundClientsPage> {
    return this.get<InboundClientsPage>("connections/inbound", undefined, signal);
  }

  createInboundClient(request: InboundClientCreate): Promise<InboundClientCreated> {
    return this.post<InboundClientCreated>("connections/inbound", request);
  }

  revokeInboundClient(id: number): Promise<void> {
    return this.del<void>(`connections/inbound/${enc(id)}`);
  }

  getInboundMemoryConfig(signal?: AbortSignal): Promise<InboundMemoryConfig> {
    return this.get<InboundMemoryConfig>("connections/inbound/memory", undefined, signal);
  }

  updateInboundMemoryConfig(config: InboundMemoryConfig): Promise<InboundMemoryConfig> {
    return this.put<InboundMemoryConfig>("connections/inbound/memory", config);
  }

  listDiscoveredChromeProfiles(signal?: AbortSignal): Promise<DiscoveredChromeProfilesPage> {
    return this.get<DiscoveredChromeProfilesPage>("chrome/discovered", undefined, signal);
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
    return this.get<OnboardingStateResponse>("onboarding", undefined, signal);
  }

  seedOnboarding(): Promise<OnboardingSeedResponse> {
    return this.post<OnboardingSeedResponse>("onboarding/seed");
  }

  openOnboardingStep(stepId: OnboardingStepId): Promise<OnboardingOpenStepResponse> {
    return this.post<OnboardingOpenStepResponse>(`onboarding/steps/${enc(stepId)}/open`);
  }

  applyOnboardingStepAction(stepId: OnboardingStepId, action: OnboardingStepAction): Promise<OnboardingStateResponse> {
    return this.post<OnboardingStateResponse>(`onboarding/steps/${enc(stepId)}`, { action });
  }

  dismissOnboarding(): Promise<OnboardingStateResponse> {
    return this.post<OnboardingStateResponse>("onboarding/dismiss");
  }

  // ---------------------------------------------------------------------------
  // Sealed Workspace Transfer & Primary Promotion (`/api/workspace/*`)
  // ---------------------------------------------------------------------------

  createWorkspaceTransferCode(request: TransferCodeRequest = {}): Promise<TransferCodeResponse> {
    return this.post<TransferCodeResponse>("workspace/transfer-code", request);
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
    return this.post<WorkspaceHandoverResponse>("workspace/handover", request);
  }

  startWorkspaceMigration(request: StartMigrationRequest): Promise<WorkspaceMigrationJob> {
    return this.post<WorkspaceMigrationJob>("workspace/migrations", request, T30);
  }

  getWorkspaceMigration(id: string, signal?: AbortSignal): Promise<WorkspaceMigrationJob> {
    return this.get<WorkspaceMigrationJob>(`workspace/migrations/${enc(id)}`, undefined, signal);
  }

  followWorkspaceMigration(id: string, options: FollowWorkspaceMigrationOptions): Promise<void> {
    return this.followTerminalSse<WorkspaceMigrationEvent>(`/api/workspace/migrations/${enc(id)}/events`, options, {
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
    return this.get<ProvisionProvidersResponse>("provisioning/providers", undefined, signal);
  }

  renderProvisionTemplate(request: RenderProvisionRequest): Promise<RenderProvisionResponse> {
    return this.post<RenderProvisionResponse>("provisioning/render", request, T30);
  }

  startProvisionRun(request: CreateProvisionRunRequest): Promise<ProvisionRunSnapshot> {
    return this.post<ProvisionRunSnapshot>("provisioning/runs", request, T30);
  }

  listProvisionRuns(signal?: AbortSignal): Promise<ProvisionRunsPage> {
    return this.get<ProvisionRunsPage>("provisioning/runs", undefined, signal);
  }

  getProvisionRun(id: string, signal?: AbortSignal): Promise<ProvisionRunSnapshot> {
    return this.get<ProvisionRunSnapshot>(`provisioning/runs/${enc(id)}`, undefined, signal);
  }

  followProvisionRun(id: string, options: FollowProvisionRunOptions): Promise<void> {
    return this.followTerminalSse<ProvisionProgressEvent>(`/api/provisioning/runs/${enc(id)}/events`, options, {
      eventName: SSE_EVENTS.PROVISION,
      decode: decodeProvisionProgressEvent,
      seqOf: (ev) => ev.sequence,
      isTerminal: isProvisionEventClosing,
    });
  }

  destroyProvisionRun(id: string, request: DestroyProvisionRunRequest = {}): Promise<DestroyProvisionRunResponse> {
    return this.post<DestroyProvisionRunResponse>(`provisioning/runs/${enc(id)}/destroy`, request, {
      ...T60,
    });
  }

  async deleteProvisionRun(id: string, options?: { apiToken?: string }): Promise<DeleteProvisionRunResponse> {
    const headers: Record<string, string> = { Accept: "application/json" };
    if (options?.apiToken?.trim()) {
      headers[PROVIDER_API_TOKEN_HEADER] = options.apiToken.trim();
    }
    const res = await this.request(`/api/provisioning/runs/${enc(id)}`, {
      method: "DELETE",
      headers,
      ...T60,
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
    return this.get<CloudVmsPage>("cloud/vms", undefined, signal);
  }

  createCloudVm(request: CreateCloudVmRequest): Promise<CloudVmSnapshot> {
    return this.post<CloudVmSnapshot>("cloud/vms", request);
  }

  getCloudVm(id: string, signal?: AbortSignal): Promise<CloudVmSnapshot> {
    return this.get<CloudVmSnapshot>(`cloud/vms/${enc(id)}`, undefined, signal);
  }

  wakeCloudVm(id: string, request: CloudVmWakeRequest = {}): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/wake`, request);
  }

  sleepCloudVm(id: string, request: CloudVmSleepRequest = {}): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/sleep`, request);
  }

  cloudVmActivity(id: string, request: CloudVmActivityRequest): Promise<CloudVmActionResponse> {
    return this.post<CloudVmActionResponse>(`cloud/vms/${enc(id)}/activity`, request);
  }

  deleteCloudVm(id: string): Promise<DeleteCloudVmResponse> {
    return this.del<DeleteCloudVmResponse>(`cloud/vms/${enc(id)}`);
  }

  listScreenSessions(signal?: AbortSignal): Promise<ScreenSessionsPage> {
    return this.get<ScreenSessionsPage>("screen/sessions", undefined, signal);
  }

  createScreenSession(request: CreateScreenSessionRequest): Promise<CreateScreenSessionResponse> {
    return this.post<CreateScreenSessionResponse>("screen/sessions", request);
  }

  getScreenSession(id: string, signal?: AbortSignal): Promise<ScreenSessionSnapshot> {
    return this.get<ScreenSessionSnapshot>(`screen/sessions/${enc(id)}`, undefined, signal);
  }

  sendScreenSignal(id: string, request: ScreenSignalRequest): Promise<ScreenSignalResponse> {
    return this.post<ScreenSignalResponse>(`screen/sessions/${enc(id)}/signal`, request);
  }

  takeoverScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
    return this.post<ScreenControlActionResponse>(`screen/sessions/${enc(id)}/takeover`, request);
  }

  handbackScreenSession(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
    return this.post<ScreenControlActionResponse>(`screen/sessions/${enc(id)}/handback`, request);
  }

  closeScreenSession(id: string): Promise<CloseScreenSessionResponse> {
    return this.del<CloseScreenSessionResponse>(`screen/sessions/${enc(id)}`);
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
