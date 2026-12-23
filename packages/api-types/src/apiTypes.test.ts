import { describe, expect, expectTypeOf, it } from "vitest";
import {
  isDelegationTerminal,
  isProvisionEventClosing,
  isTerminalMigrationPhase,
  isTerminalProvisionStage,
  type Approval,
  type AuthReply,
  type ChatMessage,
  type Choice,
  type DecisionChoice,
  type OpenSecondState,
  type ProviderField,
  type State,
  type ThreadSummary,
} from "./index";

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
});
