import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { readServerAddress } from "./AddMcpServerDialog.tsx";
import { ConnectionsPage } from "./ConnectionsPage.tsx";

afterEach(cleanup);

function renderPage(mode: "preview" | "offline" = "preview") {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState({ connectionMode: mode });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <ConnectionsPage />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Connections · Yours", () => {
  it("shows what is set up, with the one that needs you first and in the banner", async () => {
    renderPage();
    const banner = await screen.findByTestId("connections-needs-banner");
    expect(within(banner).getByText("slack-socket")).toBeTruthy();
    expect(screen.getByTestId("connection-tile-gmail").getAttribute("data-state")).toBe("connected");
    expect(screen.getByTestId("connection-tile-mcp:slack-socket").getAttribute("data-state")).toBe("attention");
    await waitFor(() => expect(screen.getByTestId("connection-tile-claude").getAttribute("data-state")).toBe("connected"));
  });

  it("opens an app's setup in Settings › Connections", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(await screen.findByTestId("connection-tile-gmail"));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "connections", pluginId: "gmail" });
  });

  it("filters by search", async () => {
    renderPage();
    fireEvent.change(await screen.findByTestId("connections-search"), { target: { value: "chrome" } });
    expect(screen.getByTestId("connection-tile-chrome")).toBeTruthy();
    expect(screen.queryByTestId("connection-tile-gmail")).toBeNull();
  });
});

describe("Connections · Browse", () => {
  it("lists every app A to Z, and a category narrows it", async () => {
    renderPage();
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    expect(screen.getByTestId("connection-row-linear")).toBeTruthy();
    expect(screen.getByTestId("connection-row-gmail").textContent).toContain("Connected");
    fireEvent.click(screen.getByTestId("connections-cat-code"));
    expect(screen.getByTestId("connection-row-github")).toBeTruthy();
    expect(screen.queryByTestId("connection-row-gmail")).toBeNull();
  });

  it("AI assistants: connected ones to manage, the rest to connect, in the AI providers page", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-cat-ai"));
    const gemini = within(screen.getByTestId("connections-ai")).getByTestId("connection-ai-gemini");
    fireEvent.click(within(gemini).getByRole("button", { name: "Connect" }));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "account" });
  });

  it("Add an MCP server: a known app signs in on its own site, and each tool's choice goes to the assistant", async () => {
    const store = renderPage();
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    const submit = screen.getByTestId("add-mcp-submit");
    expect((submit as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "https://mcp.linear.app/sse" } });
    expect(screen.getByText("Found Linear")).toBeTruthy();
    expect(screen.getByTestId("add-mcp-signin-oauth").getAttribute("aria-checked")).toBe("true");
    expect(within(screen.getByTestId("add-mcp-tools")).getByText("Delete issues")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Sign in and add" }));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    const [room, prompt] = sendPrompt.mock.calls[0]!;
    expect(room).toBe(1);
    expect(prompt).toContain('"url": "https://mcp.linear.app/sse"');
    expect(prompt).toContain("OAuth on Linear");
    expect(prompt).toContain("Delete issues (delete_issue, archive_project): Never.");
  });

  it("an unknown server keeps the key out of chat", async () => {
    const store = renderPage();
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "https://mcp.acme.dev/sse" } });
    expect(screen.queryByTestId("add-mcp-signin-oauth")).toBeNull();
    fireEvent.click(screen.getByTestId("add-mcp-submit"));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    expect(sendPrompt.mock.calls[0]![1]).toContain("ACME_API_KEY");
    expect(sendPrompt.mock.calls[0]![1]).toContain("secret_link");
  });

  it("an app the server can't set up itself yet asks the assistant to find and add it", async () => {
    const store = renderPage();
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connection-row-airbnb"));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalledWith(1, expect.stringContaining("Connect Airbnb")));
  });
});

describe("numbers the server can't report yet", () => {
  it("show sample values in preview, and a dash on a real server rather than a made-up fact", async () => {
    renderPage();
    expect((await screen.findByTestId("connections-stat-unapproved")).textContent).toBe("0sent without your OK");
    cleanup();
    renderPage("offline");
    expect((await screen.findByTestId("connections-stat-unapproved")).textContent).toBe("—sent without your OK");
    expect(screen.queryByText("Read only")).toBeNull();
  });
});

describe("server addresses", () => {
  it("reads a URL as a remote server and a command as one on this computer", () => {
    expect(readServerAddress("https://mcp.linear.app/sse")).toMatchObject({ transport: "http", key: "linear" });
    expect(readServerAddress("npx -y @acme/mcp-server-notes")).toMatchObject({ transport: "stdio", key: "notes", command: "npx" });
    expect(readServerAddress("  ")).toBeNull();
  });
});

describe("links", () => {
  it("opensecond://connections opens the page; with an app it opens that app's setup", () => {
    expect(parseDeepLink("opensecond://connections")?.route).toEqual({ kind: "connections" });
    expect(parseDeepLink("opensecond://connections/gmail")?.route).toEqual({ kind: "settings", pane: "connections", pluginId: "gmail" });
  });
});
