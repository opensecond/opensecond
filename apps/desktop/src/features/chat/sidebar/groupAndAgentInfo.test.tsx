import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { AgentInfoResponse, GroupInfoResponse, MentionCandidatesResponse } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { AgentInfoInspector } from "./AgentInfoInspector.tsx";
import { GroupInfoInspector } from "./GroupInfoInspector.tsx";

afterEach(() => {
  cleanup();
});

const GROUP_INFO: GroupInfoResponse = {
  room: 2,
  name: "Product Launch",
  spaceId: 2,
  spaceName: "Product",
  visibility: "private",
  kind: "ongoing",
  archived: false,
  starred: false,
  muted: false,
  groupBrief: "Ship Q2 launch assets.",
  leadAgentId: "maya",
  memberCount: 3,
  agentCount: 2,
  guestCount: 1,
  counts: { threads: 4, appsTools: 5, media: 8, pinned: 2 },
  notifications: {
    room: 2,
    notifications: { mode: "all", priority: "normal", sound: "ember", preview: "full" },
    effectiveMode: "all",
    updatedAt: "2026-12-24T04:00:00Z",
  },
  members: [
    {
      agentId: "maya",
      name: "Maya",
      role: "Chief of Staff",
      availabilityStatus: "active",
      homeSpaceId: 2,
      homeSpaceName: "Product",
      isGuest: false,
      isLead: true,
      joinedAt: "2026-12-01T00:00:00Z",
      mode: "listen",
      principalKind: "internal_specialist",
      scopeRole: "member",
      sharePastMessages: true,
    },
    {
      agentId: "eli",
      name: "Eli",
      role: "Research",
      availabilityStatus: "idle",
      homeSpaceId: 1,
      homeSpaceName: "Personal",
      isGuest: true,
      isLead: false,
      joinedAt: "2026-12-02T00:00:00Z",
      mode: "mention",
      principalKind: "internal_specialist",
      scopeRole: "channel_guest",
      sharePastMessages: false,
    },
  ],
};

const CANDIDATES: MentionCandidatesResponse = {
  room: 2,
  spaceId: 2,
  spaceName: "Product",
  inGroup: [],
  canAdd: [
    {
      agentId: "dana",
      name: "Dana",
      role: "Finance Ops",
      availabilityStatus: "active",
      homeSpaceId: 3,
      homeSpaceName: "Operations",
      isCrossSpaceGuest: true,
      mode: "listen",
      principalKind: "internal_specialist",
      defaultSharePastMessages: false,
    },
  ],
};

const AGENT_INFO: AgentInfoResponse = {
  id: "theo",
  name: "Theo",
  role: "Architect",
  instructions: "Design clean APIs.",
  active: true,
  availabilityStatus: "active",
  homeSpaceId: 2,
  homeSpaceName: "Product",
  dmRoomId: 9,
  principal: "owner",
  principalKind: "internal_specialist",
  notifications: "all",
  counts: { threads: 12, media: 48, memory: 142, starred: 4 },
  appsTools: { count: 5, items: [{ kind: "mcp", name: "GitHub", connected: true }] },
  approvalsLimits: {
    summary: "Ask outward",
    pendingApprovals: 0,
    escalationPolicy: "one_hop",
    maxConcurrentThreads: 4,
    workerShell: false,
    exemptionsCount: 0,
  },
  modelCompute: { label: "Auto" },
  monthlyLimit: { brake: "ok", limitCents: 2500, spentCents: 500, reservedCents: 0, periodMonth: "2026-12", utilizationPct: 20 },
  groupsInCommon: [
    {
      room: 2,
      name: "Product Launch",
      spaceId: 2,
      spaceName: "Product",
      isGuest: false,
      isLead: false,
      joinedAt: "2026-12-01T00:00:00Z",
      memberCount: 3,
      mode: "listen",
      sharePastMessages: true,
    },
  ],
  availableGroups: [
    {
      room: 8,
      name: "Ops Sync",
      spaceId: 3,
      spaceName: "Operations",
      memberCount: 3,
      defaultSharePastMessages: false,
      wouldJoinAsGuest: true,
    },
  ],
};

describe("Desktop W13.5 & W13.8 Inspectors", () => {
  it("renders GroupInfoInspector with dynamic Space name, brief edit, AddMembersPopover defaults, and MemberParticipationPopover", async () => {
    const patchRoom = vi.fn().mockResolvedValue({
      id: 2,
      name: "Product Launch",
      kind: "ongoing",
      spaceId: 2,
      archived: false,
      groupBrief: "Updated launch brief",
      leadAgentId: "maya",
    });
    const addGroupMembers = vi.fn().mockResolvedValue({ group: GROUP_INFO, events: [] });
    const updateGroupMember = vi.fn().mockResolvedValue({ group: GROUP_INFO, events: [] });

    const store = createWorkspaceStore({ demoMode: "preview" });
    const mockClient = {
      getGroupInfo: vi.fn().mockResolvedValue(GROUP_INFO),
      getMentionCandidates: vi.fn().mockResolvedValue(CANDIDATES),
      patchRoom,
      addGroupMembers,
      updateGroupMember,
      removeGroupMember: vi.fn().mockResolvedValue({ group: GROUP_INFO, events: [] }),
    } as unknown as OpenSecondApiClient;
    store.setState({
      connectionMode: "live",
      getClient: () => mockClient,
    });

    render(
      <ThemeProvider initialAppearance="light">
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <GroupInfoInspector roomId={2} roomName="Product Launch" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("group-info-meta")).toHaveTextContent("Product · 3 members"));
    expect(screen.getByTestId("group-info-meta")).not.toHaveTextContent("OpenSecond");
    expect(screen.getByTestId("desktop-group-quick-actions")).toHaveTextContent("Search");
    expect(screen.getByTestId("desktop-group-quick-actions")).toHaveTextContent("Threads");
    expect(screen.getByTestId("desktop-group-quick-actions")).toHaveTextContent("Apps");
    expect(screen.getByTestId("desktop-group-quick-actions")).toHaveTextContent("Mute");

    fireEvent.click(screen.getByTestId("desktop-group-brief-btn"));
    fireEvent.change(screen.getByTestId("desktop-group-brief-input"), { target: { value: "Updated launch brief" } });
    fireEvent.click(screen.getByTestId("desktop-group-brief-save"));
    await waitFor(() => expect(patchRoom).toHaveBeenCalledWith(2, { groupBrief: "Updated launch brief" }));

    // Open Add Members popover and add cross-Space Guest with default Smart + sharePastMessages=false
    fireEvent.click(screen.getByTestId("desktop-group-add-members-btn"));
    const danaRow = await screen.findByTestId("desktop-add-member-row-dana");
    fireEvent.click(danaRow);
    expect(screen.getByTestId("desktop-add-members-guest-notice")).toHaveTextContent("Guest — isolated to this group");
    fireEvent.click(screen.getByTestId("desktop-add-members-submit"));
    await waitFor(() =>
      expect(addGroupMembers).toHaveBeenCalledWith(2, {
        members: [{ agentId: "dana", mode: "listen", sharePastMessages: false }],
      }),
    );

    // Open Member Participation popover for Eli and toggle Lead
    fireEvent.click(screen.getByTestId("desktop-group-member-eli"));
    const leadToggle = await screen.findByRole("switch", { name: "Eli group lead" });
    fireEvent.click(leadToggle);
    await waitFor(() => expect(updateGroupMember).toHaveBeenCalledWith(2, "eli", { isLead: true }));
  });

  it("renders AgentInfoInspector in dark scheme with Voice/Threads/Search, counts, Groups in Common, and Add to group", async () => {
    const addAgentToGroup = vi.fn().mockResolvedValue(AGENT_INFO);
    const store = createWorkspaceStore({ demoMode: "preview" });
    const mockClient = {
      getAgentInfo: vi.fn().mockResolvedValue(AGENT_INFO),
      updateAgentInfo: vi.fn().mockResolvedValue(AGENT_INFO),
      addAgentToGroup,
      updateGroupMember: vi.fn().mockResolvedValue({ group: GROUP_INFO, events: [] }),
    } as unknown as OpenSecondApiClient;
    store.setState({
      connectionMode: "live",
      getClient: () => mockClient,
    });

    render(
      <ThemeProvider initialAppearance="dark">
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <AgentInfoInspector roomId={9} agentId="theo" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("desktop-agent-counts")).toHaveTextContent("142 notes"));
    expect(screen.getByTestId("desktop-agent-quick-actions")).toHaveTextContent("Voice");
    expect(screen.getByTestId("desktop-agent-quick-actions")).toHaveTextContent("Threads");
    expect(screen.getByTestId("desktop-agent-quick-actions")).toHaveTextContent("Search");
    expect(screen.getByTestId("desktop-agent-groups")).toHaveTextContent("Product Launch");

    fireEvent.click(screen.getByTestId("desktop-agent-add-group-btn"));
    fireEvent.click(await screen.findByTestId("desktop-agent-add-group-opt-8"));
    await waitFor(() =>
      expect(addAgentToGroup).toHaveBeenCalledWith("theo", {
        room: 8,
        mode: "listen",
        sharePastMessages: false,
      }),
    );
  });
});
