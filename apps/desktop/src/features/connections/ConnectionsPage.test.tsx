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

  it("opens a connected app on its own page, with its full setup one click away", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(await screen.findByTestId("connection-tile-gmail"));
    const page = screen.getByTestId("connection-detail");
    expect(page).toHaveTextContent("Gmail");
    expect(page).toHaveTextContent("Connected");
    expect(page).toHaveTextContent("What your assistant may do");
    expect(navigate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("connection-detail-settings"));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "connections", pluginId: "gmail" });
  });

  it("filters by search", async () => {
    renderPage();
    fireEvent.change(await screen.findByTestId("connections-search"), { target: { value: "drive" } });
    expect(screen.getByTestId("connection-tile-googledrive")).toBeTruthy();
    expect(screen.queryByTestId("connection-tile-gmail")).toBeNull();
  });

  it("lists your own machines under Your computer, not with the apps", async () => {
    renderPage();
    const computer = await screen.findByTestId("connections-computer");
    expect(within(computer).getByText("Chrome · Work profile")).toBeTruthy();
    expect(within(computer).getByText("OpenSecond Hands · your Mac")).toBeTruthy();
    expect(screen.queryByTestId("connection-tile-chrome")).toBeNull();
  });

  it("a connection that needs you opens its own page, and Sign in again opens its setup", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(within(await screen.findByTestId("connections-needs-banner")).getByRole("button", { name: "Fix" }));
    const detail = screen.getByTestId("connection-detail");
    expect(within(detail).getByText("Waiting on this")).toBeTruthy();
    fireEvent.click(screen.getByTestId("connection-detail-signin"));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "connections", pluginId: "mcp" });
    fireEvent.click(screen.getByTestId("connection-detail-back"));
    expect(screen.getByTestId("connections-page")).toBeTruthy();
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

  it("connecting an app: choose what it may do, sign in, then what it can do now (preview)", async () => {
    renderPage();
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connection-row-homeassistant"));
    expect(within(screen.getByTestId("connect-step-choose")).getByText("Lock or unlock the front door")).toBeTruthy();
    fireEvent.click(screen.getByTestId("connect-continue"));
    expect(screen.getByText("Sign in on Home Assistant")).toBeTruthy();
    expect(await screen.findByText("Home Assistant is connected", undefined, { timeout: 4000 })).toBeTruthy();
  });
});

describe("on a real server", () => {
  it("with nothing connected, shows the first-time page", async () => {
    renderPage("offline");
    expect(await screen.findByTestId("connections-first-time")).toBeTruthy();
    expect(screen.getByText("Nothing connected yet")).toBeTruthy();
    fireEvent.click(screen.getByTestId("connections-browse-all"));
    expect(screen.getByTestId("connection-row-airbnb")).toBeTruthy();
  });

  it("connecting an app hands the setup to the assistant with your choices, and never claims it's connected", async () => {
    const store = renderPage("offline");
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-browse-all"));
    fireEvent.click(screen.getByTestId("connection-row-homeassistant"));
    fireEvent.click(screen.getByTestId("connect-continue"));
    await screen.findByTestId("connect-step-handed-off");
    expect(sendPrompt).toHaveBeenCalledWith(1, expect.stringContaining("Lock or unlock the front door: Ask me"));
    expect(screen.queryByText("Home Assistant is connected")).toBeNull();
  });
});

describe("numbers the server can't report yet", () => {
  it("show sample values in preview only", async () => {
    renderPage();
    expect((await screen.findByTestId("connections-stat-unapproved")).textContent).toBe("0sent without your OK");
    expect(screen.getAllByText("Read only").length).toBeGreaterThan(0);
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
