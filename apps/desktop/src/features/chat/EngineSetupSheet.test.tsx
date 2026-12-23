import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { EngineSetupJob, EngineSetupStep, UnavailableModel } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { PREVIEW_ROOM_TARGET } from "@/state/previewFixtures.ts";
import { previewProvidersPage } from "@/state/previewProviders.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetPickerStore } from "@/features/providers/pickerStore.ts";
import { EngineSetupSheet } from "./EngineSetupSheet.tsx";
import { RuntimeCapsule } from "./RuntimeCapsule.tsx";

const ITEM: UnavailableModel = {
  model: "gemini-4-neon",
  why: "Gemini isn't set up on Workstation yet",
  missingEngine: "acp",
  machine: "workstation-1",
  deviceLabel: "Workstation",
  canAutoSetup: true,
  fallbackMachine: "home-pc",
  fallbackLabel: "Home PC",
};

const TITLES = ["Checking Workstation", "Installing Gemini CLI", "Configuring device", "Verifying", "Ready"];

function job(
  states: EngineSetupStep["state"][],
  state: EngineSetupJob["state"] = "running",
  extra: Partial<EngineSetupJob> = {},
): EngineSetupJob {
  return {
    jobId: "job-1",
    machine: "workstation-1",
    deviceLabel: "Workstation",
    engine: "acp",
    state,
    steps: TITLES.map((title, i) => ({ id: `step-${i}`, title, state: states[i] ?? "todo" })),
    startedAt: "2026-12-09T10:00:00Z",
    ...extra,
  };
}

function setup(client: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: null });
  const loadRuntimeDetails = vi.fn().mockResolvedValue(undefined);
  const setRoomTarget = vi.fn().mockResolvedValue(undefined);
  store.setState({ connectionMode: "live", getClient: () => client as unknown as OpenSecondApiClient, loadRuntimeDetails, setRoomTarget });
  const onClose = vi.fn();
  render(
    <WorkspaceStoreProvider value={store}>
      <EngineSetupSheet roomId={3} item={ITEM} onClose={onClose} />
    </WorkspaceStoreProvider>,
  );
  return { loadRuntimeDetails, setRoomTarget, onClose };
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: false });
});

afterEach(() => {
  cleanup();
  resetPickerStore();
  vi.useRealTimers();
});

describe("EngineSetupSheet", () => {
  it("starts setup, polls the job, shows each step live and refreshes the room when ready", async () => {
    const startEngineSetup = vi.fn().mockResolvedValue(job(["doing"]));
    const getEngineSetup = vi
      .fn()
      .mockResolvedValueOnce(job(["done", "doing"]))
      .mockResolvedValueOnce(job(["done", "done", "done", "done", "done"], "ready"));
    const { loadRuntimeDetails } = setup({ startEngineSetup, getEngineSetup });

    expect(screen.getByRole("dialog")).toHaveTextContent("Gemini isn't set up on Workstation yet");
    expect(screen.getByText(/you won't need a terminal/)).toBeInTheDocument();
    expect(screen.queryByText(/agent|runner|ACP/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Set up automatically" }));
    await advance(0);
    expect(startEngineSetup).toHaveBeenCalledWith("workstation-1", "acp");
    expect(screen.getByText("Checking Workstation").closest("li")).toHaveAttribute("data-state", "doing");

    await advance(1200);
    expect(getEngineSetup).toHaveBeenCalledWith("workstation-1", "job-1");
    expect(screen.getByText("Checking Workstation").closest("li")).toHaveAttribute("data-state", "done");
    expect(screen.getByText("Installing Gemini CLI").closest("li")).toHaveAttribute("data-state", "doing");

    await advance(1200);
    expect(screen.getByTestId("engine-setup-sheet")).toHaveAttribute("data-state", "ready");
    expect(screen.getByText("Gemini is ready on Workstation. You can pick it now.")).toBeInTheDocument();
    expect(loadRuntimeDetails).toHaveBeenCalledWith(3);
    expect(screen.queryByRole("button", { name: "Use Home PC instead" })).not.toBeInTheDocument();

    await advance(5000);
    expect(getEngineSetup).toHaveBeenCalledTimes(2);
  });

  it("offers Sign in while waiting for the owner and keeps polling, then Try again after a failure", async () => {
    const openExternal = vi.fn().mockResolvedValue(undefined);
    const bridgeModule = await import("@/platform/bridge.ts");
    const spy = vi.spyOn(bridgeModule, "getDesktopBridge").mockReturnValue({
      ...bridgeModule.getDesktopBridge(),
      shell: { openExternal },
    } as unknown as ReturnType<typeof bridgeModule.getDesktopBridge>);
    const startEngineSetup = vi
      .fn()
      .mockResolvedValue(job(["done", "done", "doing"], "sign_in", { signInUrl: "https://example.com/sign-in" }));
    const getEngineSetup = vi.fn().mockResolvedValue(job(["done", "done", "failed"], "failed", { message: "Workstation went offline." }));
    setup({ startEngineSetup, getEngineSetup });

    fireEvent.click(screen.getByRole("button", { name: "Set up automatically" }));
    await advance(0);
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(openExternal).toHaveBeenCalledWith("https://example.com/sign-in");

    await advance(1200);
    expect(getEngineSetup).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Workstation went offline.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await advance(0);
    expect(startEngineSetup).toHaveBeenCalledTimes(2);
    spy.mockRestore();
  });

  it("switches the room to the other device that already has the model", async () => {
    const { setRoomTarget, onClose } = setup({});
    fireEvent.click(screen.getByRole("button", { name: "Use Home PC instead" }));
    await advance(0);
    expect(setRoomTarget).toHaveBeenCalledWith(3, { target: { machine: "home-pc", cwd: "." } });
    expect(onClose).toHaveBeenCalled();
  });
});

describe("RuntimeCapsule unavailable models", () => {
  it("shows a Set up chip on a model the room's device can't run yet and opens the guided setup", async () => {
    vi.useRealTimers();
    const providers = previewProvidersPage();
    const agent = providers.instances.find((i) => i.driver === "acp")!;
    Object.assign(agent, { available: false, why: "Gemini isn't set up on Workstation yet" });
    const client = { getProviders: vi.fn().mockResolvedValue(providers) } as unknown as OpenSecondApiClient;
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      getClient: () => client,
      loadRuntimeDetails: vi.fn().mockResolvedValue(undefined),
      runtimePopoverOpen: true,
      runtime: { target: PREVIEW_ROOM_TARGET, loading: false, error: null },
    });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RuntimeCapsule roomId={1} isMac={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    fireEvent.click(await screen.findByRole("tab", { name: /Gemini \(agy\)/ }));
    expect(screen.getByTestId("model-picker")).toHaveTextContent("Gemini isn't set up on Workstation yet");
    const row = screen.getByRole("option", { name: /Gemini 4 Neon/ });
    expect(row).toHaveTextContent("Set up");
    expect(row).toBeEnabled();
    expect(screen.getByRole("option", { name: /Gemini 4 Carbon/ })).toBeDisabled();
    fireEvent.click(row);
    expect(await screen.findByRole("button", { name: "Set up automatically" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use Home PC instead" })).toBeInTheDocument();
  });
});
