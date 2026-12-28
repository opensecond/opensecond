import { describe, expect, expectTypeOf, it } from "vitest";
import {
  LIVE_STREAM_V5,
  isDelegationTerminal,
  isProvisionEventClosing,
  isTerminalMigrationPhase,
  isTerminalProvisionStage,
  type AgentAvailabilityStatus,
  type AgentInfoResponse,
  type AgentInfoUpdateRequest,
  type AgentMode,
  type Approval,
  type AuthReply,
  type ChatMessage,
  type Choice,
  type DecisionChoice,
  type GroupEventBlock,
  type GroupInfoResponse,
  type GroupMemberView,
  type Live,
  type LiveDeliveryMode,
  type LivePlanEvent,
  type LiveTypingEvent,
  type MentionCandidatesResponse,
  type NeedsYouDigestBlock,
  type OpenSecondState,
  type ProviderField,
  type RoomStreamEvent,
  type State,
  type TaskLiveEvent,
  type ThinkingStep,
  type ThinkingStepState,
  type ThreadPhase,
  type ThreadSummary,
  type UrgencyTier,
} from "./index.js";

describe("@opensecond/api-types", () => {
  it("aliases OpenAPI schemas and resolves the Choice collision for provider fields", () => {
    expectTypeOf<OpenSecondState>().toEqualTypeOf<State>();
    expectTypeOf<ChatMessage["id"]>().toBeNumber();
    expectTypeOf<ThreadSummary["handle"]>().toBeString();
    expectTypeOf<Approval["state"]>().toBeString();
    expectTypeOf<AuthReply["ok"]>().toBeBoolean();
    expectTypeOf<Choice>().toEqualTypeOf<{ value: string; label: string }>();
    expectTypeOf<ProviderField["options"]>().toEqualTypeOf<Choice[] | undefined>();
    expectTypeOf<DecisionChoice["label"]>().toBeString();
  });

  it("evaluates delegation, provisioning, and migration terminal predicates", () => {
    expect(isDelegationTerminal("completed")).toBe(true);
    expect(isDelegationTerminal("failed")).toBe(true);
    expect(isDelegationTerminal("canceled")).toBe(true);
    expect(isDelegationTerminal("running")).toBe(false);

    expect(isTerminalProvisionStage("ready")).toBe(true);
    expect(isTerminalProvisionStage("failed")).toBe(true);
    expect(isTerminalProvisionStage("creating_server")).toBe(false);

    expect(
      isProvisionEventClosing({
        runId: "r1",
        sequence: 1,
        stage: "rolling_back",
        elapsedMs: 100,
        event: { kind: "destroyed", serverId: "srv-1" },
        timestamp: "2026-01-01T00:00:00Z",
      }),
    ).toBe(true);
    expect(
      isProvisionEventClosing({
        runId: "r1",
        sequence: 2,
        stage: "bootstrapping",
        elapsedMs: 200,
        event: { kind: "entered" },
        timestamp: "2026-01-01T00:00:01Z",
      }),
    ).toBe(false);

    expect(isTerminalMigrationPhase("completed")).toBe(true);
    expect(isTerminalMigrationPhase("failed")).toBe(true);
    expect(isTerminalMigrationPhase("rolled_back")).toBe(true);
    expect(isTerminalMigrationPhase("transferring")).toBe(false);
  });

  it("exposes buffered typing events, urgency tiers, digest blocks, and quiet thread phases", () => {
    expect(LIVE_STREAM_V5).toBe(5);
    expectTypeOf<LiveDeliveryMode>().toEqualTypeOf<"streaming" | "buffered">();
    expectTypeOf<LiveTypingEvent["startedAt"]>().toBeString();
    expectTypeOf<LiveTypingEvent["agentId"]>().toBeString();
    expectTypeOf<ThinkingStep["id"]>().toBeString();
    expectTypeOf<ThinkingStep["label"]>().toBeString();
    expectTypeOf<ThinkingStep["state"]>().toEqualTypeOf<ThinkingStepState>();
    expectTypeOf<Live["thinkingSteps"]>().toEqualTypeOf<ThinkingStep[] | undefined>();
    expectTypeOf<LiveTypingEvent["thinkingSteps"]>().toEqualTypeOf<ThinkingStep[] | undefined>();
    expectTypeOf<LivePlanEvent["thinkingSteps"]>().toEqualTypeOf<ThinkingStep[] | undefined>();
    expectTypeOf<Extract<RoomStreamEvent, { kind: "typing" }>["payload"]>().toEqualTypeOf<LiveTypingEvent>();
    expectTypeOf<Approval["urgency"]>().toEqualTypeOf<UrgencyTier | null | undefined>();
    expectTypeOf<NonNullable<NeedsYouDigestBlock["items"]>[number]["waitingLabel"]>().toBeString();
    expectTypeOf<ThreadSummary["phase"]>().toEqualTypeOf<ThreadPhase | null | undefined>();
    expectTypeOf<TaskLiveEvent["phase"]>().toEqualTypeOf<ThreadPhase | null | undefined>();
    expectTypeOf<ThreadPhase["label"]>().toBeString();
  });

  it("exposes Group Info, Guest isolation, event pill, mention, and Agent Info types", () => {
    expectTypeOf<AgentMode>().toEqualTypeOf<"active" | "listen" | "mention">();
    expectTypeOf<AgentAvailabilityStatus>().toEqualTypeOf<"active" | "busy" | "idle" | "offline">();
    expectTypeOf<GroupInfoResponse["spaceName"]>().toBeString();
    expectTypeOf<GroupInfoResponse["leadAgentId"]>().toEqualTypeOf<string | null | undefined>();
    expectTypeOf<GroupInfoResponse["members"]>().toEqualTypeOf<GroupMemberView[]>();
    expectTypeOf<GroupMemberView["mode"]>().toEqualTypeOf<AgentMode>();
    expectTypeOf<GroupMemberView["isLead"]>().toEqualTypeOf<boolean | undefined>();
    expectTypeOf<GroupMemberView["isGuest"]>().toBeBoolean();
    expectTypeOf<GroupMemberView["sharePastMessages"]>().toBeBoolean();
    expectTypeOf<GroupEventBlock["text"]>().toBeString();
    expectTypeOf<MentionCandidatesResponse["inGroup"]>().toBeArray();
    expectTypeOf<MentionCandidatesResponse["canAdd"]>().toBeArray();
    expectTypeOf<AgentInfoResponse["availabilityStatus"]>().toEqualTypeOf<AgentAvailabilityStatus>();
    expectTypeOf<NonNullable<AgentInfoResponse["groupsInCommon"]>>().toBeArray();
    expectTypeOf<AgentInfoUpdateRequest["monthlyLimitCents"]>().toEqualTypeOf<number | null | undefined>();
  });
});
