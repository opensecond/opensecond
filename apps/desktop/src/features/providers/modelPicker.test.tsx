import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { AgentBrainWrite, PickerInstance, PickerPage, PoolsPage, ProviderPreferences, ProvidersPage } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { RuntimeCapsule } from "@/features/chat/RuntimeCapsule.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { previewPickerPage } from "@/state/previewProviders.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { changePicker, loadPicker, resetPickerStore, usePicker } from "./pickerStore.ts";
import { modelChoices, pickedOf, reasoningOf } from "./providerModel.ts";
import { accountColors, markOf, providerMarkKind } from "./ProviderMark.tsx";

afterEach(() => {
  cleanup();
  resetPickerStore();
});

function toProvidersPage(page: PickerPage): ProvidersPage {
  return {
    descriptors: [],
    ceiling: page.ceiling,
    instances: page.instances.map((i) => ({
      id: i.id,
      driver: i.driver,
      continuationFamily: i.driver === "acp" ? `acp:${i.id}` : i.driver,
      device: i.device,
      label: i.label,
      initials: i.initials,
      ...(i.accent ? { accent: i.accent } : {}),
      enabled: true,
      health: { installed: true, auth: i.auth },
      source: i.device === "server" ? "server" : "runner",
      models: i.models,
      available: i.available,
      ...(i.why ? { why: i.why } : {}),
      modeChoices: i.modes,
    })),
  };
}

function toPoolsPage(page: PickerPage): PoolsPage {
  return {
    pools: (page.pools ?? []).map((p) => ({
      id: p.id,
      label: p.label,
      driver: p.driver,
      continuationFamily: p.continuationFamily,
      device: p.device,
      groups: [],
      groupsOnly: false,
      enabled: true,
      defaultCooldownSecs: 3600,
      relinkOnFailover: true,
      updatedAt: "2026-12-23T00:00:00Z",
      members: (p.memberIds ?? []).map((id, idx) => ({
        instanceId: id,
        device: p.device ?? "server",
        label: id,
        initials: id.slice(0, 2).toUpperCase(),
        driver: p.driver,
        order: idx,
        enabled: true,
        canWork: id === p.activeInstanceId,
      })),
    })),
  };
}

function pickerClient(page: PickerPage | Error = previewPickerPage()) {
  const base = page instanceof Error ? null : page;
  const prefs: ProviderPreferences = {
    favorites: base?.favorites ?? [],
    modelOrder: base?.modelOrder ?? {},
    hiddenModels: base?.hiddenModels ?? [],
    defaultChat: base?.selection ?? null,
  };
  return {
    getProviders: page instanceof Error ? vi.fn().mockRejectedValue(page) : vi.fn().mockResolvedValue(toProvidersPage(page)),
    getProviderPreferences: vi.fn().mockResolvedValue(prefs),
    saveProviderPreferences: vi.fn((p: ProviderPreferences) => Promise.resolve(p)),
    getPools: vi.fn().mockResolvedValue(base ? toPoolsPage(base) : { pools: [] }),
    putAgentBrain: vi.fn((_agentId: string, write: AgentBrainWrite) =>
      Promise.resolve({
        agentId: _agentId,
        primary: write.primary ?? null,
        policyId: write.policyId ?? null,
        options: write.options ?? {},
        mode: write.mode ?? null,
      }),
    ),
    resetRoomSession: vi.fn().mockResolvedValue(undefined),
    getRoomTarget: vi.fn().mockResolvedValue({ room: 1, target: "auto", current: null, pinnable: true, huts: [] }),
    refreshRoomState: vi.fn(),
  };
}

function renderCapsule(client: ReturnType<typeof pickerClient>, open = true, isMac = false, ownPopover = false) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    getClient: () => client as unknown as OpenSecondApiClient,
    loadRuntimeDetails: vi.fn().mockResolvedValue(undefined),
    refreshRoomState: vi.fn().mockResolvedValue(undefined),
    runtimePopoverOpen: open,
  });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <RuntimeCapsule roomId={1} isMac={isMac} ownPopover={ownPopover} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

const lastBrainWrite = (client: ReturnType<typeof pickerClient>) => client.putAgentBrain.mock.calls.at(-1)?.[1];

describe("standalone chip with its own popover", () => {
  it("names the room's model and opens a picker of its own, leaving the composer's closed", async () => {
    const store = renderCapsule(pickerClient(), false, false, true);
    const chip = screen.getByTestId("room-header-model-chip");
    await waitFor(() => expect(chip).toHaveTextContent("Sonnet 5.5 · High"));
    expect(screen.queryByTestId("model-picker")).toBeNull();
    fireEvent.click(chip);
    expect(await screen.findByTestId("model-picker")).toBeInTheDocument();
    expect(store.getState().runtimePopoverOpen).toBe(false);
  });
});

describe("composer chip", () => {
  it("shows the selected instance's badge, the model's short name and its effort", async () => {
    renderCapsule(pickerClient(), false);
    const chip = screen.getByTestId("room-runtime-capsule");
    await waitFor(() => expect(chip).toHaveTextContent("Sonnet 5.5 · High"));
    expect(within(chip).getByTestId("provider-badge")).toHaveTextContent("PC");
  });

  it("falls back to Default model when providers can't be loaded", async () => {
    const client = pickerClient(new Error("Not Found"));
    renderCapsule(client);
    expect(await screen.findByText("Couldn't load this channel's models.")).toBeInTheDocument();
    expect(screen.getByTestId("room-runtime-capsule")).toHaveTextContent("Default model");
    expect(screen.queryByTestId("model-picker")).not.toBeInTheDocument();
  });
});

describe("model picker", () => {
  it("renders the rail, the selected instance's models, the effort pane and the access modes from canonical providers", async () => {
    renderCapsule(pickerClient());
    const picker = await screen.findByTestId("model-picker");
    const tabs = within(picker).getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("aria-label"))).toEqual([
      "Favorites",
      "Personal Claude · Home (PC)",
      "Team Max · Home (PC)",
      "Gemini (agy) · Home (PC)",
      "Server Claude · Server",
      "Laptop Claude · MacBook · Not signed in on MacBook",
    ]);
    expect(tabs[1]).toHaveAttribute("aria-selected", "true");
    expect(tabs[5]).toHaveAttribute("data-off");
    const fills = tabs.slice(1).map((t) => within(t).getByTestId("provider-badge").style.backgroundColor);
    expect(fills.every(Boolean)).toBe(true);
    expect(new Set(fills).size).toBe(fills.length);

    const options = within(picker).getAllByRole("option");
    expect(options.map((o) => o.textContent)).toEqual(["PCClaude Opus 5.5Ctrl+1", "PCClaude Sonnet 5.5Ctrl+2", "PCClaude Haiku 5.5Ctrl+3"]);
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    const effort = within(screen.getByTestId("model-options")).getByRole("radiogroup", { name: "Effort" });
    expect(
      within(effort)
        .getAllByRole("radio")
        .map((r) => r.textContent),
    ).toEqual(["Low", "Medium", "High", "Extra high", "Max"]);
    expect(within(effort).getByRole("radio", { name: "High" })).toHaveAttribute("aria-checked", "true");

    expect(screen.queryByRole("radiogroup", { name: "Access mode" })).toBeNull();
    const access = screen.getByTestId("picker-access-trigger");
    expect(access).toHaveAccessibleName("Access: Auto");
    fireEvent.click(access);
    expect(access).toHaveAttribute("aria-expanded", "true");
    const modes = screen.getByRole("radiogroup", { name: "Access mode" });
    expect(within(modes).getByRole("radio", { name: "Auto" })).toHaveAttribute("aria-checked", "true");
    const full = within(modes).getByRole("radio", { name: "Full access" });
    expect(full).toBeDisabled();
    expect(full).toHaveAttribute("title", "Above the owner's ceiling (Auto).");
    expect(modes).toHaveTextContent("Full access: Above the owner's ceiling (Auto). Proof approvals still apply.");
  });

  it("writes the agent's brain via PUT /api/agents/{id}/brain when a model, an effort or a mode is picked", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.click(await screen.findByRole("option", { name: /Claude Opus 5.5/ }));
    await waitFor(() =>
      expect(lastBrainWrite(client)).toEqual({
        primary: {
          device: "Home (PC)",
          instanceId: "primary",
          driver: "claude",
          continuationFamily: "claude",
          model: "claude-opus-5-5",
          options: { effort: "high" },
          costClass: "included_quota",
          supportsNativeSwarm: true,
          supportsGuardedGate: true,
        },
        policyId: null,
        options: { effort: "high" },
        mode: "auto",
      }),
    );

    fireEvent.click(screen.getByRole("radio", { name: "Max" }));
    await waitFor(() => expect(lastBrainWrite(client)?.options).toEqual({ effort: "max" }));

    fireEvent.click(screen.getByTestId("picker-access-trigger"));
    fireEvent.click(screen.getByRole("radio", { name: "Ask first" }));
    await waitFor(() => expect(lastBrainWrite(client)?.mode).toBe("supervised"));
    expect(screen.queryByRole("radiogroup", { name: "Access mode" })).toBeNull();
    expect(client.putAgentBrain).toHaveBeenCalledTimes(3);
  });

  it("previews a hovered model's thinking levels and folds the options column away for a model without options", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.click(await screen.findByRole("tab", { name: "Gemini (agy) · Home (PC)" }));
    fireEvent.mouseEnter(screen.getByRole("option", { name: /Gemini 4 Neon/ }).parentElement!);
    const levels = screen.getByRole("radiogroup", { name: "Thinking level" });
    expect(
      within(levels)
        .getAllByRole("radio")
        .map((r) => r.textContent),
    ).toEqual(["Low", "Medium", "High"]);
    expect(within(levels).getByRole("radio", { name: "Medium" })).toHaveAttribute("aria-checked", "true");

    fireEvent.mouseEnter(screen.getByRole("option", { name: /Gemini 4 Carbon/ }).parentElement!);
    expect(within(screen.getByTestId("model-options")).getByRole("radiogroup", { name: "Effort" })).toHaveTextContent("Sonnet 5.5");

    fireEvent.click(screen.getByRole("option", { name: /Gemini 4 Carbon/ }));
    await waitFor(() => expect(screen.queryByTestId("model-options")).toBeNull());
    expect(screen.getByTestId("model-picker")).not.toHaveAttribute("data-opts");
    expect(screen.queryByText(/takes no options/)).toBeNull();

    fireEvent.click(screen.getByTestId("picker-access-trigger"));
    fireEvent.click(screen.getByRole("radio", { name: "Auto-accept edits" }));
    await waitFor(() => expect(lastBrainWrite(client)?.mode).toBe("auto-edits"));
  });

  it("picks the visible rows with Ctrl+1 to Ctrl+8 while open (Cmd on a Mac)", async () => {
    const client = pickerClient();
    renderCapsule(client, true, true);
    expect(await screen.findByRole("option", { name: /Claude Haiku 5.5/ })).toHaveTextContent("⌘3");
    fireEvent.keyDown(window, { key: "3", ctrlKey: true });
    expect(client.putAgentBrain).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "3", metaKey: true });
    await waitFor(() => expect(lastBrainWrite(client)?.primary?.model).toBe("claude-haiku-5-5"));
    fireEvent.keyDown(window, { key: "9", metaKey: true });
    expect(client.putAgentBrain).toHaveBeenCalledTimes(1);
  });

  it("filters by cross-source search and lists favourites across instances, starring and unstarring via preferences", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.change(await screen.findByRole("textbox", { name: "Search models" }), { target: { value: "hai" } });
    const searchOpts = screen.getAllByRole("option");
    expect(searchOpts.map((o) => o.textContent)).toEqual([
      "PCClaude Haiku 5.5Home (PC)Ctrl+1",
      "TMClaude Haiku 5.5Home (PC)Ctrl+2",
      "SCClaude Haiku 5.5CloudCtrl+3",
      "LCClaude Haiku 5.5MacBookCtrl+4",
    ]);

    fireEvent.click(screen.getAllByRole("button", { name: "Star Claude Haiku 5.5" })[0]!);
    await waitFor(() =>
      expect(client.saveProviderPreferences).toHaveBeenLastCalledWith(
        expect.objectContaining({
          favorites: [
            { instanceId: "primary", model: "claude-opus-5-5" },
            { instanceId: "acp", model: "gemini-4-neon" },
            { instanceId: "primary", model: "claude-haiku-5-5" },
          ],
          defaultChat: previewPickerPage().selection,
        }),
      ),
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Search models" }), { target: { value: "" } });
    fireEvent.click(screen.getByRole("tab", { name: "Favorites" }));
    const rows = screen.getAllByRole("option");
    expect(rows.map((o) => o.textContent)).toEqual(["PCClaude Opus 5.5Ctrl+1", "GAGemini 4 NeonCtrl+2", "PCClaude Haiku 5.5Ctrl+3"]);
    fireEvent.click(screen.getByRole("button", { name: "Unstar Gemini 4 Neon" }));
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
  });

  it("shows progressive provider family filter pills, cross-source device search, and lazy AddModelsDialog", async () => {
    const client = pickerClient();
    const store = renderCapsule(client);
    const picker = await screen.findByTestId("model-picker");

    const families = within(picker).getByTestId("model-picker-family-tabs");
    expect(within(families).getByTestId("model-picker-family-claude")).toBeInTheDocument();
    expect(within(families).getByTestId("model-picker-family-gemini")).toBeInTheDocument();
    expect(within(families).queryByTestId("model-picker-family-ollama")).toBeNull();
    expect(within(families).queryByTestId("model-picker-family-openrouter")).toBeNull();

    fireEvent.change(screen.getByRole("textbox", { name: "Search models" }), { target: { value: "cloud opus" } });
    expect(within(picker).getByTestId("picker-hit-device-backup-claude-opus-5-5")).toHaveTextContent("Cloud");

    fireEvent.click(screen.getByTestId("model-picker-add-models"));
    const dialog = await screen.findByTestId("add-models-dialog");
    expect(within(dialog).getByTestId("add-models-path-sign_in")).toHaveTextContent("Sign in");
    expect(within(dialog).getByTestId("add-models-path-api_key")).toHaveTextContent("Paste a key");
    expect(within(dialog).getByTestId("add-models-path-local_device")).toHaveTextContent("Run on a device");
    expect(within(dialog).getByTestId("add-models-path-custom_server")).toHaveTextContent("Your own server");

    fireEvent.click(within(dialog).getByTestId("add-models-path-local_device"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "machines" }));
  });

  it("confirms moving device before switching model on a running thread", async () => {
    const client = pickerClient();
    const store = renderCapsule(client);
    act(() => {
      store.setState({
        roomMessages: { 1: [{ id: 10, mine: true, text: "Working on API", time: "Now", at: "2026-12-31T12:00:00Z" }] },
      });
    });

    await screen.findByTestId("model-picker");
    fireEvent.click(screen.getByRole("tab", { name: "Server Claude · Server" }));
    fireEvent.click(screen.getByRole("option", { name: /Claude Opus 5.5/ }));

    const banner = await screen.findByTestId("device-follows-confirm");
    expect(banner).toHaveTextContent("Move this session from Home (PC) to Cloud?");
    expect(client.putAgentBrain).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("device-follows-cancel"));
    expect(screen.queryByTestId("device-follows-confirm")).toBeNull();
    expect(client.putAgentBrain).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("option", { name: /Claude Opus 5.5/ }));
    fireEvent.click(await screen.findByTestId("device-follows-accept"));
    await waitFor(() => expect(lastBrainWrite(client)?.primary?.instanceId).toBe("backup"));
  });

  it("keeps an unavailable instance's models from being picked", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.click(await screen.findByRole("tab", { name: /Laptop Claude/ }));
    expect(screen.getByTestId("model-picker")).toHaveTextContent("Not signed in on MacBook");
    for (const row of screen.getAllByRole("option")) expect(row).toBeDisabled();
  });

  it("supports reordering models & favorites, hiding/unhiding, active pool badge, and Start afresh via resetRoomSession", async () => {
    const client = pickerClient();
    const store = renderCapsule(client);
    const picker = await screen.findByTestId("model-picker");
    expect(screen.getByTestId("picker-active-pool")).toHaveTextContent("Pool: Claude Home Pool");

    fireEvent.click(screen.getByTestId("picker-reorder-toggle"));
    fireEvent.click(within(picker).getByRole("button", { name: "Move Claude Haiku 5.5 up" }));
    await waitFor(() =>
      expect(client.saveProviderPreferences).toHaveBeenCalledWith(
        expect.objectContaining({ modelOrder: { primary: ["claude-opus-5-5", "claude-haiku-5-5", "claude-sonnet-5-5"] } }),
      ),
    );
    expect(
      within(picker)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["PCClaude Opus 5.5", "PCClaude Haiku 5.5", "PCClaude Sonnet 5.5"]);

    fireEvent.click(within(picker).getByRole("button", { name: "Hide Claude Opus 5.5" }));
    await waitFor(() =>
      expect(
        within(picker)
          .getAllByRole("option")
          .map((o) => o.textContent),
      ).toEqual(["PCClaude Haiku 5.5", "PCClaude Sonnet 5.5"]),
    );
    fireEvent.click(screen.getByTestId("picker-show-hidden"));
    expect(within(picker).getByRole("option", { name: /Claude Opus 5.5/ })).toHaveTextContent("Hidden");
    fireEvent.click(within(picker).getByRole("button", { name: "Unhide Claude Opus 5.5" }));
    await waitFor(() => expect(within(picker).getAllByRole("option")).toHaveLength(3));

    fireEvent.click(within(picker).getByRole("tab", { name: "Favorites" }));
    const favOpts = within(picker).getAllByRole("option");
    const firstFavRow = favOpts[0]!.closest(".mp-row")!;
    const secondFavRow = favOpts[1]!.closest(".mp-row")!;
    fireEvent.dragStart(firstFavRow);
    fireEvent.dragOver(secondFavRow);
    fireEvent.drop(secondFavRow);
    await waitFor(() =>
      expect(client.saveProviderPreferences).toHaveBeenLastCalledWith(
        expect.objectContaining({
          favorites: [
            { instanceId: "acp", model: "gemini-4-neon" },
            { instanceId: "primary", model: "claude-opus-5-5" },
          ],
        }),
      ),
    );

    const callsBeforeAfresh = client.saveProviderPreferences.mock.calls.length;
    fireEvent.click(screen.getByTestId("picker-start-afresh"));
    await waitFor(() => expect(client.resetRoomSession).toHaveBeenCalledWith(1));
    expect(client.saveProviderPreferences).toHaveBeenCalledTimes(callsBeforeAfresh);
    await waitFor(() => expect(store.getState().refreshRoomState).toHaveBeenCalledWith(1));
    expect(await screen.findByText("Next turn will start afresh")).toBeInTheDocument();
  });
});

describe("picker store", () => {
  it("syncs favorites, modelOrder, and hiddenModels across cached rooms and rolls back if preferences save fails", async () => {
    let failPrefs = false;
    const base = previewPickerPage();
    const client = {
      ...pickerClient(base),
      saveProviderPreferences: vi.fn((p: ProviderPreferences) =>
        failPrefs ? Promise.reject(new Error("Sync failed")) : Promise.resolve(p),
      ),
    };
    const src = { client: client as unknown as OpenSecondApiClient, preview: false };
    const Probe = () => {
      const r1 = usePicker(src, 1);
      const r2 = usePicker(src, 2);
      return (
        <div>
          <span data-testid="r1">
            {JSON.stringify({ fav: r1?.favorites?.length ?? 0, order: r1?.modelOrder ?? {}, hidden: r1?.hiddenModels?.length ?? 0 })}
          </span>
          <span data-testid="r2">
            {JSON.stringify({ fav: r2?.favorites?.length ?? 0, order: r2?.modelOrder ?? {}, hidden: r2?.hiddenModels?.length ?? 0 })}
          </span>
        </div>
      );
    };
    render(<Probe />);
    loadPicker(src, 1);
    loadPicker(src, 2);
    await waitFor(() => expect(screen.getByTestId("r2")).toHaveTextContent('"fav":2'));

    await act(() =>
      changePicker(src, 1, {
        favorites: [{ instanceId: "primary", model: "claude-opus-5-5" }],
        modelOrder: { primary: ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"] },
        hiddenModels: [{ instanceId: "acp", model: "gemini-4-carbon" }],
      }),
    );
    expect(screen.getByTestId("r1")).toHaveTextContent('"fav":1');
    expect(screen.getByTestId("r2")).toHaveTextContent('"fav":1');
    expect(screen.getByTestId("r2")).toHaveTextContent('"primary":["claude-haiku-5-5","claude-sonnet-5-5","claude-opus-5-5"]');
    expect(screen.getByTestId("r2")).toHaveTextContent('"hidden":1');

    failPrefs = true;
    await act(() => changePicker(src, 1, { favorites: [] }).catch(() => undefined));
    expect(screen.getByTestId("r1")).toHaveTextContent('"fav":1');
    expect(screen.getByTestId("r2")).toHaveTextContent('"fav":1');
  });

  it("puts the page back and rethrows when saving preferences fails", async () => {
    const client = pickerClient();
    client.saveProviderPreferences.mockRejectedValueOnce(new Error("Preferences refused"));
    const src = { client: client as unknown as OpenSecondApiClient, preview: false };
    const Probe = () => <span data-testid="favs">{usePicker(src, 7)?.favorites?.length ?? "none"}</span>;
    render(<Probe />);
    loadPicker(src, 7);
    await waitFor(() => expect(screen.getByTestId("favs")).toHaveTextContent("2"));
    expect(client.getProviders).toHaveBeenCalledTimes(1);
    let refused: unknown;
    await act(() => changePicker(src, 7, { favorites: [] }).catch((err: unknown) => void (refused = err)));
    expect(refused).toEqual(new Error("Preferences refused"));
    expect(client.saveProviderPreferences).toHaveBeenCalled();
    expect(screen.getByTestId("favs")).toHaveTextContent("2");
  });

  it("derives the chip, the model list and the reasoning option from the page", () => {
    const page = previewPickerPage();
    expect(pickedOf(page)).toMatchObject({ instance: { id: "primary" }, model: { shortName: "Sonnet 5.5" }, reasoning: "High" });
    expect(pickedOf({ ...page, selection: undefined })).toBeNull();
    expect(modelChoices(page).map((m) => m.value)).toEqual([
      "claude-opus-5-5",
      "claude-sonnet-5-5",
      "claude-haiku-5-5",
      "gemini-4-neon",
      "gemini-4-carbon",
    ]);
    expect(modelChoices(page, "MacBook")).toHaveLength(3);
    expect(reasoningOf(page.instances[2]!.models[0])?.label).toBe("Thinking level");
    expect(reasoningOf(page.instances[2]!.models[1])).toBeUndefined();
  });
});

describe("picker footer and fold", () => {
  const huts = [
    { machine: "pc", label: "Home (PC)", online: true },
    { machine: "mac", label: "MacBook", online: false },
  ];

  it("explains why a server-only room cannot move to an online device", async () => {
    const store = renderCapsule(pickerClient());
    const why = "Main stays on the server's machine";
    act(() =>
      store.setState({
        runtime: {
          target: { room: 1, target: "auto", current: { label: "Server", online: true, own: false }, pinnable: false, why, huts },
          loading: false,
          error: null,
        },
      }),
    );
    await screen.findByTestId("model-picker");
    fireEvent.click(screen.getByTestId("picker-runs-on-trigger"));
    expect(screen.getByRole("button", { name: /Home \(PC\)/ })).toBeDisabled();
    expect(screen.getByText(why)).toBeInTheDocument();
  });

  it("shows a rejected device change and keeps the previous selection", async () => {
    const store = renderCapsule(pickerClient());
    act(() =>
      store.setState({
        setRoomTarget: vi.fn().mockRejectedValue(new Error("No runner called pc")),
        runtime: {
          target: { room: 1, target: "auto", current: { label: "Server", online: true, own: false }, pinnable: true, huts },
          loading: false,
          error: null,
        },
      }),
    );
    await screen.findByTestId("model-picker");
    const runs = screen.getByTestId("picker-runs-on-trigger");
    fireEvent.click(runs);
    fireEvent.click(screen.getByRole("button", { name: /Home \(PC\)/ }));
    expect(await screen.findByText("No runner called pc")).toBeInTheDocument();
    expect(runs).toHaveAccessibleName("Runs on: Server (auto)");
  });

  it("keeps access, where the room runs and Start afresh in one strip, each menu opening above it", async () => {
    const store = renderCapsule(pickerClient());
    const setRoomTarget = vi.fn().mockResolvedValue(undefined);
    act(() =>
      store.setState({
        setRoomTarget,
        runtime: {
          target: { room: 1, target: "auto", current: { label: "Server", online: true, own: false }, pinnable: true, huts },
          loading: false,
          error: null,
        },
      }),
    );
    await screen.findByTestId("model-picker");
    const runs = screen.getByTestId("picker-runs-on-trigger");
    expect(runs).toHaveAccessibleName("Runs on: Server (auto)");
    expect(screen.queryByRole("group", { name: "Runs on" })).toBeNull();

    fireEvent.click(runs);
    const group = screen.getByRole("group", { name: "Runs on" });
    expect(within(group).getByRole("button", { name: /Server \(auto\)/ })).toHaveAttribute("aria-pressed", "true");
    expect(within(group).getByRole("button", { name: /MacBook/ })).toBeDisabled();

    fireEvent.keyDown(within(group).getByRole("button", { name: /Home \(PC\)/ }), { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Runs on" })).toBeNull();
    expect(runs).toHaveFocus();
    expect(store.getState().runtimePopoverOpen).toBe(true);

    fireEvent.click(runs);
    fireEvent.click(screen.getByTestId("picker-access-trigger"));
    expect(screen.queryByRole("group", { name: "Runs on" })).toBeNull();
    fireEvent.click(runs);
    fireEvent.click(screen.getByRole("button", { name: /Home \(PC\)/ }));
    expect(setRoomTarget).toHaveBeenCalledWith(1, { target: { machine: "pc", cwd: "." } });
    expect(screen.queryByRole("group", { name: "Runs on" })).toBeNull();
  });

  it("folds a long list after the eight rows the shortcuts reach", async () => {
    const page = previewPickerPage();
    const acp = page.instances[2]!;
    acp.models = Array.from({ length: 11 }, (_, n) => ({ id: `gemini-${n}`, name: `Gemini ${n}`, shortName: `${n}`, isDefault: false }));
    renderCapsule(pickerClient(page));
    fireEvent.click(await screen.findByRole("tab", { name: "Gemini (agy) · Home (PC)" }));
    expect(screen.getAllByRole("option")).toHaveLength(8);
    expect(screen.getByTestId("picker-show-more")).toHaveTextContent("Show more (3)");
    fireEvent.click(screen.getByTestId("picker-show-more"));
    expect(screen.getAllByRole("option")).toHaveLength(11);
    expect(screen.queryByTestId("picker-show-more")).toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: "Favorites" }));
    fireEvent.click(screen.getByRole("tab", { name: "Gemini (agy) · Home (PC)" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Search models" }), { target: { value: "gemini" } });
    expect(screen.getAllByRole("option")).toHaveLength(11);
    expect(screen.queryByTestId("picker-show-more")).toBeNull();
  });
});

describe("provider marks", () => {
  const inst = (driver: PickerInstance["driver"], label: string, model = "x") => ({
    driver,
    label,
    models: [{ id: model, name: model, shortName: model, isDefault: false }],
  });

  it("shows each provider's own mark", () => {
    expect(markOf(inst("claude", "Work"))).toBe("claude");
    expect(markOf(inst("codex", "Codex"))).toBe("openai");
    expect(markOf(inst("acp", "agy", "claude-opus-5-5"))).toBe("gemini");
    expect(markOf(inst("acp", "Agent", "gemini-4-neon"))).toBe("gemini");
    expect(markOf(inst("http", "API key", "claude-opus-5-5"))).toBe("claude");
    expect(markOf(inst("http", "OpenRouter", "anthropic/claude-4"))).toBe("openrouter");
    expect(markOf(inst("http", "Local", "ollama/qwen3"))).toBe("ollama");
    expect(markOf(inst("acp", "Local agent"))).toBe("agent");
    expect(providerMarkKind("openai")).toBe("openai");
    expect(providerMarkKind("openrouter")).toBe("openrouter");
    expect(providerMarkKind("ollama")).toBe("ollama");
    expect(providerMarkKind("gemini")).toBe("gemini");
    expect(providerMarkKind("claude")).toBe("claude");
    expect(providerMarkKind("unknown")).toBe("agent");
  });

  it("gives accounts with no accent distinct colours, the same account on two devices included", () => {
    const at = (id: string, device: string, accent?: string) => ({ id, device, ...(accent ? { accent } : {}) });
    const list = [at("dev", "mac"), at("dev", "pc"), at("own", "pc", "#4F46E5"), at("max", "pc")];
    const colors = accountColors(list);
    const fills = list.map((i) => colors.get(`${i.device}/${i.id}`)?.backgroundColor);
    expect(fills[2]).toBe("#4F46E5");
    expect(new Set(fills).size).toBe(4);
  });
});
