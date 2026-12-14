import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PickerChange, PickerPage, ProviderPreferences } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { RuntimeCapsule } from "@/features/chat/RuntimeCapsule.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { previewPickerPage } from "@/state/previewProviders.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { changePicker, loadPicker, resetPickerStore, usePicker } from "./pickerStore.ts";
import { modelChoices, pickedOf, reasoningOf } from "./providerModel.ts";

afterEach(() => {
  cleanup();
  resetPickerStore();
});

function pickerClient(page: PickerPage | Error = previewPickerPage()) {
  return {
    getPicker: page instanceof Error ? vi.fn().mockRejectedValue(page) : vi.fn().mockResolvedValue(page),
    putPicker: vi.fn((_room: number, change: PickerChange) => Promise.resolve({ ...(page as PickerPage), ...change })),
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

const lastSelection = (client: ReturnType<typeof pickerClient>) => client.putPicker.mock.calls.at(-1)?.[1].selection;

describe("room header chip", () => {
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

  it("falls back to Default model when the picker can't be loaded", async () => {
    const client = pickerClient(new Error("Not Found"));
    renderCapsule(client);
    expect(await screen.findByText("Couldn't load this room's models.")).toBeInTheDocument();
    expect(screen.getByTestId("room-runtime-capsule")).toHaveTextContent("Default model");
    expect(screen.queryByTestId("model-picker")).not.toBeInTheDocument();
  });
});

describe("model picker", () => {
  it("renders the rail, the selected instance's models, the effort pane and the access modes from the page", async () => {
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
    // The coloured badge picks black or white text by contrast; the server's own has none.
    expect(within(tabs[1]!).getByTestId("provider-badge").style.backgroundColor).not.toBe("");
    expect(within(tabs[4]!).getByTestId("provider-badge").style.backgroundColor).toBe("");

    const options = within(picker).getAllByRole("option");
    expect(options.map((o) => o.textContent)).toEqual(["Claude Opus 5.5Ctrl+1", "Claude Sonnet 5.5Ctrl+2", "Claude Haiku 5.5Ctrl+3"]);
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    const effort = within(screen.getByTestId("model-options")).getByRole("radiogroup", { name: "Effort" });
    expect(
      within(effort)
        .getAllByRole("radio")
        .map((r) => r.textContent),
    ).toEqual(["Low", "Medium", "High", "Extra high", "Max"]);
    expect(within(effort).getByRole("radio", { name: "High" })).toHaveAttribute("aria-checked", "true");

    const modes = screen.getByRole("radiogroup", { name: "Access mode" });
    expect(within(modes).getByRole("radio", { name: "Auto" })).toHaveAttribute("aria-checked", "true");
    const full = within(modes).getByRole("radio", { name: "Full access" });
    expect(full).toBeDisabled();
    expect(full).toHaveAttribute("title", "Above the owner's ceiling (Auto).");
    expect(modes).toHaveTextContent("Full access: Above the owner's ceiling (Auto). Proof approvals still apply.");
  });

  it("writes the room's selection when a model, an effort or a mode is picked", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.click(await screen.findByRole("option", { name: /Claude Opus 5.5/ }));
    await waitFor(() =>
      expect(lastSelection(client)).toEqual({
        instanceId: "primary",
        model: "claude-opus-5-5",
        options: [{ id: "effort", value: "high" }],
        mode: "auto",
      }),
    );

    fireEvent.click(screen.getByRole("radio", { name: "Max" }));
    await waitFor(() => expect(lastSelection(client)?.options).toEqual([{ id: "effort", value: "max" }]));

    fireEvent.click(screen.getByRole("radio", { name: "Ask first" }));
    await waitFor(() => expect(lastSelection(client)?.mode).toBe("supervised"));
    expect(client.putPicker).toHaveBeenCalledTimes(3);
  });

  it("shows an ACP agent's thinking levels and nothing for a model without options", async () => {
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
    expect(screen.getByTestId("model-options")).toHaveTextContent("Gemini 4 Carbon takes no options.");

    fireEvent.click(screen.getByRole("radio", { name: "Auto-accept edits" }));
    await waitFor(() => expect(lastSelection(client)?.mode).toBe("auto-edits"));
  });

  it("picks the visible rows with Ctrl+1 to Ctrl+8 while open (Cmd on a Mac)", async () => {
    const client = pickerClient();
    renderCapsule(client, true, true);
    expect(await screen.findByRole("option", { name: /Claude Haiku 5.5/ })).toHaveTextContent("⌘3");
    fireEvent.keyDown(window, { key: "3", ctrlKey: true });
    expect(client.putPicker).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "3", metaKey: true });
    await waitFor(() => expect(lastSelection(client)?.model).toBe("claude-haiku-5-5"));
    fireEvent.keyDown(window, { key: "9", metaKey: true });
    expect(client.putPicker).toHaveBeenCalledTimes(1);
  });

  it("filters by search and lists favourites across instances, starring and unstarring them", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.change(await screen.findByRole("textbox", { name: "Search models" }), { target: { value: "hai" } });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Claude Haiku 5.5Ctrl+1"]);

    fireEvent.click(screen.getByRole("button", { name: "Star Claude Haiku 5.5" }));
    await waitFor(() =>
      expect(client.putPicker).toHaveBeenLastCalledWith(1, {
        favorites: [
          { instanceId: "primary", model: "claude-opus-5-5" },
          { instanceId: "acp", model: "gemini-4-neon" },
          { instanceId: "primary", model: "claude-haiku-5-5" },
        ],
      }),
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Search models" }), { target: { value: "" } });
    fireEvent.click(screen.getByRole("tab", { name: "Favorites" }));
    const rows = screen.getAllByRole("option");
    expect(rows.map((o) => o.textContent)).toEqual(["PCClaude Opus 5.5Ctrl+1", "GAGemini 4 NeonCtrl+2", "PCClaude Haiku 5.5Ctrl+3"]);
    fireEvent.click(screen.getByRole("button", { name: "Unstar Gemini 4 Neon" }));
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
  });

  it("keeps an unavailable instance's models from being picked", async () => {
    const client = pickerClient();
    renderCapsule(client);
    fireEvent.click(await screen.findByRole("tab", { name: /Laptop Claude/ }));
    expect(screen.getByTestId("model-picker")).toHaveTextContent("Not signed in on MacBook");
    for (const row of screen.getAllByRole("option")) expect(row).toBeDisabled();
  });

  it("supports reordering models & favorites, hiding/unhiding, active pool badge, and Start afresh", async () => {
    const prefsSpy = vi.fn((p: ProviderPreferences) => Promise.resolve(p));
    const client = {
      ...pickerClient(),
      getProviderPreferences: vi.fn().mockResolvedValue({ favorites: previewPickerPage().favorites, modelOrder: {}, hiddenModels: [] }),
      saveProviderPreferences: prefsSpy,
    };
    const store = renderCapsule(client);
    const picker = await screen.findByTestId("model-picker");
    expect(screen.getByTestId("picker-active-pool")).toHaveTextContent("Pool: Claude Home Pool");

    fireEvent.click(screen.getByTestId("picker-reorder-toggle"));
    fireEvent.click(within(picker).getByRole("button", { name: "Move Claude Haiku 5.5 up" }));
    await waitFor(() =>
      expect(prefsSpy).toHaveBeenCalledWith(
        expect.objectContaining({ modelOrder: { primary: ["claude-opus-5-5", "claude-haiku-5-5", "claude-sonnet-5-5"] } }),
      ),
    );
    expect(
      within(picker)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["Claude Opus 5.5", "Claude Haiku 5.5", "Claude Sonnet 5.5"]);

    fireEvent.click(within(picker).getByRole("button", { name: "Hide Claude Opus 5.5" }));
    await waitFor(() =>
      expect(
        within(picker)
          .getAllByRole("option")
          .map((o) => o.textContent),
      ).toEqual(["Claude Haiku 5.5", "Claude Sonnet 5.5"]),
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
      expect(prefsSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          favorites: [
            { instanceId: "acp", model: "gemini-4-neon" },
            { instanceId: "primary", model: "claude-opus-5-5" },
          ],
        }),
      ),
    );

    const callsBeforeAfresh = prefsSpy.mock.calls.length;
    fireEvent.click(screen.getByTestId("picker-start-afresh"));
    await waitFor(() => expect(client.putPicker).toHaveBeenCalledWith(1, { startAfresh: true }));
    expect(prefsSpy).toHaveBeenCalledTimes(callsBeforeAfresh);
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
      getProviderPreferences: vi.fn().mockResolvedValue({ favorites: base.favorites, modelOrder: {}, hiddenModels: [] }),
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
            {JSON.stringify({ fav: r1?.favorites.length ?? 0, order: r1?.modelOrder ?? {}, hidden: r1?.hiddenModels?.length ?? 0 })}
          </span>
          <span data-testid="r2">
            {JSON.stringify({ fav: r2?.favorites.length ?? 0, order: r2?.modelOrder ?? {}, hidden: r2?.hiddenModels?.length ?? 0 })}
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
  it("puts the page back and rethrows when the server refuses a change", async () => {
    const client = pickerClient();
    client.putPicker.mockRejectedValueOnce(new Error("Room not found"));
    const src = { client: client as unknown as OpenSecondApiClient, preview: false };
    const Probe = () => <span data-testid="favs">{usePicker(src, 7)?.favorites.length ?? "none"}</span>;
    render(<Probe />);
    loadPicker(src, 7);
    await waitFor(() => expect(screen.getByTestId("favs")).toHaveTextContent("2"));
    expect(client.getPicker).toHaveBeenCalledWith(7);
    let refused: unknown;
    await act(() => changePicker(src, 7, { favorites: [] }).catch((err: unknown) => void (refused = err)));
    expect(refused).toEqual(new Error("Room not found"));
    expect(client.putPicker).toHaveBeenCalledWith(7, { favorites: [] });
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
