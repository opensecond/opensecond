import { describe, expect, it } from "vitest";
import type { AgentBrainView, ConnectionView, ProviderInstance, SpaceComputeView } from "@/api";
import {
  accountsPermittedInSpace,
  buildDialBrainWrite,
  buildSpaceAccountView,
  deriveDialStateFromBrain,
  formatBrainSummaryForRow,
  friendlyAccountName,
  providerHasAccountInSpace,
  providerHasAccountsInSpaces,
  resolveDialCatalog,
  upsertPreferredAccount,
  type SpaceDescriptor,
} from "./modelPickerDial";

const NOW_MS = new Date(2026, 11, 26, 14, 0, 0).getTime();
const AT_340_PM = new Date(2026, 11, 26, 15, 40, 0).toISOString();
const AT_510_PM = new Date(2026, 11, 26, 17, 10, 0).toISOString();

function makeInstance(overrides: Partial<ProviderInstance> & Pick<ProviderInstance, "id" | "label" | "driver">): ProviderInstance {
  return {
    device: "server",
    continuationFamily: overrides.driver === "claude" ? "claude" : `${overrides.driver}:${overrides.id}`,
    initials: "AC",
    enabled: true,
    health: { installed: true, auth: "authenticated" },
    source: "server",
    models: [],
    ...overrides,
  };
}

function makeSpaceCompute(spaceId: number, grants: { device: string; instanceId: string }[]): SpaceComputeView {
  return {
    spaceId,
    grants,
    effectiveGrants: grants,
    explicitGrants: true,
    workerPolicies: {},
  };
}

function makeBrain(overrides: Partial<AgentBrainView> = {}): AgentBrainView {
  return {
    agentId: "maya",
    options: {},
    lowEffortEvents: false,
    strictProvider: false,
    primary: {
      device: "server",
      instanceId: "personal",
      driver: "claude",
      continuationFamily: "claude",
      model: "claude-sonnet-4-6",
      options: { effort: "high" },
    },
    ...overrides,
  };
}

const PERSONAL_SPACE: SpaceDescriptor = { id: 1, name: "Personal" };
const WORK_SPACE: SpaceDescriptor = { id: 2, name: "Work" };

describe("friendlyAccountName", () => {
  it("never exposes raw emails, UUIDs, account IDs, or provider paths", () => {
    expect(friendlyAccountName("alex@example.com", 1)).toBe("Primary account");
    expect(friendlyAccountName("acct_9f2a883bc", 2)).toBe("Account 2");
    expect(friendlyAccountName("provider:server:claude-1", 1)).toBe("Primary account");
    expect(friendlyAccountName("server/claude-work", 3)).toBe("Account 3");
    expect(friendlyAccountName("550e8400-e29b-41d4-a716-446655440000", 2)).toBe("Account 2");
    expect(friendlyAccountName("Personal (alex@example.com)", 1)).toBe("Personal");
    expect(friendlyAccountName("Family", 2)).toBe("Family");
  });
});

describe("buildSpaceAccountView (all 9 cases)", () => {
  it("1. hides account row completely when only 1 account is permitted", () => {
    const inst = [makeInstance({ id: "personal", label: "Personal", driver: "claude" })];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([[1, makeSpaceCompute(1, [{ device: "server", instanceId: "personal" }])]]),
      nowMs: NOW_MS,
    });
    expect(view.showAccountRow).toBe(false);
    expect(view.totalAccounts).toBe(1);
    expect(view.stuck).toBeNull();
    expect(view.needsAccount).toBe(false);
  });

  it("2. shows Automatic row when 2+ accounts are available", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude" }),
      makeInstance({ id: "family", label: "Family", driver: "claude" }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([
        [
          1,
          makeSpaceCompute(1, [
            { device: "server", instanceId: "personal" },
            { device: "server", instanceId: "family" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(view.showAccountRow).toBe(true);
    expect(view.rowLabel).toBe("Claude account");
    expect(view.rowValue).toBe("Automatic");
    expect(view.rowSubtitle).toBeNull();
    expect(view.spaces[0]!.accounts.map((a) => a.roomLabel)).toEqual(["Plenty left", "Plenty left"]);
  });

  it("3. shows active failover account when one ran out on Automatic", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude", limitedUntil: AT_340_PM }),
      makeInstance({ id: "family", label: "Family", driver: "claude" }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([
        [
          1,
          makeSpaceCompute(1, [
            { device: "server", instanceId: "personal" },
            { device: "server", instanceId: "family" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(view.rowValue).toBe("Automatic");
    expect(view.rowSubtitle).toBe("On Family now");
    expect(view.spaces[0]!.accounts[0]!.roomLabel).toBe("Back at 3:40 PM");
  });

  it("4. shows temporary failover subtitle when picked account is out", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude", limitedUntil: AT_340_PM }),
      makeInstance({ id: "family", label: "Family", driver: "claude" }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain({
        preferredAccounts: [{ spaceId: 1, driver: "claude", device: "server", instanceId: "personal" }],
      }),
      instances: inst,
      spaceComputes: new Map([
        [
          1,
          makeSpaceCompute(1, [
            { device: "server", instanceId: "personal" },
            { device: "server", instanceId: "family" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(view.rowValue).toBe("Personal");
    expect(view.rowSubtitle).toBe("On Family until 3:40 PM");
  });

  it("5. surfaces earliest reset time and Use Auto for now when all accounts are out", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude", limitedUntil: AT_340_PM }),
      makeInstance({ id: "family", label: "Family", driver: "claude", limitedUntil: AT_510_PM }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([
        [
          1,
          makeSpaceCompute(1, [
            { device: "server", instanceId: "personal" },
            { device: "server", instanceId: "family" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(view.stuck).toEqual({
      kind: "all_out",
      message: "Claude is out until 3:40 PM",
      backAt: "3:40 PM",
      ctaLabel: "Use Auto for now",
    });
  });

  it("6. keeps running and notes signed-out account when one of two is signed out", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude" }),
      makeInstance({ id: "family", label: "Family", driver: "claude", health: { installed: true, auth: "unauthenticated" } }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([
        [
          1,
          makeSpaceCompute(1, [
            { device: "server", instanceId: "personal" },
            { device: "server", instanceId: "family" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(view.stuck).toBeNull();
    expect(view.rowSubtitle).toBe("Family is signed out");
    expect(view.spaces[0]!.accounts[1]!.signedOut).toBe(true);
    expect(view.spaces[0]!.accounts[1]!.roomLabel).toBe("Signed out");
  });

  it("7. asks to Sign in when every permitted account is signed out", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude", health: { installed: true, auth: "unauthenticated" } }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: new Map([[1, makeSpaceCompute(1, [{ device: "server", instanceId: "personal" }])]]),
      nowMs: NOW_MS,
    });
    expect(view.stuck).toEqual({
      kind: "signed_out",
      message: "Claude is signed out",
      ctaLabel: "Sign in",
    });
  });

  it("8. marks provider needing account and lists shareable accounts from other Spaces", () => {
    const inst = [makeInstance({ id: "personal", label: "Personal", driver: "claude" })];
    const connections: ConnectionView[] = [
      {
        id: "provider:server:personal",
        kind: "provider",
        connector: "claude",
        label: "Personal",
        spaces: [1],
        state: "connected",
        auth: "connected",
        groups: [],
        actionsThisWeek: 0,
      },
    ];
    const computes = new Map([[2, makeSpaceCompute(2, [])]]);
    expect(providerHasAccountsInSpaces("claude", [WORK_SPACE], inst, computes, connections, NOW_MS)).toBe(false);
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [WORK_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: computes,
      connections,
      nowMs: NOW_MS,
    });
    expect(view.needsAccount).toBe(true);
    expect(view.showAccountRow).toBe(false);
    expect(view.shareableFromOtherSpaces).toEqual([{ device: "server", instanceId: "personal", name: "Personal", sourceSpaces: [1] }]);
  });

  it("9. isolates accounts strictly per Space when agent belongs to several Spaces", () => {
    const inst = [
      makeInstance({ id: "personal", label: "Personal", driver: "claude" }),
      makeInstance({ id: "family", label: "Family", driver: "claude" }),
      makeInstance({ id: "work", label: "Work", driver: "claude" }),
    ];
    const computes = new Map([
      [
        1,
        makeSpaceCompute(1, [
          { device: "server", instanceId: "personal" },
          { device: "server", instanceId: "family" },
        ]),
      ],
      [2, makeSpaceCompute(2, [{ device: "server", instanceId: "work" }])],
    ]);
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE, WORK_SPACE],
      brain: makeBrain(),
      instances: inst,
      spaceComputes: computes,
      nowMs: NOW_MS,
    });
    expect(view.multiSpace).toBe(true);
    expect(view.showAccountRow).toBe(true);
    expect(view.rowLabel).toBe("Claude accounts");
    expect(view.rowValue).toBe("By Space");
    expect(view.spaces[0]!.accounts.map((a) => a.name)).toEqual(["Personal", "Family"]);
    expect(view.spaces[1]!.accounts.map((a) => a.name)).toEqual(["Work"]);
  });
});

describe("dial state and brain write round-trips", () => {
  const inst = [
    makeInstance({
      id: "personal",
      label: "Personal",
      driver: "claude",
      models: [
        { id: "claude-sonnet-4-6", name: "Claude Sonnet", shortName: "Sonnet", isDefault: true, options: [] },
        { id: "claude-opus-4-6", name: "Claude Opus", shortName: "Opus", isDefault: false, options: [] },
      ],
    }),
    makeInstance({
      id: "acp",
      label: "Gemini",
      driver: "acp",
      device: "mac",
      models: [
        { id: "gemini-helium", name: "Gemini Helium", shortName: "Helium", isDefault: false, options: [] },
        { id: "gemini-neon", name: "Gemini Neon", shortName: "Neon", isDefault: true, options: [] },
        { id: "gemini-pro-orchestrator-neon", name: "Gemini Orchestrator", shortName: "Orchestrator", isDefault: false, options: [] },
      ],
    }),
  ];

  it("maps every stop to exact friendly model names", () => {
    expect(resolveDialCatalog("claude", 2, inst).subtitle).toBe("Claude Sonnet, high thinking");
    expect(resolveDialCatalog("claude", 4, inst).subtitle).toBe("Claude Opus, high thinking");
    expect(resolveDialCatalog("gemini", 0, inst).subtitle).toBe("Gemini Helium, low thinking");
    expect(resolveDialCatalog("gemini", 4, inst).subtitle).toBe("Gemini Orchestrator, high thinking");
    expect(resolveDialCatalog("codex", 3, inst).subtitle).toBe("Codex, high thinking");
    expect(resolveDialCatalog("auto", 2, inst).subtitle).toBe("Picks per message");
  });

  it("persists dial stops, go-deeper work target, and per-Space preferred accounts", () => {
    const prefs = upsertPreferredAccount([], 1, "claude", { device: "server", instanceId: "personal" });
    const withAuto = upsertPreferredAccount(prefs, 2, "claude", null);
    expect(withAuto).toEqual([
      { spaceId: 1, driver: "claude", device: "server", instanceId: "personal" },
      { spaceId: 2, driver: "claude", device: null, instanceId: null },
    ]);

    const write = buildDialBrainWrite({
      current: makeBrain(),
      provider: "claude",
      stop: 2,
      goDeeperInThreads: true,
      homeSpaceId: 1,
      instances: inst,
      preferredAccounts: withAuto,
    });
    expect(write).not.toBeNull();
    expect(write!.primary?.model).toBe("claude-sonnet-4-6");
    expect(write!.options?.effort).toBe("high");
    expect(write!.work?.model).toBe("claude-opus-4-6");
    expect(write!.preferredAccounts).toEqual(withAuto);

    const view: AgentBrainView = {
      agentId: "maya",
      primary: write!.primary ?? undefined,
      options: write!.options ?? {},
      work: write!.work ?? undefined,
      workOptions: write!.workOptions ?? {},
      lowEffortEvents: false,
      strictProvider: false,
      preferredAccounts: write!.preferredAccounts ?? [],
    };
    expect(deriveDialStateFromBrain(view)).toEqual({ provider: "claude", stop: 2, goDeeperInThreads: true });
    expect(formatBrainSummaryForRow(view, inst)).toBe("Claude Sonnet, high thinking");
  });

  it("round-trips Auto with dial stop preserved", () => {
    const write = buildDialBrainWrite({
      current: makeBrain(),
      provider: "auto",
      stop: 1,
      goDeeperInThreads: false,
      homeSpaceId: 1,
      instances: inst,
    });
    expect(write).not.toBeNull();
    expect(write!.primary).toBeNull();
    expect(write!.options?.dial).toBe("1");
    expect(
      deriveDialStateFromBrain({
        agentId: "maya",
        options: write!.options ?? {},
        lowEffortEvents: false,
        strictProvider: false,
      }),
    ).toEqual({ provider: "auto", stop: 1, goDeeperInThreads: false });
  });

  it("emits explicit Automatic preferredAccounts and narrows primary to the home Space", () => {
    const multiInst = [
      makeInstance({ id: "work-only", label: "Work", driver: "claude", used5h: 10 }),
      makeInstance({ id: "personal-low", label: "Personal", driver: "claude", used5h: 80 }),
      makeInstance({ id: "family-high", label: "Family", driver: "claude", used5h: 15 }),
    ];
    const computes = new Map<number, SpaceComputeView>([
      [
        1,
        makeSpaceCompute(1, [
          { device: "server", instanceId: "personal-low" },
          { device: "server", instanceId: "family-high" },
        ]),
      ],
      [2, makeSpaceCompute(2, [{ device: "server", instanceId: "work-only" }])],
    ]);
    const write = buildDialBrainWrite({
      current: makeBrain({ preferredAccounts: [] }),
      provider: "claude",
      stop: 2,
      goDeeperInThreads: false,
      homeSpaceId: 1,
      instances: multiInst,
      spaceIds: [1, 2],
      spaceComputes: computes,
      nowMs: NOW_MS,
    });
    expect(write).not.toBeNull();
    expect(write!.preferredAccounts).toEqual([
      { spaceId: 1, driver: "claude", device: null, instanceId: null },
      { spaceId: 2, driver: "claude", device: null, instanceId: null },
    ]);
    expect(write!.primary?.instanceId).not.toBe("work-only");
    expect(["personal-low", "family-high"]).toContain(write!.primary?.instanceId);

    // Automatic view picks the available account with the most room left.
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE],
      brain: makeBrain({ preferredAccounts: [{ spaceId: 1, driver: "claude", device: null, instanceId: null }] }),
      instances: multiInst,
      spaceComputes: computes,
      nowMs: NOW_MS,
    });
    expect(view.spaces[0]?.activeAccount?.instanceId).toBe("family-high");
  });

  it("preserves explicit per-Space preferredAccounts while filling missing Spaces as Automatic", () => {
    const existing = [{ spaceId: 2, driver: "claude" as const, device: "server", instanceId: "work" }];
    const write = buildDialBrainWrite({
      current: makeBrain({ preferredAccounts: existing }),
      provider: "claude",
      stop: 2,
      goDeeperInThreads: false,
      homeSpaceId: 1,
      instances: inst,
      spaceIds: [1, 2],
    });
    expect(write).not.toBeNull();
    expect(write!.preferredAccounts).toEqual([
      { spaceId: 2, driver: "claude", device: "server", instanceId: "work" },
      { spaceId: 1, driver: "claude", device: null, instanceId: null },
    ]);
  });

  it("fails closed when effectiveGrants is explicitly empty even when explicitGrants is false", () => {
    const personalInst = [makeInstance({ id: "personal", label: "Personal", driver: "claude" })];
    const emptyEffective: SpaceComputeView = {
      spaceId: 1,
      grants: [],
      effectiveGrants: [],
      explicitGrants: false,
      workerPolicies: {},
    };
    expect(accountsPermittedInSpace(1, "claude", personalInst, emptyEffective, null, NOW_MS)).toEqual([]);

    const legacyUndefined: SpaceComputeView = {
      spaceId: 1,
      grants: [],
      explicitGrants: false,
      workerPolicies: {},
    };
    expect(accountsPermittedInSpace(1, "claude", personalInst, legacyUndefined, null, NOW_MS).map((a) => a.instanceId)).toEqual([
      "personal",
    ]);
  });

  it("blocks cross-Space writes when home Space has zero accounts and offers Share from other Spaces", () => {
    const workOnlyInst = [makeInstance({ id: "work", label: "Work", driver: "claude" })];
    const computes = new Map<number, SpaceComputeView>([
      [1, makeSpaceCompute(1, [])],
      [2, makeSpaceCompute(2, [{ device: "server", instanceId: "work" }])],
    ]);

    expect(providerHasAccountInSpace("claude", 1, workOnlyInst, computes.get(1), null, NOW_MS)).toBe(false);
    expect(providerHasAccountInSpace("claude", 2, workOnlyInst, computes.get(2), null, NOW_MS)).toBe(true);

    const blockedWrite = buildDialBrainWrite({
      current: makeBrain({ preferredAccounts: [] }),
      provider: "claude",
      stop: 2,
      goDeeperInThreads: false,
      homeSpaceId: 1,
      instances: workOnlyInst,
      spaceIds: [1, 2],
      spaceComputes: computes,
      nowMs: NOW_MS,
    });
    expect(blockedWrite).toBeNull();

    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL_SPACE, WORK_SPACE],
      brain: makeBrain({ preferredAccounts: [] }),
      instances: workOnlyInst,
      spaceComputes: computes,
      nowMs: NOW_MS,
    });
    expect(view.needsAccount).toBe(true);
    expect(view.targetSpace).toEqual(PERSONAL_SPACE);
    expect(view.shareableFromOtherSpaces).toEqual([{ device: "server", instanceId: "work", name: "Work", sourceSpaces: [2] }]);

    const sharedComputes = new Map<number, SpaceComputeView>([
      [1, makeSpaceCompute(1, [{ device: "server", instanceId: "work" }])],
      [2, makeSpaceCompute(2, [{ device: "server", instanceId: "work" }])],
    ]);
    const allowedWrite = buildDialBrainWrite({
      current: makeBrain({ preferredAccounts: [] }),
      provider: "claude",
      stop: 2,
      goDeeperInThreads: false,
      homeSpaceId: 1,
      instances: workOnlyInst,
      spaceIds: [1, 2],
      spaceComputes: sharedComputes,
      nowMs: NOW_MS,
    });
    expect(allowedWrite).not.toBeNull();
    expect(allowedWrite!.primary?.instanceId).toBe("work");
  });
});
