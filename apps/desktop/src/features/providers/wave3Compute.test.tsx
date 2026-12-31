import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { ComputePolicyView, ComputePreviewResponse, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import BrainRuntimePopover from "@/features/chat/BrainRuntimePopover.tsx";
import { RuntimeCapsule } from "@/features/chat/RuntimeCapsule.tsx";
import { SettingsProvidersPane } from "@/features/providers/SettingsProvidersPane.tsx";
import { resetComputeStore } from "@/features/providers/computeStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { previewProvidersPage } from "@/state/previewProviders.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  resetComputeStore();
  resetProvidersStore();
});

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "2026-12-18T00:00:00Z" },
  { id: 2, name: "Engineering", slug: "eng", kind: "shared", personal: false, createdAt: "2026-12-18T00:00:00Z" },
];

const POLICY: ComputePolicyView = {
  id: "coding-fallback",
  label: "Coding Fallback",
  maxCooldownMs: 1_800_000,
  allowCrossProviderHandoff: true,
  tiers: [
    {
      priority: 0,
      target: {
        device: "server",
        instanceId: "backup",
        driver: "claude",
        continuationFamily: "claude",
        model: "claude-sonnet-4-5",
        costClass: "included_quota",
        supportsNativeSwarm: true,
        supportsGuardedGate: true,
      },
    },
  ],
  createdAt: "2026-12-18T00:00:00Z",
  updatedAt: "2026-12-18T00:00:00Z",
};

function previewOf(mode: ComputePreviewResponse["swarm"]): ComputePreviewResponse {
  return {
    selected: POLICY.tiers[0]!.target,
    score: 0.88,
    sameFamilyAsCurrent: true,
    requiresCrossEngineHandoff: false,
    swarm: mode,
    directive: {
      directiveId: "dir-1",
      spaceId: 1,
      actor: { kind: "team_lead", agentId: "main" },
      target: POLICY.tiers[0]!.target,
      strictDirective: true,
    },
  };
}

function wrap(ui: React.ReactNode, store: ReturnType<typeof createWorkspaceStore>) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Brain runtime device selection", () => {
  function renderDevicePicker(pinnable: boolean) {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      setRoomTarget: vi.fn().mockRejectedValue(new Error("No runner called pc")),
      runtime: {
        target: {
          room: 1,
          target: "auto",
          current: { label: "Server", online: true, own: false },
          pinnable,
          why: pinnable ? null : "Main stays on the server's machine",
          huts: [{ machine: "pc", label: "Home", online: true }],
        },
        loading: false,
        error: null,
      },
    });
    wrap(
      <BrainRuntimePopover
        roomId={1}
        agentId="main"
        agentName="Main"
        spaceId={1}
        spaceName="Personal"
        src={{ preview: false, client: null }}
        onSetup={vi.fn()}
        onClose={vi.fn()}
      />,
      store,
    );
    return screen.getByRole("combobox", { name: "Runs on" });
  }

  it("explains why a server-only room cannot change devices", () => {
    expect(renderDevicePicker(false)).toBeDisabled();
    expect(screen.getByText("Main stays on the server's machine")).toBeInTheDocument();
  });

  it("reports a failed device change without replacing the current selection", async () => {
    const picker = renderDevicePicker(true);
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", { name: "Home" }));
    expect(await screen.findByText("No runner called pc")).toBeInTheDocument();
    expect(picker).toHaveTextContent("Server (auto)");
  });
});

describe("Wave 3 Compute Policies, Space Grants, Swarm Gating & Brain RuntimeCapsule", () => {
  it("lists compute policies, surfaces 409 policy_in_use on delete, simulates Single/NativeSwarm/MacroDag, and saves Space grants", async () => {
    const deleteComputePolicy = vi.fn().mockRejectedValue(new ApiError(409, "Policy in use", { code: "policy_in_use" }, "policy_in_use"));
    const previewCompute = vi
      .fn()
      .mockResolvedValueOnce(
        previewOf({
          mode: { mode: "single", downgradeReason: "low_quota_headroom", tokenBudget: 20000 },
          requiresOwnerApproval: false,
          reason: "Low quota",
        }),
      )
      .mockResolvedValueOnce(
        previewOf({
          mode: { mode: "native_swarm", maxParallel: 4, tokenBudget: 80000, allowSubagentModelDowngrade: true },
          requiresOwnerApproval: true,
          reason: "Native swarm ready",
        }),
      )
      .mockResolvedValueOnce(
        previewOf({
          mode: { mode: "macro_dag", maxParallelLanes: 3, perLaneTokenBudget: 40000, allowCrossProviderLanes: true },
          requiresOwnerApproval: false,
          reason: "Heterogeneous lanes",
        }),
      );
    const putSpaceCompute = vi.fn().mockResolvedValue({
      spaceId: 2,
      grants: [{ device: "server", instanceId: "backup" }],
      explicitGrants: true,
      defaultChatPolicyId: "coding-fallback",
      workerPolicies: { coding: "coding-fallback" },
    });

    const mockClient = {
      getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
      listComputePolicies: vi.fn().mockResolvedValue({ policies: [POLICY] }),
      createComputePolicy: vi.fn().mockResolvedValue(POLICY),
      upsertComputePolicy: vi.fn().mockResolvedValue(POLICY),
      deleteComputePolicy,
      previewCompute,
      getSpaceCompute: vi.fn().mockResolvedValue({ spaceId: 2, grants: [], explicitGrants: false, workerPolicies: {} }),
      putSpaceCompute,
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", spaces: SPACES, activeSpaceId: 2, getClient: () => mockClient });

    wrap(<SettingsProvidersPane />, store);

    // Policies view
    fireEvent.click(screen.getByRole("radio", { name: "Compute Policies" }));
    const card = await screen.findByTestId("compute-policy-card-coding-fallback");
    expect(card).toHaveTextContent("Coding Fallback");
    expect(card).toHaveTextContent("Cross-provider handoff");

    // Delete 409 policy_in_use
    fireEvent.click(within(card).getByRole("button", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete policy" }));
    expect(await screen.findByTestId("delete-policy-error")).toHaveTextContent("referenced by a Space or Agent Brain");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    // Simulate Single, NativeSwarm, MacroDag
    fireEvent.click(screen.getByTestId("compute-preview-run"));
    expect(await screen.findByTestId("compute-preview-swarm")).toHaveTextContent("low_quota_headroom");
    fireEvent.click(screen.getByTestId("compute-preview-run"));
    expect(await screen.findByTestId("compute-preview-swarm")).toHaveTextContent("NativeSwarm");
    expect(screen.getByTestId("compute-preview-swarm")).toHaveTextContent("Requires owner approval");
    fireEvent.click(screen.getByTestId("compute-preview-run"));
    expect(await screen.findByTestId("compute-preview-swarm")).toHaveTextContent("MacroDag");

    // Space grants tab
    fireEvent.click(screen.getByRole("radio", { name: "Space Grants" }));
    const grantRow = await screen.findByTestId("space-grant-server/backup");
    fireEvent.click(within(grantRow).getByRole("switch"));
    fireEvent.click(screen.getByRole("button", { name: "Save Space compute" }));
    await waitFor(() =>
      expect(putSpaceCompute).toHaveBeenCalledWith(2, {
        grants: [{ device: "server", instanceId: "backup" }],
        defaultChatPolicyId: null,
        workerPolicies: {},
      }),
    );
  });

  it("aligns RuntimeCapsule with Agent Brain and ComputePolicy instead of deprecated room picker", async () => {
    const putAgentBrain = vi.fn().mockResolvedValue({
      agentId: "main",
      primary: POLICY.tiers[0]!.target,
      policyId: "coding-fallback",
      options: { effort: "medium" },
    });
    const resetRoomSession = vi.fn().mockResolvedValue(undefined);
    const mockClient = {
      getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
      listComputePolicies: vi.fn().mockResolvedValue({ policies: [POLICY] }),
      getSpaceCompute: vi.fn().mockResolvedValue({ spaceId: 1, grants: [], explicitGrants: false, workerPolicies: {} }),
      getAgentBrain: vi.fn().mockResolvedValue({
        agentId: "main",
        primary: POLICY.tiers[0]!.target,
        policyId: "coding-fallback",
        options: { effort: "medium" },
      }),
      putAgentBrain,
      resetRoomSession,
      previewCompute: vi.fn().mockResolvedValue(
        previewOf({
          mode: { mode: "native_swarm", maxParallel: 2, tokenBudget: 50000, allowSubagentModelDowngrade: false },
          requiresOwnerApproval: false,
          reason: "Ready",
        }),
      ),
      getRoomTarget: vi
        .fn()
        .mockResolvedValue({ room: 1, target: "auto", current: { label: "Server", online: true, own: false }, pinnable: true, huts: [] }),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      spaces: SPACES,
      activeSpaceId: 1,
      refreshRoomState: vi.fn().mockResolvedValue(undefined),
      getClient: () => mockClient,
    });

    wrap(<RuntimeCapsule roomId={1} isMac={false} />, store);
    await waitFor(() => expect(screen.getByTestId("room-runtime-capsule")).toHaveTextContent("claude-sonnet-4-5"));
    expect(screen.getByTestId("runtime-capsule-policy")).toHaveTextContent("Coding Fallback");

    fireEvent.click(screen.getByTestId("room-runtime-capsule"));
    expect(await screen.findByTestId("brain-runtime-popover")).toBeInTheDocument();
    expect(await screen.findByTestId("runtime-brain-swarm-preview")).toHaveTextContent("native_swarm");

    fireEvent.click(within(screen.getByTestId("runtime-brain-policy-select")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "Space default" }));
    await waitFor(() => expect(putAgentBrain).toHaveBeenCalledWith("main", expect.objectContaining({ policyId: null })));

    fireEvent.click(screen.getByTestId("runtime-brain-start-afresh"));
    await waitFor(() => expect(resetRoomSession).toHaveBeenCalledWith(1));
  });
});
