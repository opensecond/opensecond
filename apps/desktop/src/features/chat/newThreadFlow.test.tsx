import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PickerPage, ProvidersPage, RoomRow, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import AddModelsDialog from "@/features/providers/AddModelsDialog.tsx";
import ModelPicker from "@/features/providers/ModelPicker.tsx";
import { changePicker, loadPicker, resetPickerStore, usePicker } from "@/features/providers/pickerStore.ts";
import { UnifiedSidebar } from "@/features/shell/UnifiedSidebar.tsx";
import { previewPickerPage } from "@/state/previewProviders.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { NewThreadView } from "./NewThreadView.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetPickerStore();
});

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
  { id: 2, name: "Work", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
];

const PROVIDERS_PAGE: ProvidersPage = {
  descriptors: [],
  ceiling: "auto",
  instances: [
    {
      id: "claude-mac",
      driver: "claude",
      continuationFamily: "claude",
      device: "office-pc",
      label: "Office Claude",
      initials: "OC",
      enabled: true,
      available: true,
      health: { installed: true, auth: "authenticated" },
      source: "runner",
      models: [
        {
          id: "claude-sonnet-5-5",
          name: "Claude Sonnet 5.5",
          shortName: "Sonnet 5.5",
          isDefault: true,
          options: [
            {
              id: "effort",
              label: "Effort",
              kind: "select",
              default: "medium",
              choices: [
                { value: "low", label: "Low" },
                { value: "medium", label: "Medium" },
                { value: "high", label: "High" },
              ],
            },
          ],
        },
      ],
      modeChoices: [{ mode: "auto", label: "Auto", allowed: true }],
    },
  ],
};

function renderWithStore(node: React.ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Desktop New Thread end-to-end wiring", () => {
  it("navigates to { kind: 'newThread' } from sidebar button and Cmd/Ctrl+N", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState((s) => ({
      spaces: SPACES,
      spacesLoaded: true,
      activeSpaceId: 2,
      state: { ...s.state!, rooms: [{ id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true, space: 1 }], agents: [] },
    }));
    renderWithStore(<UnifiedSidebar isMac={true} />, store);

    fireEvent.click(screen.getByTestId("sidebar-new-thread"));
    expect(store.getState().route).toEqual({ kind: "newThread", spaceId: 2 });

    store.getState().navigate({ kind: "room", roomId: 1 });
    fireEvent.keyDown(window, { key: "n", metaKey: true });
    expect(store.getState().route).toEqual({ kind: "newThread", spaceId: 2 });
  });

  it("creates a thread in one POST /api/threads call with project, device, Own copy, and draft model/effort, refreshes state, and opens the new room", async () => {
    const createThread = vi.fn().mockResolvedValue({ id: 321, title: "Fix retry headers" });
    const refreshRoomState = vi.fn().mockResolvedValue(undefined);
    const selectRoom = vi.fn();
    const putAgentBrain = vi.fn();
    const client = {
      getProviders: vi.fn().mockResolvedValue(PROVIDERS_PAGE),
      createThread,
      putAgentBrain,
    };

    const rooms: RoomRow[] = [
      { id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true, space: 1, projectName: "acme-api" },
    ];

    const store = createWorkspaceStore({ demoMode: null });
    store.setState((s) => ({
      connectionMode: "live",
      activeSpaceId: 2,
      spaces: SPACES,
      spacesLoaded: true,
      getClient: () => client as unknown as OpenSecondApiClient,
      refreshRoomState,
      selectRoom,
      loadRuntimeDetails: vi.fn().mockResolvedValue(undefined),
      runtime: {
        target: {
          room: 1,
          target: "auto",
          current: { label: "Server", online: true, own: false },
          pinnable: true,
          huts: [{ machine: "office-pc", label: "Office PC", online: true }],
        },
        loading: false,
        error: null,
      },
      state: {
        ...s.state!,
        rooms,
        projects: [],
        machines: { "office-pc": null },
      },
    }));

    renderWithStore(<NewThreadView spaceId={2} isMac={false} />, store);

    // Pick Project
    fireEvent.click(screen.getByTestId("new-thread-pill-project"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "acme-api" }));

    // Pick Device
    fireEvent.click(screen.getByTestId("new-thread-pill-device"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Office PC · On now/ }));

    // Toggle Own copy
    fireEvent.click(screen.getByTestId("new-thread-pill-worktree"));
    expect(screen.getByTestId("new-thread-pill-worktree")).toHaveAttribute("aria-pressed", "true");

    // Pick Draft Model & Effort without touching Main's global brain
    await waitFor(() => expect(client.getProviders).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByTestId("new-thread-model-pill"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Sonnet 5\.5 · Office Claude/ }));
    fireEvent.click(screen.getByTestId("new-thread-model-pill"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Effort: High" }));
    expect(screen.getByTestId("new-thread-model-pill")).toHaveTextContent("Sonnet 5.5 · High");

    // Type prompt and send
    const input = screen.getByTestId("new-thread-input");
    fireEvent.change(input, { target: { value: "Fix retry headers\nAdd unit tests too" } });
    fireEvent.click(screen.getByTestId("new-thread-send"));

    await waitFor(() =>
      expect(createThread).toHaveBeenCalledWith({
        title: "Fix retry headers",
        initialMessage: "Fix retry headers\nAdd unit tests too",
        spaceId: 2,
        device: "office-pc",
        target: { machine: "office-pc", cwd: "acme-api", worktree: true },
        instanceId: "claude-mac",
        driver: "claude",
        model: "claude-sonnet-5-5",
        effort: "high",
      }),
    );

    expect(putAgentBrain).not.toHaveBeenCalled();
    await waitFor(() => expect(refreshRoomState).toHaveBeenCalledWith(321));
    expect(selectRoom).toHaveBeenCalledWith(321);
  });

  it("uses GET/PUT /api/rooms/{id}/picker for non-Main rooms instead of PUT /api/agents/main/brain", async () => {
    const basePage = previewPickerPage();
    const updatedPage: PickerPage = {
      ...basePage,
      selection: { instanceId: "primary", model: "claude-opus-5-5", options: [{ id: "effort", value: "high" }], mode: "auto" },
    };
    const transport = {
      get: vi.fn().mockResolvedValue(basePage),
      put: vi.fn().mockResolvedValue(updatedPage),
      post: vi.fn().mockResolvedValue({}),
    };
    const putAgentBrain = vi.fn().mockResolvedValue({ agentId: "main" });
    const getAgentBrain = vi.fn().mockResolvedValue({ agentId: "main" });
    const client = {
      transport,
      getProviders: vi.fn().mockResolvedValue(PROVIDERS_PAGE),
      getProviderPreferences: vi.fn().mockResolvedValue({ favorites: [] }),
      saveProviderPreferences: vi.fn((p: unknown) => Promise.resolve(p)),
      getPools: vi.fn().mockResolvedValue({ pools: [] }),
      getAgentBrain,
      putAgentBrain,
      resetRoomSession: vi.fn().mockResolvedValue(undefined),
    };
    const src = { client: client as unknown as OpenSecondApiClient, preview: false };

    const Probe = () => {
      const page = usePicker(src, 42);
      return <span data-testid="room42-model">{page?.selection?.model ?? "none"}</span>;
    };
    render(<Probe />);
    loadPicker(src, 42);

    await waitFor(() => expect(screen.getByTestId("room42-model")).toHaveTextContent("claude-sonnet-5-5"));
    expect(transport.get).toHaveBeenCalledWith("/api/rooms/42/picker");
    expect(getAgentBrain).not.toHaveBeenCalled();

    const change = {
      selection: { instanceId: "primary", model: "claude-opus-5-5", options: [{ id: "effort", value: "high" }], mode: "auto" as const },
    };
    await act(() => changePicker(src, 42, change));
    expect(transport.put).toHaveBeenCalledWith("/api/rooms/42/picker", change);
    expect(putAgentBrain).not.toHaveBeenCalled();
    expect(screen.getByTestId("room42-model")).toHaveTextContent("claude-opus-5-5");
  });

  it("moves a running non-Main thread via POST /api/threads/{id}/move-device while preserving cwd", async () => {
    const page = previewPickerPage();
    const transport = {
      get: vi.fn().mockResolvedValue(page),
      put: vi.fn().mockResolvedValue(page),
      post: vi.fn().mockResolvedValue({
        threadId: 42,
        previousDevice: "pc",
        targetDevice: "server",
        handoverPending: true,
        quiescedTurn: false,
      }),
    };
    const client = {
      transport,
      getProviders: vi.fn().mockResolvedValue(PROVIDERS_PAGE),
      putAgentBrain: vi.fn(),
    };
    const src = { client: client as unknown as OpenSecondApiClient, preview: false };
    const store = createWorkspaceStore({ demoMode: null });
    store.setState((s) => ({
      connectionMode: "live",
      getClient: () => client as unknown as OpenSecondApiClient,
      refreshRoomState: vi.fn().mockResolvedValue(undefined),
      roomMessages: { 42: [{ id: 1, mine: true, text: "Running", time: "Now", at: "2026-12-31T12:00:00Z" }] },
      runtime: {
        target: {
          room: 42,
          target: { machine: "pc", cwd: "~/code/billing" },
          current: { label: "Home (PC)", online: true, own: true, machine: "pc", folder: "billing" },
          pinnable: true,
          huts: [{ machine: "pc", label: "Home (PC)", online: true }],
        },
        loading: false,
        error: null,
      },
      state: {
        ...s.state!,
        roomTarget: { label: "Home (PC)", online: true, own: true, machine: "pc", folder: "billing" },
        rooms: [{ id: 42, name: "Billing thread", unread: 0, needs: 0, busy: true, active: true, space: 1 }],
      },
    }));

    const Probe = () => {
      const p = usePicker(src, 42);
      return <ModelPicker page={p} room={42} src={src} isMac={false} onSetup={vi.fn()} />;
    };
    renderWithStore(<Probe />, store);
    loadPicker(src, 42);

    await screen.findByTestId("model-picker");
    fireEvent.click(screen.getByRole("tab", { name: "Server Claude · Server" }));
    fireEvent.click(screen.getByRole("option", { name: /Claude Opus 5.5/ }));
    fireEvent.click(await screen.findByTestId("device-follows-accept"));

    await waitFor(() =>
      expect(transport.post).toHaveBeenCalledWith("/api/threads/42/move-device", {
        device: "server",
        cwd: "~/code/billing",
      }),
    );
  });

  it("routes AddModelsDialog api_key to credentials and custom_server to account (Models)", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const onOpenChange = vi.fn();
    renderWithStore(<AddModelsDialog open={true} onOpenChange={onOpenChange} />, store);

    const dialog = screen.getByTestId("add-models-dialog");
    fireEvent.click(within(dialog).getByTestId("add-models-path-api_key"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "credentials" });

    fireEvent.click(within(dialog).getByTestId("add-models-path-custom_server"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "account" });
  });
});
