import type { components } from "./generated.js";
import type { Reply } from "./queries.js";

/** Friendly aliases onto generated OpenAPI schemas. */
export type Choice = components["schemas"]["ProviderChoice"];
export type DecisionChoice = components["schemas"]["Choice"];
export type OpenSecondState = components["schemas"]["State"];
export type ChatMsg = components["schemas"]["ChatMessage"];
export type ChatQuote = components["schemas"]["Quote"];
export type TalkResult = components["schemas"]["TalkReply"];
export type Report = components["schemas"]["WeekReport"];
export type Source = components["schemas"]["AwarenessSource"];
export type HealthNow = components["schemas"]["HealthToday"];
export type Handed = components["schemas"]["FollowedThread"];
export type BackgroundJob = components["schemas"]["BackgroundTask"];
export type NeedKind = components["schemas"]["AskKind"];
export type TaskIdleCode = components["schemas"]["IdleCode"];
export type TaskArtifact = components["schemas"]["Artifact"];
export type TaskRollup = components["schemas"]["Rollup"];
export type TaskMoment = components["schemas"]["Moment"];
export type RunInfo = components["schemas"]["Run"];
export type TasksPage = components["schemas"]["FoundTasks"];
export type TaskPatch = components["schemas"]["RenameTask"];
export type TaskMessageResult = components["schemas"]["TaskMessageReply"];
export type AreaNode = components["schemas"]["TreeNode"];
export type AreaFinding = components["schemas"]["FindingItem"];
export type AreaTree = components["schemas"]["Area"];
export type TrialRule = components["schemas"]["Trial"];
export type MachineCpu = components["schemas"]["Cpu"];
export type MachineMemory = components["schemas"]["Memory"];
export type MachineGpu = components["schemas"]["Gpu"];
export type MachineDisk = components["schemas"]["Disk"];
export type MachineBattery = components["schemas"]["Battery"];
export type RunnerCap = components["schemas"]["Cap"];
export type MachineRunner = components["schemas"]["RunnerFacts"];
export type MachinePoint = components["schemas"]["Point"];
export type MachineThresholds = components["schemas"]["Thresholds"];
export type ExternalThreadActivity = components["schemas"]["ThreadActivity"];
export type NewSessionRequest = components["schemas"]["NewSession"];
export type NewSessionResult = components["schemas"]["NewSessionReply"];
export type SessionMoved = components["schemas"]["MovedSession"];
export type SessionSendResult = components["schemas"]["RunnerReply"];
export type EnvironmentsPage = components["schemas"]["EnvPage"];
export type NewAgentRequest = components["schemas"]["NewAgent"];
export type SignedInDevice = components["schemas"]["Device"];
export type AuthDevice = components["schemas"]["Device"];
export type AuthTokens = components["schemas"]["AuthReply"];
export type HealthResponse = components["schemas"]["Health"];
export type HealthSaved = components["schemas"]["Saved"];
export type ConnectProbeResponse = components["schemas"]["ProbeAnswer"];
export type ThemeDensity = components["schemas"]["Density"];
export type ThemeRadius = components["schemas"]["Radius"];
export type ThemeFont = components["schemas"]["Font"];
export type ThemeContrastMode = components["schemas"]["ContrastMode"];
export type ThemeChatStyle = components["schemas"]["ChatStyle"];
export type Appearance = components["schemas"]["Appearance"];
export type ThemeChoice = components["schemas"]["ThemeChoice"];
export type ThemeTokens = components["schemas"]["Tokens"];
export type ThemeContrast = components["schemas"]["ContrastFacts"];
export type ThemePreset = components["schemas"]["Preset"];
export type ThemePage = components["schemas"]["ThemePage"];
export type ThemeReply = Reply & components["schemas"]["ThemeSetReply"];
export type EmberNameReply = Reply & components["schemas"]["EmberNameReply"];
export type IntakePrivacyConfig = components["schemas"]["IntakePrivacyView"];
export type ForgetPiece = components["schemas"]["RecordPiece"];
export type WaitlistEntry = components["schemas"]["Waitlist"];
export type Instant = components["schemas"]["Timestamp"];
export type ScreenSessionsPageItem = components["schemas"]["ScreenSessionSnapshot"];
export type TodoDue = components["schemas"]["Day"] | null;
export type AreaState = components["schemas"]["Area"]["state"];

/** Optional forward-compat fields read by Mobile/Desktop on unified Thread and WorkRow payloads. */
export type ThreadWorkFacet = components["schemas"]["ThreadWorkFacet"] & {
  assigneeKind?: components["schemas"]["ThreadAssigneeKind"] | null;
  assigneeAgentId?: components["schemas"]["ConfiguredAgentId"] | null;
  fenceToken?: number | null;
  delegationState?: components["schemas"]["DelegationState"] | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
};

export type ThreadSummary = Omit<components["schemas"]["ThreadSummary"], "work"> & {
  work?: ThreadWorkFacet | null;
  delegationState?: components["schemas"]["DelegationState"] | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
};

export type ThreadDetail = Omit<components["schemas"]["ThreadDetail"], "work"> & {
  work?: ThreadWorkFacet | null;
  delegationState?: components["schemas"]["DelegationState"] | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
};

export type WorkRow = components["schemas"]["WorkRow"] & {
  live?: components["schemas"]["TaskLive"] | null;
};

/** Optional forward-compat fields read by Mobile/Desktop on `FactChange` and `SettingsRequest` payloads.
 *  Matches `crates/opensecond-server/src/settings/memory.rs` (`FactSet`), which accepts optional `id`
 *  when creating a fact and optional `project`. */
export type FactChange = Omit<components["schemas"]["FactChange"], "id"> & {
  id?: components["schemas"]["FactId"];
  project?: string | null;
};

export type SettingsRequest = Omit<components["schemas"]["SettingsRequest"], "factSet"> & {
  factSet?: FactChange | null;
};

export type SettingsChange = SettingsRequest;

/** Known plan step states; OpenAPI keeps `PlanStep.state` open as `string` for forward compatibility. */
export type StepState = "todo" | "doing" | "done" | "blocked" | "skipped";

/** Optional error field returned by some browser action replies alongside `BrowserInfo`. */
export type BrowserInfo = components["schemas"]["BrowserInfo"] & {
  error?: string;
};
