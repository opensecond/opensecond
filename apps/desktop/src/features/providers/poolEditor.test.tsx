import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { FailoverHistoryPage, FailoverHistoryQuery, PoolView, PoolWrite } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { previewFailoverHistory, previewPoolsPage, previewProvidersPage } from "@/state/previewProviders.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { FailoverHistorySection, PoolEditorDialog, PoolsSection } from "./PoolEditor.tsx";
import { resetPoolsStore } from "./poolsStore.ts";
import { resetProvidersStore } from "./providersStore.ts";
import { SettingsProvidersPane } from "./SettingsProvidersPane.tsx";

afterEach(() => {
  cleanup();
  resetPoolsStore();
  resetProvidersStore();
  window.history.replaceState({}, "", "/");
});

function liveSrc(overrides: Record<string, unknown> = {}) {
  const providers = previewProvidersPage();
  const pools = previewPoolsPage();
  const history = previewFailoverHistory();
  const client = {
    getProviders: vi.fn().mockResolvedValue(providers),
    getPools: vi.fn().mockResolvedValue(pools),
    createPool: vi.fn((w: PoolWrite) =>
      Promise.resolve({
        ...pools.pools[0]!,
        id: w.id ?? "new-pool",
        label: w.label,
        continuationFamily: w.continuationFamily,
        driver: w.driver,
        device: w.device ?? null,
        groups: w.groups ?? [],
        groupsOnly: w.groupsOnly ?? false,
        enabled: w.enabled,
        defaultCooldownSecs: w.defaultCooldownSecs ?? 3600,
        relinkOnFailover: w.relinkOnFailover ?? true,
        members: (w.members ?? []).map((m) => ({
          instanceId: m.instanceId,
          device: m.device,
          label: providers.instances.find((x) => x.id === m.instanceId && x.device === m.device)?.label ?? m.instanceId,
          initials: "PC",
          driver: w.driver,
          order: m.order,
          optIn: m.optIn ?? false,
          enabled: m.enabled ?? true,
          canWork: true,
        })),
      } satisfies PoolView),
    ),
    updatePool: vi.fn((id: string, w: PoolWrite) =>
      Promise.resolve({ ...pools.pools.find((p) => p.id === id)!, ...w, id, members: pools.pools[0]!.members }),
    ),
    deletePool: vi.fn().mockResolvedValue({ ok: true }),
    getFailoverHistory: vi.fn(() => Promise.resolve(history)),
    ...overrides,
  };
  return { client, providers, pools };
}

function renderWithToast(ui: React.ReactElement, client?: Record<string, unknown>) {
  const store = createWorkspaceStore({ demoMode: null });
  if (client) store.setState({ connectionMode: "live", getClient: () => client as unknown as OpenSecondApiClient });
  else store.getState().enablePreviewDemo();
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("SettingsProvidersPane sub-views & PoolEditor", () => {
  it("opens initial sub-view from ?sub= query param and switches cleanly via SegmentedControl", async () => {
    window.history.replaceState({}, "", "/?sub=pools");
    renderWithToast(<SettingsProvidersPane />);
    expect(await screen.findByTestId("providers-pools-view")).toBeInTheDocument();
    expect(await screen.findByTestId("pool-card-claude-home")).toBeInTheDocument();
    expect(screen.getByTestId("pool-card-codex-shadow")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: "Failover History" }));
    expect(await screen.findByTestId("providers-failover-history")).toBeInTheDocument();
    expect(await screen.findByTestId("failover-event-105")).toHaveTextContent("Relinked");

    fireEvent.click(screen.getByRole("radio", { name: "Instances" }));
    expect(await screen.findByTestId("provider-row-Home (PC)/primary")).toBeInTheDocument();
  });

  it("initializes directly to Failover History when ?sub=history is set", async () => {
    window.history.replaceState({}, "", "/?sub=history");
    renderWithToast(<SettingsProvidersPane />);
    expect(await screen.findByTestId("providers-failover-history")).toBeInTheDocument();
    expect(await screen.findByTestId("failover-event-102")).toHaveTextContent("Exhausted");
  });

  it("toggles pool enabled optimistically, rolls back on server error, and deletes pools", async () => {
    const { client, providers } = liveSrc();
    let rejectUpdate: (e: Error) => void = () => undefined;
    client.updatePool = vi.fn(() => new Promise<PoolView>((_res, rej) => (rejectUpdate = rej)));
    const src = { preview: false, client: client as unknown as OpenSecondApiClient };
    renderWithToast(<PoolsSection src={src} providersPage={providers} />, client);

    const card = await screen.findByTestId("pool-card-claude-home");
    expect(card).toHaveTextContent("Claude Home Pool");
    expect(card).toHaveTextContent("Limited");
    const sw = screen.getByRole("switch", { name: "Enable Claude Home Pool" });
    fireEvent.click(sw);
    expect(sw).toHaveAttribute("aria-checked", "false");

    rejectUpdate(new Error("Server busy"));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Enable Claude Home Pool" })).toHaveAttribute("aria-checked", "true"));
    expect(await screen.findByText("Could not update Claude Home Pool")).toBeInTheDocument();

    fireEvent.click(within(card).getByRole("button", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete pool" }));
    await waitFor(() => expect(client.deletePool).toHaveBeenCalledWith("claude-home"));
    await waitFor(() => expect(screen.queryByTestId("pool-card-claude-home")).not.toBeInTheDocument());
  });

  it("filters compatible members by continuationFamily & device, supports button + drag reorder, and saves PoolWrite", async () => {
    const { client, providers } = liveSrc();
    const src = { preview: false, client: client as unknown as OpenSecondApiClient };
    const onClose = vi.fn();
    renderWithToast(<PoolEditorDialog pool={null} src={src} instances={providers.instances} onClose={onClose} />, client);

    const editor = screen.getByTestId("pool-editor");
    fireEvent.click(within(editor).getByLabelText("Compatible member"));
    const candText = screen.getByRole("listbox").textContent ?? "";
    expect(candText).toContain("Personal Claude");
    expect(candText).toContain("Server Claude");
    expect(candText).toContain("Bedrock");
    expect(candText).not.toContain("Codex Primary");
    expect(candText).not.toContain("Gemini (agy)");
    expect(candText).not.toContain("Autohand");
    fireEvent.keyDown(within(editor).getByLabelText("Compatible member"), { key: "Escape" });

    fireEvent.change(within(editor).getByLabelText("Pool label"), { target: { value: "Claude Priority" } });
    fireEvent.click(within(editor).getByLabelText("Device scope"));
    fireEvent.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Home (PC)" }));
    fireEvent.click(within(editor).getByLabelText("Compatible member"));
    expect(screen.getByRole("listbox").textContent ?? "").not.toContain("Server Claude");
    fireEvent.keyDown(within(editor).getByLabelText("Compatible member"), { key: "Escape" });

    const addBtn = within(editor).getByRole("button", { name: "Add member" });
    fireEvent.click(addBtn);
    fireEvent.click(addBtn);

    const list = screen.getByTestId("pool-members-list");
    expect(within(list).getByTestId("pool-member-Home (PC)/primary")).toHaveTextContent("5h 34%");
    expect(within(list).getByTestId("pool-member-Home (PC)/team-max")).toHaveTextContent("5h limit reached");

    fireEvent.click(within(list).getByRole("button", { name: "Move Team Max up" }));
    let ids = [...list.querySelectorAll("[data-testid^='pool-member-']")].map((n) => n.getAttribute("data-testid"));
    expect(ids).toEqual(["pool-member-Home (PC)/team-max", "pool-member-Home (PC)/primary"]);

    const primaryRow = within(list).getByTestId("pool-member-Home (PC)/primary");
    const teamRow = within(list).getByTestId("pool-member-Home (PC)/team-max");
    fireEvent.dragStart(primaryRow);
    fireEvent.dragOver(teamRow);
    fireEvent.drop(teamRow);
    ids = [...list.querySelectorAll("[data-testid^='pool-member-']")].map((n) => n.getAttribute("data-testid"));
    expect(ids).toEqual(["pool-member-Home (PC)/primary", "pool-member-Home (PC)/team-max"]);

    fireEvent.click(within(list).getByRole("switch", { name: "Team Max opt-in" }));
    fireEvent.click(within(list).getByRole("switch", { name: "Team Max enabled" }));
    fireEvent.click(within(editor).getByRole("button", { name: "Save" }));

    await waitFor(() => expect(client.createPool).toHaveBeenCalledTimes(1));
    expect(client.createPool).toHaveBeenCalledWith(
      expect.objectContaining({
        label: "Claude Priority",
        continuationFamily: "claude",
        driver: "claude",
        device: "Home (PC)",
        members: [
          expect.objectContaining({ instanceId: "primary", device: "Home (PC)", order: 0, enabled: true }),
          expect.objectContaining({ instanceId: "team-max", device: "Home (PC)", order: 1, optIn: true, enabled: false }),
        ],
      }),
    );
    expect(onClose).toHaveBeenCalled();
  });

  it("filters failover history by pool & device, shows all 5 outcomes, and loads more via before cursor", async () => {
    const first = previewFailoverHistory({ limit: 3 });
    const more: FailoverHistoryPage = { events: previewFailoverHistory().events.slice(3), hasMore: false };
    const { client, providers } = liveSrc({
      getFailoverHistory: vi.fn((q: FailoverHistoryQuery = {}) => {
        if (q.before === 103) return Promise.resolve(more);
        if (q.pool || q.device) return Promise.resolve(previewFailoverHistory(q));
        return Promise.resolve(first);
      }),
    });
    const src = { preview: false, client: client as unknown as OpenSecondApiClient };
    renderWithToast(<FailoverHistorySection src={src} providersPage={providers} />, client);

    expect(await screen.findByTestId("failover-event-105")).toHaveTextContent("Relinked");
    expect(screen.getByTestId("failover-event-104")).toHaveTextContent("Shared resume");
    expect(screen.getByTestId("failover-event-103")).toHaveTextContent("Manual reset");

    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    await waitFor(() => expect(client.getFailoverHistory).toHaveBeenCalledWith({ before: 103 }));
    expect(await screen.findByTestId("failover-event-102")).toHaveTextContent("Exhausted");
    expect(screen.getByTestId("failover-event-101")).toHaveTextContent("Started afresh");

    fireEvent.click(screen.getByLabelText("Filter by pool"));
    fireEvent.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Codex Shadow Pool" }));
    await waitFor(() => expect(client.getFailoverHistory).toHaveBeenCalledWith({ pool: "codex-shadow" }));
    expect(screen.queryByTestId("failover-event-105")).not.toBeInTheDocument();
    expect(screen.getByTestId("failover-event-104")).toBeInTheDocument();
  });
});
