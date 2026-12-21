import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ConnectAiPage } from "./ConnectAiPage.tsx";
import { ConnectGmailChromePage } from "./ConnectGmailChromePage.tsx";
import { ConnectWhatsAppPage } from "./ConnectWhatsAppPage.tsx";
import { DEMO_CHROME_PAIRING, DEMO_WHATSAPP_CHATS, DEMO_WHATSAPP_NUMBER } from "./connectDemo.ts";

vi.mock("@/features/connections/EngineSignInPanel.tsx", () => ({
  EngineSignInPanel: ({ engine }: { engine: string }) => <div data-testid="engine-sign-in">{engine}</div>,
}));
vi.mock("@/features/connections/ConnectFlowDialog.tsx", () => ({
  ConnectFlowDialog: ({ catalogEntry, entry }: { catalogEntry?: { id: string } | null; entry?: { id: string } | null }) => (
    <div data-testid="connect-flow">{catalogEntry?.id ?? entry?.id}</div>
  ),
}));

function renderPage(node: ReactNode, { demo = false, client }: { demo?: boolean; client?: Partial<OpenSecondApiClient> } = {}) {
  window.history.replaceState({}, "", demo ? "/?demo=1" : "/");
  const store = createWorkspaceStore({ demoMode: client ? null : "preview" });
  if (client) {
    store.setState({
      connectionMode: "live",
      getClient: () => client as OpenSecondApiClient,
      refreshRoomState: vi.fn(() => Promise.resolve()),
    });
  } else {
    store.setState({ connectionMode: "preview" });
  }
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

afterEach(() => {
  cleanup();
  window.history.replaceState({}, "", "/");
});

describe("Apps › Connect AI", () => {
  it("draws the frame in the preview and starts the Claude sign-in on Install", async () => {
    renderPage(<ConnectAiPage />, { demo: true });
    expect(screen.getByTestId("connect-ai-claude")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("Add a Claude account")).toBeInTheDocument();
    expect(screen.getByTestId("connect-ai-ollama-found")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("connect-ai-go"));
    expect(await screen.findByTestId("engine-sign-in")).toHaveTextContent("claude");
  });

  it("shows no made-up details in a real workspace and leaves on Cancel", () => {
    const store = renderPage(<ConnectAiPage />, { client: {} });
    expect(screen.queryByTestId("connect-ai-ollama-found")).not.toBeInTheDocument();
    expect(screen.queryByText(/Studio Mac/)).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("connect-ai-cancel"));
    expect(store.getState().route).toEqual({ kind: "connections" });
  });
});

describe("Apps › Connect Gmail & Chrome", () => {
  it("draws the frame in the preview with the pairing code", () => {
    renderPage(<ConnectGmailChromePage />, { demo: true });
    expect(screen.getByTestId("chrome-pair-panel")).toBeInTheDocument();
    expect(screen.getByTestId("chrome-pair-code")).toHaveTextContent(DEMO_CHROME_PAIRING.code);
  });

  it("opens the existing connect flow for an app password and pairs a real Chrome profile", async () => {
    const getConnectionsCatalog = vi.fn(() => Promise.resolve({ entries: [{ id: "imap" }, { id: "gmail" }] }));
    const listDiscoveredChromeProfiles = vi.fn(() =>
      Promise.resolve({
        profiles: [
          { browser: "chrome", browserLabel: "Chrome", profileDir: "Default", name: "Work", gaiaEmail: "sam@example.com", paired: false },
        ],
      }),
    );
    const chromeAction = vi.fn(() => Promise.resolve({ ok: true }));
    renderPage(<ConnectGmailChromePage />, {
      client: { getConnectionsCatalog, listDiscoveredChromeProfiles, chromeAction } as unknown as Partial<OpenSecondApiClient>,
    });

    fireEvent.click(screen.getByTestId("gmail-quick"));
    expect(await screen.findByTestId("connect-flow")).toHaveTextContent("imap");
    expect(getConnectionsCatalog).toHaveBeenCalledWith(expect.objectContaining({ q: "gmail" }));

    fireEvent.click(await screen.findByTestId("chrome-profile-chrome:Default"));
    fireEvent.click(screen.getByTestId("chrome-pair"));
    await waitFor(() => expect(chromeAction).toHaveBeenCalledWith({ kind: "add", label: "Work" }));
  });
});

describe("Apps › Connect WhatsApp", () => {
  it("draws the frame in the preview: QR, number and the chats waiting for a yes", () => {
    renderPage(<ConnectWhatsAppPage />, { demo: true });
    expect(screen.getByTestId("whatsapp-qr")).toBeInTheDocument();
    expect(screen.getByTestId("whatsapp-number")).toHaveTextContent(DEMO_WHATSAPP_NUMBER);
    const pending = DEMO_WHATSAPP_CHATS.find((c) => c.pending)!;
    fireEvent.click(screen.getByTestId(`whatsapp-allow-${pending.id}`));
    expect(screen.queryByTestId(`whatsapp-allow-${pending.id}`)).not.toBeInTheDocument();
  });

  it("asks the server for a linking code in a real workspace", async () => {
    const getWhatsApp = vi.fn(() => Promise.resolve({ state: "close" }));
    const whatsappAction = vi.fn(() => Promise.resolve({ qr: "link-value", code: null, text: "Scan it", error: null }));
    renderPage(<ConnectWhatsAppPage />, { client: { getWhatsApp, whatsappAction } as unknown as Partial<OpenSecondApiClient> });
    await waitFor(() => expect(whatsappAction).toHaveBeenCalledWith({ kind: "qr" }));
    expect(screen.queryByText(DEMO_WHATSAPP_NUMBER)).not.toBeInTheDocument();
  });
});
