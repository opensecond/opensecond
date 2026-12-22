import type { AccountPickerBlock } from "./connections.ts";
import type { ChatMsg, SuggestedReply } from "./chat.ts";
import type { Instant } from "./common.ts";
import type { DelegationGroupBlock } from "./delegation.ts";

export type OnboardingStage = "new" | "active";

export type OnboardingStepId =
  "connect_ai" | "connect_apps" | "first_task" | "meet_agents" | "memory" | "hosting_devices" | "phone_app" | "spaces" | "goals";

export type OnboardingStepStatus = "todo" | "done" | "skipped";

export type OnboardingStepAction = "ack" | "skip" | "reset";

export interface OnboardingStepActionRequest {
  action: OnboardingStepAction;
}

export type OnboardingStepOpenMode = "instant_block" | "guided_prompt";

export type HostingMode = "local" | "self_hosted" | "hosted";

export interface OnboardingStepState {
  id: OnboardingStepId;
  title: string;
  summary: string;
  optional: boolean;
  status: OnboardingStepStatus;
  liveDone: boolean;
  detail: string;
  canAck: boolean;
}

export interface OnboardingStateResponse {
  stage: OnboardingStage;
  doneCount: number;
  totalCount: number;
  requiredDoneCount: number;
  requiredTotalCount: number;
  nextStepId?: OnboardingStepId | null;
  dismissed: boolean;
  completed: boolean;
  dismissedAt?: Instant | null;
  completedAt?: Instant | null;
  firstChatSeededAt?: Instant | null;
  howTasksWorkShownAt?: Instant | null;
  steps: OnboardingStepState[];
}

export interface OnboardingSeedResponse {
  seeded: boolean;
  message?: ChatMsg | null;
  state: OnboardingStateResponse;
}

export interface OnboardingOpenStepResponse {
  stepId: OnboardingStepId;
  mode: OnboardingStepOpenMode;
  userMessage?: ChatMsg | null;
  assistantMessage: ChatMsg;
  blocks?: MessageBlock[];
  suggestedReplies?: SuggestedReply[];
  state: OnboardingStateResponse;
}

export interface OnboardingChangedEvent {
  stage: OnboardingStage;
  doneCount: number;
  totalCount: number;
  requiredDoneCount: number;
  requiredTotalCount: number;
  nextStepId?: OnboardingStepId | null;
  dismissed: boolean;
  completed: boolean;
  changedSteps?: OnboardingStepId[];
  emittedAt: Instant;
}

// ── MessageBlock payloads ────────────────────────────────────────────────────

export interface FirstStepsBlock {
  stage: OnboardingStage;
  doneCount: number;
  totalCount: number;
  requiredDoneCount: number;
  requiredTotalCount: number;
  nextStepId?: OnboardingStepId | null;
  dismissed: boolean;
  completed: boolean;
  steps: OnboardingStepState[];
}

export interface OnboardingConnectorCard {
  id: string;
  title: string;
  description: string;
  connected: boolean;
  connectionIds?: string[];
}

export interface ConnectAppsBlock {
  connectedCount: number;
  catalogTotalCount: number;
  featured: OnboardingConnectorCard[];
  browseRoute: string;
}

export interface OnboardingAgentExample {
  name: string;
  role: string;
  summary: string;
}

export interface AgentsIntroBlock {
  customAgentsCount: number;
  acknowledged: boolean;
  highlights: string[];
  examples: OnboardingAgentExample[];
}

export interface OnboardingMemoryLayer {
  title: string;
  summary: string;
}

export interface MemoryIntroBlock {
  factsCount: number;
  rulesCount: number;
  acknowledged: boolean;
  layers: OnboardingMemoryLayer[];
}

export interface HostingChoiceOption {
  mode: HostingMode;
  title: string;
  summary: string;
  current: boolean;
  available: boolean;
  url?: string | null;
}

export interface HostingChoicesBlock {
  currentMode: HostingMode;
  workspaceRole: string;
  pairedDevicesCount: number;
  pairedMachinesCount: number;
  remoteReachable: boolean;
  options: HostingChoiceOption[];
}

export interface PhonePairQrBlock {
  mobilePaired: boolean;
  code?: string | null;
  link?: string | null;
  expiresAt?: Instant | null;
  note?: string | null;
}

export interface OnboardingTaskPillar {
  title: string;
  summary: string;
}

export interface HowTasksWorkBlock {
  taskId?: number | null;
  taskTitle?: string | null;
  pillars: OnboardingTaskPillar[];
}

export type MessageBlock =
  | { kind: "first_steps"; payload: FirstStepsBlock }
  | { kind: "connect_apps"; payload: ConnectAppsBlock }
  | { kind: "agents_intro"; payload: AgentsIntroBlock }
  | { kind: "memory_intro"; payload: MemoryIntroBlock }
  | { kind: "hosting_choices"; payload: HostingChoicesBlock }
  | { kind: "phone_pair_qr"; payload: PhonePairQrBlock }
  | { kind: "how_tasks_work"; payload: HowTasksWorkBlock }
  | { kind: "account_picker"; payload: AccountPickerBlock }
  | { kind: "delegation_group"; payload: DelegationGroupBlock }
  | { kind: string; payload: unknown };
