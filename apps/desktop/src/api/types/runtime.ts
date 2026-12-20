import type { Instant } from "./common.ts";

export interface EmberName {
  name: string;
  custom: boolean;
  at: Instant | null;
}

export interface EmberNameReply extends EmberName {
  ok?: boolean;
  error?: string;
}

export interface PinnedTarget {
  machine: string;
  cwd: string;
  worktree?: boolean;
}

export type RoomTarget = "auto" | PinnedTarget;

export interface TargetBadge {
  label: string;
  machine?: string | null;
  folder?: string | null;
  online: boolean;
  own: boolean;
  waiting?: boolean;
}

export interface TargetHut {
  machine: string;
  label: string;
  online: boolean;
  acp?: boolean;
}

/** Engines a device can be set up with: `acp` is the legacy alias for `antigravity`. */
export type SetupEngine = "acp" | "claude" | "codex" | "antigravity";

export type EngineSetupErrorCode =
  | "cli_not_found"
  | "install_failed"
  | "login_failed"
  | "login_timeout"
  | "login_cancelled"
  | "device_auth_unavailable"
  | "not_signed_in"
  | "unknown_space"
  | "runner_unreachable"
  | (string & {});

export interface EngineSetupRequest {
  engine: SetupEngine;
  spaceId?: number;
  spaces?: number[];
}

export interface UnavailableModel {
  model: string;
  why: string;
  missingEngine?: SetupEngine;
  /** Device id for setup calls. */
  machine?: string;
  deviceLabel?: string;
  canAutoSetup?: boolean;
  /** Another online device that already runs this model. */
  fallbackMachine?: string;
  fallbackLabel?: string;
}

export type EngineSetupState = "running" | "ready" | "sign_in" | "failed";
export type EngineSetupStepState = "todo" | "doing" | "done" | "failed" | "skipped";

export interface EngineSetupStep {
  id: string;
  title: string;
  state: EngineSetupStepState;
  detail?: string | null;
}

/** `POST /api/runners/{machine}/setup-engine` and its poll route. */
export interface EngineSetupJob {
  jobId: string;
  machine: string;
  deviceLabel: string;
  engine: SetupEngine;
  state: EngineSetupState;
  steps: EngineSetupStep[];
  signInUrl?: string | null;
  signInCode?: string | null;
  message?: string | null;
  errorCode?: EngineSetupErrorCode | null;
  spaces?: number[];
  startedAt: string;
  finishedAt?: string | null;
}

export interface RoomTargetPage {
  room: number;
  target: RoomTarget;
  current: TargetBadge;
  pinnable: boolean;
  why?: string | null;
  huts: TargetHut[];
  unavailable?: UnavailableModel[];
}

export interface RoomTargetChange {
  target?: RoomTarget | null;
  serverOnce?: boolean;
}

export interface Account {
  id?: string | null;
  email?: string | null;
  plan?: string | null;
  loggedIn?: boolean | null;
  used5h?: number | null;
  resets5h?: Instant | null;
  used7d?: number | null;
  resets7d?: Instant | null;
  limitedUntil?: Instant | null;
  at?: Instant | null;
}

export interface ClaudeAccount {
  id: string;
  name: string;
  email?: string | null;
  loggedIn?: boolean | null;
  used5h?: number | null;
  used7d?: number | null;
  resets5h?: Instant | null;
  resets7d?: Instant | null;
  limitedUntil?: Instant | null;
  checked?: Instant | null;
  machine?: string | null;
  place?: string | null;
  scope?: string | null;
  enabled?: boolean | null;
}

export interface AssistantAccount {
  on?: string | null;
  pin?: string | null;
  mode?: string | null;
  pinOut?: boolean | null;
}

export interface UsageRow {
  id: string;
  name: string;
  scope?: string | null;
  loggedIn?: boolean | null;
  used5h?: number | null;
  resets5h?: Instant | null;
  used7d?: number | null;
  resets7d?: Instant | null;
  limitedUntil?: Instant | null;
  checked?: Instant | null;
  places?: string[] | null;
  best?: boolean | null;
}

export type ProviderKind =
  "claude" | "anthropic" | "deepseek" | "openrouter" | "ollama" | "anthropic-compatible" | "openai" | "openai-compatible" | (string & {});

export type ClaudeCliState = "not_installed" | "installed_not_logged_in" | "ready" | "error";

export interface ClaudeCliStatus {
  state: ClaudeCliState;
  binaryPath?: string;
  version?: string;
  loggedIn: boolean;
  authMethod?: string;
  subscription?: string;
  email?: string;
  orgName?: string;
  configDir?: string;
  detail?: string;
}

export interface ClaudeStatusQuery {
  binaryPath?: string;
  configDir?: string;
}

export interface ProviderRequest {
  provider: ProviderKind;
  apiKey?: string;
  baseUrl?: string;
  model?: string;
  fastModel?: string;
  binaryPath?: string;
  configDir?: string;
}

export interface AgentProvider {
  provider?: ProviderKind;
  keySet: boolean;
  keyHint?: string;
  baseUrl?: string;
  model?: string;
  fastModel?: string;
  binaryPath?: string;
  configDir?: string;
  checkedAt?: Instant;
  usable: boolean;
  inUse: boolean;
}

export interface ProviderModel {
  id: string;
  name?: string;
}

export interface ProviderTest {
  checked: boolean;
  models: ProviderModel[];
  claude?: ClaudeCliStatus;
}
