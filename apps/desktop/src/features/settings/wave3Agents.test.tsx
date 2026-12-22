import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { Agent, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { AgentRosterPopover } from "@/features/chat/AgentRosterPopover.tsx";
import { resetComputeStore } from "@/features/providers/computeStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { SettingsAgentsPane } from "@/features/settings/SettingsCredentialsAndAgentsPanes.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { previewProvidersPage } from "@/state/previewProviders.ts";

afterEach(() => {
  cleanup();
  resetComputeStore();
  resetProvidersStore();
});

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "2026-12-18T00:00:00Z" },
  { id: 2, name: "Northwind", slug: "northwind", kind: "external", personal: false, createdAt: "2026-12-18T00:00:00Z" },
];

const AGENTS: Agent[] = [
  {
    id: "main",
    name: "Assistant",
    principal: "owner",
    room: 1,
    homeSpace: 1,
    principalKind: "internal_specialist",
    enabled: true,
    pendingApprovals: 0,
  },
  {
    id: "eng-lead",
    name: "Eng Lead",
    principal: "owner",
    room: 2,
    homeSpace: 2,
    principalKind: "internal_specialist",
    enabled: true,
    pendingApprovals: 0,
  },
  {
    id: "northwind-liaison",
    name: "Northwind Liaison",
    principal: "Northwind",
    room: 4,
    homeSpace: 2,
    principalKind: "external_principal",
    relation: "guest",
    enabled: true,
    pendingApprovals: 0,
  },
];

function wrap(ui: React.ReactNode, store: ReturnType<typeof createWorkspaceStore>) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Wave 3 Space-scoped Team Lead Agents & Brain editor", () => {
  it("filters agents by space and includeGuests, blocks external_principal in Personal Space, and saves Brain config", async () => {
    const listAgents = vi.fn().mockResolvedValue(AGENTS);
    const putAgentBrain = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(403, "denied", { code: "space_compute_denied" }, "space_compute_denied"))
      .mockResolvedValueOnce({ agentId: "main", policyId: "bal", options: { effort: "high" }, mode: "auto-edits" });
    const createAgent = vi.fn().mockResolvedValue({ agent: AGENTS[1], policies: [] });
    const mockClient = {
      listAgents,
      getAgent: vi.fn().mockResolvedValue({ agent: AGENTS[0], policies: [] }),
      listApprovers: vi.fn().mockResolvedValue([]),
      getTrustedRequesters: vi.fn().mockResolvedValue({ requesters: [] }),
      listComputePolicies: vi.fn().mockResolvedValue({
        policies: [
          { id: "bal", label: "Balanced", tiers: [], maxCooldownMs: 60000, allowCrossProviderHandoff: true, createdAt: "", updatedAt: "" },
        ],
      }),
      getSpaceCompute: vi.fn().mockResolvedValue({ spaceId: 1, grants: [], explicitGrants: false, workerPolicies: {} }),
      getAgentBrain: vi.fn().mockResolvedValue({
        agentId: "main",
        policyId: "bal",
        options: { effort: "medium" },
        work: null,
        workOptions: { effort: "high" },
        lowEffortEvents: true,
        strictProvider: true,
        mode: "auto-edits",
      }),
      putAgentBrain,
      createAgent,
      getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", spaces: SPACES, spacesLoaded: true, activeSpaceId: 1, getClient: () => mockClient });

    wrap(<SettingsAgentsPane />, store);

    await screen.findByTestId("agent-brain-editor");
    expect(listAgents).toHaveBeenCalledWith(undefined);
    const advToggle = screen.getByTestId("agent-advanced-ai-toggle");
    expect(advToggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("agent-brain-low-effort-events")).not.toBeInTheDocument();

    fireEvent.click(advToggle);
    expect(advToggle).toHaveAttribute("aria-expanded", "true");
    await waitFor(() => {
      expect(screen.getByTestId("agent-brain-low-effort-events")).toBeChecked();
      expect(screen.getByTestId("agent-brain-strict-provider")).toBeChecked();
    });

    // Space filter triggers ?space=2 and includeGuests toggle
    fireEvent.click(within(screen.getByTestId("agents-space-filter")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "Northwind" }));
    await waitFor(() => expect(listAgents).toHaveBeenCalledWith({ space: 2, includeGuests: false, includeDisabled: true }));

    fireEvent.click(within(screen.getByTestId("agents-include-guests")).getByRole("checkbox"));
    await waitFor(() => expect(listAgents).toHaveBeenCalledWith({ space: 2, includeGuests: true, includeDisabled: true }));

    // Brain save surfaces 403 space_compute_denied cleanly, then succeeds with two-role toggles
    fireEvent.click(screen.getByTestId("agent-brain-save"));
    expect(await screen.findByTestId("agent-brain-error")).toHaveTextContent("not granted to Personal Space");
    fireEvent.click(screen.getByTestId("agent-brain-save"));
    await waitFor(() => expect(putAgentBrain).toHaveBeenCalledTimes(2));
    expect(putAgentBrain).toHaveBeenLastCalledWith(
      "main",
      expect.objectContaining({
        lowEffortEvents: true,
        strictProvider: true,
        work: null,
        workOptions: { effort: "high" },
      }),
    );

    // Add teammate blocks external_principal in Personal Space
    fireEvent.click(screen.getByTestId("settings-agents-add"));
    fireEvent.change(screen.getByPlaceholderText("e.g. Support Helper"), { target: { value: "Client Bot" } });
    fireEvent.click(within(screen.getByTestId("new-agent-space")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "Personal Space" }));
    fireEvent.click(within(screen.getByTestId("new-agent-principal-kind")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "External contact" }));

    expect(screen.getByTestId("external-personal-space-block")).toBeInTheDocument();
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("button", { name: "Add teammate" })).toBeDisabled();

    // Switching Home Space to Northwind unblocks Add teammate and sends homeSpace + principalKind
    fireEvent.click(within(screen.getByTestId("new-agent-space")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "Northwind" }));
    expect(screen.queryByTestId("external-personal-space-block")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Add teammate" }));
    await waitFor(() =>
      expect(createAgent).toHaveBeenCalledWith(
        expect.objectContaining({ id: "client-bot", homeSpace: 2, principalKind: "external_principal" }),
      ),
    );
  });

  it("isolates cross-space/external-principal agents in ongoing channels and allows bounded-thread guest invites", async () => {
    const setRoomRoster = vi.fn().mockResolvedValue({
      room: 10,
      name: "personal-chat",
      space: 1,
      visibility: "private",
      kind: "ongoing",
      starred: false,
      agents: [{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }],
      externalConnections: [],
    });
    const inviteRoomGuest = vi.fn().mockResolvedValue({
      room: 20,
      name: "bounded-thread",
      space: 1,
      visibility: "private",
      kind: "bounded",
      starred: false,
      agents: [
        { agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" },
        {
          agent: "northwind-liaison",
          mode: "mention",
          lanePolicy: "per_channel",
          role: "thread_guest",
          principalKind: "external_principal",
        },
      ],
      externalConnections: [],
    });
    const mockClient = {
      getBaseUrl: () => "http://127.0.0.1:18990",
      setRoomRoster,
      inviteRoomGuest,
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:18990",
      spaces: SPACES,
      activeSpaceId: 1,
      getClient: () => mockClient,
      state: {
        ...baseState,
        agents: AGENTS,
        rooms: [
          {
            id: 10,
            name: "personal-chat",
            space: 1,
            kind: "ongoing",
            visibility: "private",
            unread: 0,
            needs: 0,
            busy: false,
            active: true,
            agents: [{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }],
          },
          {
            id: 20,
            name: "bounded-thread",
            space: 1,
            kind: "bounded",
            visibility: "private",
            unread: 0,
            needs: 0,
            busy: false,
            active: true,
            agents: [{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }],
          },
        ],
      },
    });

    // Ongoing channel: cross-space & external agents are isolated
    wrap(<AgentRosterPopover roomId={10} />, store);
    fireEvent.click(screen.getByTestId("room-roster-pill"));
    expect(screen.getByTestId("roster-isolation-note")).toHaveTextContent("2 agents isolated from this channel");
    expect(screen.queryByTestId("roster-invite-agent-guest")).not.toBeInTheDocument();
    cleanup();

    // Bounded thread: invite external agent as thread_guest
    wrap(<AgentRosterPopover roomId={20} />, store);
    fireEvent.click(screen.getByTestId("room-roster-pill"));
    fireEvent.click(screen.getByTestId("roster-invite-agent-guest"));
    fireEvent.click(await screen.findByText("Northwind Liaison (External)"));
    await waitFor(() => expect(inviteRoomGuest).toHaveBeenCalledWith(20, { agent: "northwind-liaison", mode: "mention" }));
  });
});
