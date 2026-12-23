import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ProviderCreate, ProviderInstance, ProviderWrite } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { previewProvidersPage, previewWrite } from "@/state/previewProviders.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { deriveId, envProblem } from "./ProviderEditor.tsx";
import { resetProvidersStore } from "./providersStore.ts";
import { SettingsProvidersPane } from "./SettingsProvidersPane.tsx";

afterEach(() => {
  cleanup();
  resetProvidersStore();
});

const SECRET = "test-key-never-shown-again";

function providersClient() {
  const stored = (base: ProviderInstance | ProviderCreate, write: ProviderWrite) => Promise.resolve(previewWrite(base, write, ["apiKey"]));
  return {
    getProviders: vi.fn().mockResolvedValue(previewProvidersPage()),
    createProvider: vi.fn((create: ProviderCreate) => stored(create, create)),
    putProvider: vi.fn((device: string, id: string, write: ProviderWrite) =>
      stored(
        previewProvidersPage().instances.find((i) => i.device === device && i.id === id)!,
        write,
      ),
    ),
    deleteProvider: vi.fn().mockResolvedValue(undefined),
    getAcpRegistry: vi.fn().mockResolvedValue({ agents: [], total: 0 }),
  };
}

function renderPane(client = providersClient()) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({ connectionMode: "live", getClient: () => client as unknown as OpenSecondApiClient });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <SettingsProvidersPane />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return client;
}

const dialog = () => screen.getByRole("dialog");
const next = () => fireEvent.click(within(dialog()).getByRole("button", { name: "Next" }));
const type = (name: string | RegExp, value: string) =>
  fireEvent.change(within(dialog()).getByRole("textbox", { name }), { target: { value } });

async function openWizard() {
  fireEvent.click(await screen.findByRole("button", { name: "Add provider" }));
  return within(await screen.findByRole("dialog"));
}

describe("Add provider wizard", () => {
  it("walks Provider, Identity and Config and adds a local ACP command with its arguments and environment", async () => {
    const client = renderPane();
    const w = await openWizard();
    expect(w.getByRole("listitem", { current: "step" })).toHaveTextContent("Provider");
    expect(w.getByRole("combobox")).toHaveTextContent("Home (PC)");
    expect(w.getAllByRole("radio").map((r) => r.querySelector("span")?.textContent)).toEqual([
      "Claude Code",
      "Codex",
      "ACP agent",
      "API key",
    ]);
    expect(w.getByRole("button", { name: "Next" })).toBeDisabled();

    fireEvent.click(w.getByRole("radio", { name: /ACP agent/ }));
    next();
    expect(w.getByRole("listitem", { current: "step" })).toHaveTextContent("Identity");
    expect(w.getByRole("textbox", { name: "Label" })).toHaveValue("ACP agent");
    expect(w.getByRole("textbox", { name: "Instance ID" })).toHaveValue("acp-agent");
    type("Label", "Qwen Coder");
    expect(w.getByRole("textbox", { name: "Instance ID" })).toHaveValue("qwen-coder");
    fireEvent.click(w.getByRole("radio", { name: "#0D9488" }));
    next();

    expect(w.getByRole("listitem", { current: "step" })).toHaveTextContent("Config");
    const add = w.getByRole("button", { name: "Add provider" });
    expect(add).toBeDisabled();
    type("Executable", "qwen");
    expect(add).toBeEnabled();
    type("Arguments 1", "--acp");
    fireEvent.click(w.getByRole("button", { name: "Add argument" }));
    type("Arguments 2", "--yolo");
    fireEvent.click(w.getByRole("button", { name: "Remove Arguments 2" }));

    fireEvent.click(w.getByRole("button", { name: "Add variable" }));
    expect(w.getByRole("switch", { name: "Variable 1 sensitive" })).toHaveAttribute("aria-checked", "true");
    expect(w.getByLabelText("Variable 1 value")).toHaveAttribute("type", "password");
    type("Variable 1 name", "LD_PRELOAD");
    expect(w.getByText("LD_PRELOAD can't be set here.")).toBeInTheDocument();
    expect(add).toBeDisabled();
    type("Variable 1 name", "QWEN_TOKEN");
    fireEvent.change(w.getByLabelText("Variable 1 value"), { target: { value: "tok-123" } });

    fireEvent.click(add);
    await waitFor(() =>
      expect(client.createProvider).toHaveBeenCalledWith({
        device: "Home (PC)",
        id: "qwen-coder",
        driver: "acp",
        label: "Qwen Coder",
        accent: "#0D9488",
        config: { command: "qwen", args: ["--acp"] },
        env: [{ name: "QWEN_TOKEN", value: "tok-123", sensitive: true }],
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const detail = await screen.findByTestId("provider-detail");
    expect(detail).toHaveTextContent("Qwen Coder");
    expect(detail).toHaveTextContent("QWEN_TOKEN");
    expect(document.body).not.toHaveTextContent("tok-123");
  });

  it("adds _2 to an id the device already has, and refuses one that is taken", async () => {
    renderPane();
    const w = await openWizard();
    fireEvent.click(w.getByRole("radio", { name: /ACP agent/ }));
    next();
    type("Label", "ACP");
    expect(w.getByRole("textbox", { name: "Instance ID" })).toHaveValue("acp_2");
    type("Instance ID", "acp");
    expect(w.getByText("Taken on Home (PC).")).toBeInTheDocument();
    expect(w.getByRole("button", { name: "Next" })).toBeDisabled();
    type("Instance ID", "-bad");
    expect(w.getByRole("button", { name: "Next" })).toBeDisabled();
    type("Instance ID", "agent-b");
    expect(w.getByRole("button", { name: "Next" })).toBeEnabled();
  });

  it("takes an API key write-only and never shows it again", async () => {
    const client = renderPane();
    const w = await openWizard();
    fireEvent.click(w.getByRole("radio", { name: /API key/ }));
    next();
    next();
    expect(w.getByRole("textbox", { name: "Base URL" })).toBeInTheDocument();
    expect(w.queryByRole("textbox", { name: "AWS region" })).not.toBeInTheDocument();
    const key = w.getByLabelText("API key");
    expect(key).toHaveAttribute("type", "password");
    expect(w.getByText("Stored on the device only, never sent back.")).toBeInTheDocument();
    expect(w.getByRole("button", { name: "Add provider" })).toBeDisabled();
    fireEvent.change(key, { target: { value: SECRET } });
    fireEvent.click(w.getByRole("button", { name: "Add provider" }));
    await waitFor(() => expect(client.createProvider).toHaveBeenCalled());
    expect(client.createProvider.mock.calls[0]![0]).toMatchObject({ driver: "http", config: { endpoint: "api", apiKey: SECRET } });
    const detail = await screen.findByTestId("provider-detail");
    expect(detail).toHaveTextContent("Set · test••••");
    expect(document.body).not.toHaveTextContent(SECRET);
  });

  it("lists featured drivers first and the rest behind Show more", async () => {
    const client = providersClient();
    const page = previewProvidersPage();
    page.descriptors.push({
      driver: "future",
      label: "Future agent",
      description: "One per device.",
      featured: false,
      multiInstance: false,
      env: false,
      fields: [],
      modes: [],
    });
    client.getProviders.mockResolvedValue(page);
    renderPane(client);
    const w = await openWizard();
    expect(w.queryByRole("radio", { name: /Future agent/ })).not.toBeInTheDocument();
    fireEvent.click(w.getByRole("button", { name: "Show more" }));
    expect(w.getByRole("radio", { name: /Future agent/ })).toBeEnabled();
    expect(w.queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
  });

  it("shows the device's refusal in the wizard", async () => {
    const client = providersClient();
    client.createProvider.mockRejectedValueOnce(new Error("Instance id taken on this device."));
    renderPane(client);
    const w = await openWizard();
    fireEvent.click(w.getByRole("radio", { name: /^Claude Code/ }));
    next();
    next();
    fireEvent.click(w.getByRole("button", { name: "Add provider" }));
    expect(await w.findByRole("alert")).toHaveTextContent("Instance id taken on this device.");
  });
});

describe("Edit configuration and Remove provider", () => {
  it("replaces or clears a stored secret and keeps a sensitive value it doesn't see", async () => {
    const client = renderPane();
    fireEvent.click(await screen.findByRole("button", { name: "Bedrock details" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit configuration" }));
    const w = within(await screen.findByRole("dialog"));
    expect(w.getByRole("textbox", { name: "AWS region" })).toHaveValue("us-east-1");
    expect(w.getByText("Set · sk-a••••")).toBeInTheDocument();
    fireEvent.click(w.getByRole("button", { name: "Clear" }));
    expect(w.getByText("Removed when you save")).toBeInTheDocument();
    // The key is required: it can be replaced, not left empty.
    expect(w.getByRole("button", { name: "Save" })).toBeDisabled();
    fireEvent.click(w.getByRole("button", { name: "Replace" }));
    fireEvent.change(w.getByLabelText("API key"), { target: { value: SECRET } });
    fireEvent.click(w.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(client.putProvider).toHaveBeenCalled());
    expect(client.putProvider.mock.calls[0]!.slice(0, 2)).toEqual(["MacBook", "bedrock"]);
    expect(client.putProvider.mock.calls[0]![2].config).toEqual({ endpoint: "bedrock", apiKey: SECRET, region: "us-east-1" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByTestId("provider-detail")).toHaveTextContent("Set · test••••");
    expect(document.body).not.toHaveTextContent(SECRET);

    fireEvent.click(screen.getByRole("button", { name: "Gemini (agy) details" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit configuration" }));
    const acp = within(await screen.findByRole("dialog"));
    expect(acp.getByLabelText("Variable 1 value")).toHaveAttribute("placeholder", "Stored · ••••");
    expect(acp.getByRole("textbox", { name: "Arguments 2" })).toHaveValue("--sandbox");
    fireEvent.click(acp.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(client.putProvider).toHaveBeenCalledTimes(2));
    expect(client.putProvider.mock.calls[1]![2].env).toEqual([
      { name: "GEMINI_API_KEY", sensitive: true },
      { name: "AGY_LOG", sensitive: false, value: "warn" },
    ]);
  });

  it("removes an instance after a confirm, and leaves the server's own read-only", async () => {
    const client = renderPane();
    fireEvent.click(await screen.findByRole("button", { name: "Server Claude details" }));
    expect(screen.getByTestId("provider-detail")).toHaveTextContent("change it on the server");
    expect(screen.queryByRole("button", { name: "Edit configuration" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Laptop Claude details" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove provider" }));
    const confirm = within(await screen.findByRole("dialog"));
    expect(confirm.getByText("Remove Laptop Claude?")).toBeInTheDocument();
    fireEvent.click(confirm.getByRole("button", { name: "Remove provider" }));
    await waitFor(() => expect(client.deleteProvider).toHaveBeenCalledWith("MacBook", "laptop"));
    await waitFor(() => expect(screen.queryByTestId("provider-row-MacBook/laptop")).not.toBeInTheDocument());
    expect(screen.queryByTestId("provider-detail")).not.toBeInTheDocument();
  });
});

describe("wizard rules", () => {
  it("derives ids from labels and checks environment names", () => {
    expect(deriveId("  Team Max (EU) ", [])).toBe("team-max-eu");
    expect(deriveId("Team Max", ["team-max", "team-max_2"])).toBe("team-max_3");
    expect(deriveId("!!!", [])).toBe("provider");
    expect(envProblem("GEMINI_API_KEY")).toBe("");
    expect(envProblem("path")).toBe("path can't be set here.");
    expect(envProblem("DYLD_INSERT_LIBRARIES")).not.toBe("");
    expect(envProblem("OPENSECOND_TOKEN")).not.toBe("");
    expect(envProblem("1ABC")).not.toBe("");
  });
});
