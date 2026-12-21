import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { WhereItLivesPane } from "./WhereItLivesPane.tsx";
import { DEMO_MOVE, DEMO_RENT_ACCOUNT, DEMO_TIERS } from "./whereDemo.ts";

vi.mock("@/features/huts/CloudProvisionerDialog.tsx", () => ({
  CloudProvisionerDialog: ({ open }: { open: boolean }) => (open ? <div data-testid="provisioner-dialog" /> : null),
}));
vi.mock("@/features/huts/MoveServerDialog.tsx", () => ({
  MoveServerDialog: ({ open, initialMode }: { open: boolean; initialMode?: string }) =>
    open ? <div data-testid="move-dialog">{initialMode}</div> : null,
}));

function renderPane({ demo = false, client }: { demo?: boolean; client?: Partial<OpenSecondApiClient> } = {}) {
  window.history.replaceState({}, "", demo ? "/?demo=1" : "/");
  const store = createWorkspaceStore({ demoMode: client ? null : "preview" });
  store.setState(client ? { connectionMode: "live", getClient: () => client as OpenSecondApiClient } : { connectionMode: "preview" });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WhereItLivesPane />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

afterEach(() => {
  cleanup();
  window.history.replaceState({}, "", "/");
});

describe("Settings › Where it lives", () => {
  it("draws the frame in the preview: own server, tiers with prices and the move preview", async () => {
    renderPane({ demo: true });
    expect(screen.getByTestId("where-own")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("where-rent-account")).toHaveTextContent(DEMO_RENT_ACCOUNT);
    for (const t of DEMO_TIERS) expect(screen.getByText(t.price!)).toBeInTheDocument();
    expect(screen.getByTestId("where-tier-standard")).toHaveAttribute("aria-checked", "true");
    for (const s of DEMO_MOVE) expect(screen.getByTestId(`where-move-${s.id}`)).toHaveTextContent(s.label);
    fireEvent.click(screen.getByTestId("where-create-server"));
    expect(await screen.findByTestId("provisioner-dialog")).toBeInTheDocument();
  });

  it("uses the real provider catalog in a real workspace, with no made-up prices or account", async () => {
    const getProvisionProviders = vi.fn(() =>
      Promise.resolve({
        providers: [
          {
            provider: "digital_ocean",
            displayName: "DigitalOcean",
            hasApi: true,
            regions: [{ id: "tor1", name: "Toronto 1", available: true }],
            sizes: [
              {
                id: "s-1vcpu-2gb",
                name: "Basic",
                vcpus: 1,
                memoryMb: 2048,
                diskGb: 50,
                architecture: "x86_64",
                regions: ["tor1"],
                available: true,
              },
            ],
          },
        ],
        openTcpPorts: [],
        maxUserDataBytes: 0,
        supportedSshKeyTypes: [],
      }),
    );
    renderPane({ client: { getProvisionProviders } as unknown as Partial<OpenSecondApiClient> });
    expect(screen.getByTestId("where-this")).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByText(/Studio Mac/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("where-move-here"));
    expect(await screen.findByTestId("move-dialog")).toHaveTextContent("migrate");

    fireEvent.click(screen.getByTestId("where-own"));
    expect(await screen.findByTestId("where-tier-s-1vcpu-2gb")).toHaveTextContent("1 CPU · 2 GB · 50 GB disk");
    expect(screen.getByTestId("where-region-tor1")).toBeInTheDocument();
    expect(screen.queryByTestId("where-rent-account")).not.toBeInTheDocument();
    expect(screen.queryByText("$12/mo")).not.toBeInTheDocument();
    expect(getProvisionProviders).toHaveBeenCalled();
  });

  it("sends OpenSecond Cloud to the existing setup", () => {
    const store = renderPane({
      client: { getProvisionProviders: vi.fn(() => Promise.resolve({ providers: [] })) } as unknown as Partial<OpenSecondApiClient>,
    });
    fireEvent.click(screen.getByTestId("where-cloud"));
    fireEvent.click(screen.getByTestId("where-set-up-cloud"));
    expect(store.getState().route).toMatchObject({ kind: "settings", pane: "devices" });
  });
});
