import type { Instant } from "./common.ts";

// ── Spaces (`/api/spaces`) ───────────────────────────────────────────────────

export interface SpaceView {
  id: number;
  name: string;
  kind: string;
  personal: boolean;
  slug?: string | null;
  description?: string | null;
  accent?: string | null;
  defaultModel?: string | null;
  home?: number | null;
  createdAt: Instant;
}

export interface SpacesPage {
  spaces: SpaceView[];
}

export interface SpaceWrite {
  name: string;
  slug?: string | null;
  description?: string | null;
  accent?: string | null;
  defaultModel?: string | null;
}

export interface SpacePatch {
  name?: string | null;
  slug?: string | null;
  description?: string | null;
  accent?: string | null;
  defaultModel?: string | null;
}

// ── Connections (`/api/connections`) ─────────────────────────────────────────

export type ConnectionKind = "app" | "mcp" | "ai" | "device" | (string & {});

export type ConnectionStatus = "connected" | "needs_you" | "read_only" | "paused" | "asleep" | (string & {});

export type GroupPolicy = "allow" | "ask" | "never" | (string & {});

export interface ConnectionHealthView {
  status: string;
  lastOkAt?: Instant | null;
  consecutiveFailures?: number;
  nextRetryAt?: Instant | null;
  lastError?: string | null;
}

export interface ConnectionGroupView {
  id: string;
  label: string;
  policy: GroupPolicy;
  defaultPolicy: GroupPolicy;
  fixedCore?: boolean;
}

export interface ConnectionPause {
  at?: Instant | null;
  by?: string | null;
}

export interface DiscoveredResourceView {
  kind: string;
  id: string;
  title: string;
  description?: string | null;
  metadata?: Record<string, unknown>;
}

export interface ConnectionDiscovery {
  summary: string;
  counts?: Record<string, number>;
  items?: DiscoveredResourceView[];
}

export interface ConnectionDependents {
  tasks: number;
  steps: number;
  routines: number;
}

export interface ConnectionAlert {
  kind: string;
  connection: string;
  task: number;
  title: string;
  snoozed: boolean;
  action: string;
  reauth: string;
}

export interface ImpactTask {
  id: number;
  key: string;
  title: string;
  status: string;
}

export interface ImpactStep {
  task: number;
  step: number;
  title: string;
  state: string;
  blocked: boolean;
}

export interface ImpactRoutine {
  id: string;
  label: string;
  capability: string;
  line: string;
}

export interface ConnectionImpact {
  tasks: ImpactTask[];
  steps: ImpactStep[];
  routines: ImpactRoutine[];
}

export interface ConnectionView {
  id: string;
  kind: ConnectionKind;
  connector: string;
  label: string;
  account?: string | null;
  spaces: number[];
  allSpaces?: boolean;
  state: ConnectionStatus;
  auth: string;
  paused?: ConnectionPause | null;
  snoozedUntil?: Instant | null;
  health?: ConnectionHealthView | null;
  groups: ConnectionGroupView[];
  scope?: unknown;
  actionsThisWeek: number;
  legacy?: boolean;
  dependents?: ConnectionDependents;
  alert?: ConnectionAlert | null;
  impact?: ConnectionImpact | null;
  discovery?: ConnectionDiscovery | null;
}

export interface DependencyLinkView {
  subjectKind: string;
  subjectId: string;
  connection: string;
  capability: string;
  origin: string;
  createdAt: Instant;
  lastUsedAt?: Instant | null;
}

export interface ConnectionDependenciesPage {
  links: DependencyLinkView[];
}

export interface ConnectionKpis {
  connected: number;
  needsYou: number;
  actionsThisWeek: number;
  sentWithoutOk: number;
  sentUnderStandingOk: number;
}

export interface ConnectionsPage {
  connections: ConnectionView[];
  kpis: ConnectionKpis;
}

export interface ConnectionsQuery {
  space?: number;
  kind?: string;
}

export interface ConnectionPatch {
  label?: string | null;
  paused?: boolean | null;
  snoozedUntil?: string | null;
  spaces?: number[] | null;
  allSpaces?: boolean | null;
  scope?: unknown;
  groups?: Record<string, GroupPolicy> | null;
}

export interface ConnectionActivity {
  id: number;
  at: Instant;
  group: string;
  tool: string;
  space: string;
  decision: string;
  task?: string | null;
  agent: string;
  inboundClient?: string | null;
  standingOk?: boolean;
  asOwner?: boolean;
}

export interface ConnectionActivityPage {
  rows: ConnectionActivity[];
}

export interface ConnectionActivityQuery {
  before?: number;
}

export interface ConnectionLifecycle {
  event: string;
  reason: string;
  blockedSteps?: number;
  resumedSteps?: number;
  alert?: ConnectionAlert | null;
}

export type ConnectionEventKind =
  | "connection.changed"
  | "connection.removed"
  | "connection.flow"
  | "connection.auth_expired"
  | "connection.recovered"
  | "connection.routing_changed";

export type WhenUnsurePolicy = "ask" | "default";

export type StarterRulePreset = "read_only" | "copy_from";

export interface ConnectorRoutingView {
  connector: string;
  priorityOrder: string[];
  replyUsesOriginal: boolean;
  projectDefaults: Record<string, string>;
  whenUnsure: WhenUnsurePolicy;
  updatedAt?: Instant | null;
}

export interface ConnectorRoutingWrite {
  priorityOrder: string[];
  replyUsesOriginal: boolean;
  projectDefaults: Record<string, string>;
  whenUnsure: WhenUnsurePolicy;
}

export interface ConnectorRoutingPatch {
  priorityOrder?: string[] | null;
  replyUsesOriginal?: boolean | null;
  setProjectDefaults?: Record<string, string> | null;
  clearProjectDefaults?: string[] | null;
  whenUnsure?: WhenUnsurePolicy | null;
}

export interface AccountPickerOption {
  connectionId: string;
  label: string;
  account?: string | null;
  reason?: string | null;
  recommended?: boolean;
}

export interface AccountPickerBlock {
  requestId: string;
  connector: string;
  connectorLabel: string;
  question: string;
  summary?: string | null;
  actionVerb?: string | null;
  previewLabel?: string | null;
  previewBody?: string | null;
  projectKey?: string | null;
  projectLabel?: string | null;
  approvalId?: number | null;
  approvalPayloadHash?: string | null;
  taskId?: number | null;
  options: AccountPickerOption[];
  resolvedConnectionId?: string | null;
}

export interface ConnectionEvent {
  id: string;
  connection?: ConnectionView | null;
  flow?: ConnectionFlow | null;
  lifecycle?: ConnectionLifecycle | null;
  routing?: ConnectorRoutingView | null;
}

// ── Sign-in flows (Auth Broker) ──────────────────────────────────────────────

export type FlowState = "pending" | "completed" | "failed" | "expired" | (string & {});

export interface ConnectionFlow {
  flowId: string;
  connectionId: string;
  authorizeUrl: string;
  state: FlowState;
  error?: string | null;
  startedAt: Instant;
  expiresAt: Instant;
}

export interface OAuthClientCredentials {
  clientId: string;
  clientSecret?: string | null;
}

export interface ConnectionStart {
  connector: string;
  name?: string | null;
  label?: string | null;
  spaces?: number[] | null;
  send?: boolean | null;
  write?: boolean | null;
  scope?: unknown;
  client?: OAuthClientCredentials | null;
  starterRules?: StarterRulePreset | null;
  copyRulesFrom?: string | null;
  projects?: string[] | null;
}

// ── Native IMAP / SMTP ───────────────────────────────────────────────────────

export type ImapTlsMode = "implicit" | "start_tls";

export interface ImapEndpointInput {
  host: string;
  port: number;
  tls?: ImapTlsMode;
}

export interface ImapConnectRequest {
  preset: string;
  username: string;
  appPassword: string;
  name?: string | null;
  label?: string | null;
  imap?: ImapEndpointInput | null;
  smtp?: ImapEndpointInput | null;
  enableSmtp?: boolean | null;
  fromAddress?: string | null;
  displayName?: string | null;
  draftsFolder?: string | null;
  spaces?: number[] | null;
  scope?: unknown;
  starterRules?: StarterRulePreset | null;
  copyRulesFrom?: string | null;
  projects?: string[] | null;
}

// ── Outbound MCP servers ─────────────────────────────────────────────────────

export type McpAuthMode = "oauth" | "api_key" | "none" | (string & {});

export interface McpProbeRequest {
  url?: string | null;
  command?: string | null;
  args?: string[];
  env?: Record<string, string>;
}

export interface McpServerInfoView {
  name: string;
  version?: string | null;
  title?: string | null;
}

export interface McpToolView {
  name: string;
  group: string;
  description?: string | null;
}

export interface McpGroupView {
  id: string;
  tools: number;
  defaultPolicy: GroupPolicy;
}

export interface McpProbe {
  transport: string;
  serverInfo?: McpServerInfoView | null;
  auth: McpAuthMode;
  tools: McpToolView[];
  groups: McpGroupView[];
  install?: boolean;
}

export interface McpAddRequest extends McpProbeRequest {
  name?: string | null;
  label?: string | null;
  spaces?: number[] | null;
  apiKey?: string | null;
  confirmInstall?: boolean | null;
}

export type McpAddResult = { kind: "ready"; connection: ConnectionView } | { kind: "sign_in"; flow: ConnectionFlow };

// ── Browse catalog, requests & suggestions ───────────────────────────────────

export interface CatalogQuery {
  category?: string;
  q?: string;
  space?: number;
}

export interface CatalogGroup {
  id: string;
  label: string;
  defaultPolicy: GroupPolicy;
  fixedCore?: boolean;
}

export interface CatalogEntry {
  id: string;
  title: string;
  description: string;
  kind: string;
  category: string;
  source: string;
  url?: string | null;
  authModes: string[];
  capabilities: string[];
  actionGroups: CatalogGroup[];
  tags: string[];
  starterPrompts: string[];
  connected: boolean;
  connectionIds: string[];
}

export interface CatalogCategory {
  id: string;
  label: string;
  count: number;
}

export interface CatalogPage {
  space: number;
  categories: CatalogCategory[];
  entries: CatalogEntry[];
}

export interface ConnectorRequestWrite {
  name: string;
  url?: string | null;
  notes?: string | null;
  category?: string | null;
}

export interface ConnectorRequestView {
  id: number;
  name: string;
  url?: string | null;
  notes?: string | null;
  category?: string | null;
  status: string;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface ConnectorRequestsPage {
  requests: ConnectorRequestView[];
}

export interface SuggestionsQuery {
  space?: number;
}

export interface SuggestedConnector {
  entry: CatalogEntry;
  reason: string;
  score: number;
}

export interface StarterPrompt {
  prompt: string;
  connector: string;
  connectionId: string;
}

export interface SuggestionsPage {
  space: number;
  recommendedConnectors: SuggestedConnector[];
  starterPrompts: StarterPrompt[];
}

// ── Inbound `/mcp/external` gateway ──────────────────────────────────────────

export type InboundScope = "mcp:read" | "mcp:tools" | "memory:read" | "memory:write" | (string & {});

export type InboundMemoryPermission = "off" | "read" | "read_write";

export interface InboundMemoryConfig {
  externalMemoryEnabled: boolean;
  allowedSpaces: number[];
}

export interface InboundClientView {
  id: number;
  name: string;
  clientId: string;
  spaces: number[];
  scopes: InboundScope[];
  createdAt: Instant;
  lastUsedAt?: Instant | null;
  revokedAt?: Instant | null;
  active: boolean;
}

export interface InboundClientsPage {
  clients: InboundClientView[];
  resource: string;
}

export interface InboundClientCreate {
  name: string;
  spaces: number[];
  scopes?: InboundScope[] | null;
}

export interface InboundClientCreated {
  client: InboundClientView;
  token: string;
  resource: string;
}

// ── Chrome Local State discovery ─────────────────────────────────────────────

export interface DiscoveredChromeProfile {
  browser: string;
  browserLabel: string;
  profileDir: string;
  name: string;
  gaiaEmail?: string | null;
  isActive?: boolean;
  isDefault?: boolean;
  machine?: string | null;
  paired?: boolean;
  profileId?: number | null;
  connectionId?: string | null;
}

export interface DiscoveredChromeProfilesPage {
  profiles: DiscoveredChromeProfile[];
}
