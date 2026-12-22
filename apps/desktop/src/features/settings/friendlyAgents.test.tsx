import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { Agent, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetComputeStore } from "@/features/providers/computeStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { previewProvidersPage } from "@/state/previewProviders.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  activeBudgetPreset,
  friendlyBrainSummary,
  friendlyProfileSubtitle,
  friendlyStatus,
  friendlyWorksWithLine,
  isPauseAndAskMeEnabled,
  parseBudgetDollarsToCents,
  pauseAndAskMePatch,
} from "./agentFriendly.ts";
import { SettingsAgentsPane } from "./SettingsCredentialsAndAgentsPanes.tsx";

afterEach(() => {
  cleanup();
  resetComputeStore();
  resetProvidersStore();
});

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "2026-12-18T00:00:00Z" },
];

const TEAM: Agent[] = [
  {
    id: "main",
    name: "Assistant",
    principal: "owner",
    room: 1,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
  },
  {
    id: "helper-bot",
    name: "Helper",
    principal: "agent:helper-bot",
    room: 2,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    reportsTo: "main",
    persona: "Drafts warm replies.",
    budgetLimitCents: 2500,
    escalationPolicy: "direct_owner",
  },
];

describe("agentFriendly helpers", () => {
  it("formats plain status, reporting lines, limits, and brain summary cleanly", () => {
    expect(friendlyStatus(TEAM[0]!)).toEqual({ label: "Active", tone: "success", note: null });
    expect(friendlyStatus({ ...TEAM[1]!, enabled: false }).label).toBe("Paused");
    expect(friendlyStatus({ ...TEAM[1]!, pendingApprovals: 1 }).label).toBe("Needs your OK");

    expect(friendlyWorksWithLine(TEAM[0]!, TEAM)).toBe("Works directly with you");
    expect(friendlyWorksWithLine(TEAM[1]!, TEAM)).toBe("Works under Assistant");
    expect(friendlyProfileSubtitle(TEAM[1]!, TEAM, "Personal Space")).toBe("Works under Assistant · Personal Space");
    expect(friendlyProfileSubtitle(TEAM[1]!, TEAM, "Personal Space")).not.toContain("agent:helper-bot");

    expect(activeBudgetPreset(2500)).toBe("2500");
    expect(activeBudgetPreset(1200)).toBe("custom");
    expect(parseBudgetDollarsToCents("$15")).toBe(1500);
    expect(isPauseAndAskMeEnabled(TEAM[1]!)).toBe(true);
    expect(pauseAndAskMePatch({ budgetLimitCents: null }, true)).toEqual({ budgetLimitCents: 2500, escalationPolicy: "direct_owner" });
    expect(friendlyBrainSummary(null)).toBe("Automatic");
    expect(
      friendlyBrainSummary({
        agentId: "helper-bot",
        primary: {
          device: "mac",
          instanceId: "acp",
          driver: "acp",
          continuationFamily: "acp:acp",
          model: "gemini-helium",
          costClass: "included_quota",
          supportsNativeSwarm: false,
          supportsGuardedGate: true,
        },
        options: {},
      }),
    ).toBe("Gemini Helium");
  });
});

describe("SettingsAgentsPane friendly redesign", () => {
  it("shows Save changes only when dirty, hides internal IDs until Advanced expands, and persists Team & limits", async () => {
    const updateAgent = vi
      .fn()
      .mockImplementation((_id: string, change: { persona?: string | null }) =>
        Promise.resolve({ agent: { ...TEAM[1]!, persona: change.persona ?? null }, policies: [] }),
      );
    const updateAgentSupervision = vi
      .fn()
      .mockImplementation((_id: string, change: Record<string, unknown>) =>
        Promise.resolve({ agent: { ...TEAM[1]!, ...change }, policies: [] }),
      );
    const mockClient = {
      listAgents: vi.fn().mockResolvedValue(TEAM),
      getAgent: vi.fn().mockResolvedValue({ agent: TEAM[1]!, policies: [] }),
      updateAgent,
      updateAgentSupervision,
      listApprovers: vi.fn().mockResolvedValue([]),
      getTrustedRequesters: vi.fn().mockResolvedValue({ requesters: [] }),
      listComputePolicies: vi.fn().mockResolvedValue({ policies: [] }),
      getSpaceCompute: vi.fn().mockResolvedValue({ spaceId: 1, grants: [], explicitGrants: false, workerPolicies: {} }),
      getAgentBrain: vi.fn().mockResolvedValue({ agentId: "helper-bot", options: {} }),
      getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", spaces: SPACES, spacesLoaded: true, activeSpaceId: 1, getClient: () => mockClient });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsAgentsPane initialAgentId="helper-bot" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const profileCard = await screen.findByTestId("settings-agent-profile-card");
    await waitFor(() => expect(profileCard).toHaveTextContent("Helper"));
    expect(profileCard).not.toHaveTextContent("agent:helper-bot");
    expect(profileCard).not.toHaveTextContent("id helper-bot");
    expect(screen.queryByTestId("settings-agent-persona-save")).not.toBeInTheDocument();

    // Edit "What they do" -> Save changes appears -> saves -> disappears.
    const textarea = screen.getByTestId("settings-agent-persona");
    fireEvent.change(textarea, { target: { value: "Handles customer questions warmly." } });
    fireEvent.click(screen.getByTestId("settings-agent-persona-save"));
    await waitFor(() => expect(updateAgent).toHaveBeenCalledWith("helper-bot", { persona: "Handles customer questions warmly." }));
    await waitFor(() => expect(screen.queryByTestId("settings-agent-persona-save")).not.toBeInTheDocument());

    // Monthly limit preset persists.
    fireEvent.click(screen.getByTestId("settings-agent-limit-5000"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("helper-bot", { budgetLimitCents: 5000 }));

    // Pause & ask me if reached toggle persists.
    fireEvent.click(within(screen.getByTestId("settings-agent-pause-on-limit")).getByRole("switch"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("helper-bot", { escalationPolicy: "manager_only" }));

    // AI & Speed (Advanced) starts collapsed; expanding reveals Agent ID.
    expect(screen.queryByTestId("agent-brain-agent-id")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("agent-advanced-ai-toggle"));
    expect(await screen.findByTestId("agent-brain-agent-id")).toHaveTextContent("helper-bot");
  });
});
