import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClaudeCliStatus } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { CLAUDE_INSTALL_DOCS_URL } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import { OnboardingFlow } from "@/features/onboarding/OnboardingFlow.tsx";
import { ONBOARDING_API_PROVIDERS } from "@/features/onboarding/providerCatalog.ts";
import { resetIntakePrivacyStores } from "@/features/privacy/useIntakePrivacy.ts";
import { SettingsCredentialsPane } from "@/features/settings/SettingsCredentialsAndAgentsPanes.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { DESKTOP_STORE_TOKEN, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";
import type { AccountAuthState, HutStatusSnapshot } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

function selectProviderOption(label: string) {
  fireEvent.click(screen.getByLabelText("Provider"));
  fireEvent.click(screen.getByRole("option", { name: label }));
}

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  delete window.opensecond;
  vi.unstubAllGlobals();
  resetIntakePrivacyStores();
  resetDesktopKernelForTests();
});

const NOOP_HUT: HutStatusSnapshot = {
  available: true,
  running: true,
  url: "http://127.0.0.1:18990",
  port: 18990,
  binaryPath: "/opt/bin/opensecond-server",
  dataDir: "~/.local/share/opensecond/hut",
  logPath: "~/.local/state/opensecond/hut.log",
  keep: { whenClosed: false, atLogin: false },
  error: null,
};

function makeFetchForStatus(options: {
  claudeStatus?: () => ClaudeCliStatus | Promise<ClaudeCliStatus>;
  onGetClaudeQuery?: (searchParams: URLSearchParams) => void;
  onSaveProvider?: (body: Record<string, unknown>) => void;
  onTestProvider?: (body: Record<string, unknown>) => void;
  getProvider?: () => Record<string, unknown>;
  onPair?: (origin: string) => void;
}) {
  return vi.fn<typeof fetch>(async (input, init) => {
    const urlStr = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(urlStr);
    const method = (init?.method ?? "GET").toUpperCase();

    if (url.pathname === "/api/auth/pair") {
      options.onPair?.(url.origin);
      return new Response(JSON.stringify({ ok: true, access: "tok-auto", refresh: "ref-auto", device: 1 }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }

    if (url.pathname === "/api/state") {
      return new Response(
        JSON.stringify({
          room: 1,
          rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
          on: true,
          busy: false,
          chat: [],
          earlier: false,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }

    if (url.pathname === "/api/theme") {
      return new Response(
        JSON.stringify({
          choice: { preset: "ember", appearance: "dark", density: "comfortable", chatStyle: "flow" },
          presets: [],
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }

    if (url.pathname === "/api/agent/provider/claude") {
      options.onGetClaudeQuery?.(url.searchParams);
      const body = (await options.claudeStatus?.()) ?? { state: "not_installed", loggedIn: false };
      return new Response(JSON.stringify(body), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }

    if (url.pathname === "/api/agent/provider" && method === "GET") {
      return new Response(
        JSON.stringify(
          options.getProvider?.() ?? {
            keySet: false,
            usable: false,
            inUse: false,
          },
        ),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }

    if (url.pathname === "/api/agent/provider/test" && method === "POST") {
      const parsed = typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};
      options.onTestProvider?.(parsed);
      return new Response(
        JSON.stringify({
          checked: true,
          models: [{ id: (parsed.model as string | undefined) ?? "verified-model" }],
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }

    if (url.pathname === "/api/agent/provider" && method === "PUT") {
      const parsed = typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};
      options.onSaveProvider?.(parsed);
      return new Response(
        JSON.stringify({
          provider: parsed.provider,
          keySet: Boolean(parsed.apiKey),
          baseUrl: parsed.baseUrl,
          model: parsed.model,
          fastModel: parsed.fastModel,
          binaryPath: parsed.binaryPath,
          configDir: parsed.configDir,
          usable: true,
          inUse: true,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }

    return new Response(JSON.stringify({}), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  });
}

interface RenderOptions {
  connected?: boolean;
  onStartHut?: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode?: () => Promise<string>;
  onSaveSession?: (tokens: unknown) => Promise<void>;
}

async function renderOnboarding(fetchImpl: typeof fetch, opts: RenderOptions = {}) {
  const store = createWorkspaceStore({ fetchImpl, demoMode: null });
  getDesktopKernel()?.registerService(DESKTOP_STORE_TOKEN, store);
  if (opts.connected !== false) {
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
  } else {
    store.getState().setHutStatus({ ...NOOP_HUT, running: false, url: null });
  }
  const onStartHut = vi.fn(opts.onStartHut ?? (() => Promise.resolve(NOOP_HUT)));
  const onMintLocalPairCode = vi.fn(opts.onMintLocalPairCode ?? (() => Promise.resolve("PAIR-1001")));
  const onSaveSession = vi.fn(opts.onSaveSession ?? (() => Promise.resolve()));
  const utils = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <OnboardingFlow
            onStartHut={onStartHut}
            onMintLocalPairCode={onMintLocalPairCode}
            onSaveSession={onSaveSession}
            onSyncServerTheme={vi.fn()}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { store, onStartHut, onMintLocalPairCode, onSaveSession, ...utils };
}

/** Welcome → Get started → Where it lives (this computer, the default) → Continue. */
function getStarted() {
  fireEvent.click(screen.getByTestId("onboarding-get-started"));
  fireEvent.click(screen.getByTestId("onboarding-continue"));
}

/** After the AI is set: keep the picked teammates, then finish on the apps step. */
async function finishSetupSteps() {
  await screen.findByTestId("onboarding-step-teammates");
  fireEvent.click(screen.getByTestId("onboarding-continue"));
  await screen.findByTestId("onboarding-step-apps");
  fireEvent.click(screen.getByTestId("onboarding-continue"));
  await waitFor(() => expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1"));
}

/** Get started → this computer → "Use an AI plan you already pay for", once the Claude check has settled. */
async function openThink(fetchImpl: typeof fetch) {
  const rendered = await renderOnboarding(fetchImpl);
  getStarted();
  await screen.findByTestId("onboarding-step-ai");
  await waitFor(() => expect(screen.queryByTestId("onboarding-probing")).toBeNull());
  return rendered;
}

const CLAUDE_READY: ClaudeCliStatus = {
  state: "ready",
  binaryPath: "/usr/local/bin/claude",
  version: "2.1.322",
  loggedIn: true,
  authMethod: "claude.ai",
  subscription: "Claude Max",
  email: "user@example.com",
};

const SIGNED_OUT: AccountAuthState = {
  configured: true,
  defaultConfig: {
    issuer: "https://auth.example.com",
    clientId: "cli-1",
    directoryUrl: "https://relay.example.com",
    relayDomain: "relay.example.com",
  },
  phase: "signed_out",
  activeAccount: null,
  accounts: [],
  signIn: null,
  machines: null,
  fetchingMachines: false,
  error: null,
};

describe("OnboardingFlow · Step 1 Welcome", () => {
  it("starts nothing on mount: one Get started button, one quiet Sign in link, the village and the look toggle", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onMintLocalPairCode, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    expect(screen.getByRole("heading", { name: /Good (morning|evening)\. Let’s get you settled in\./ })).toBeInTheDocument();
    const welcome = screen.getByTestId("onboarding-step-welcome");
    expect(welcome).toHaveTextContent("OpenSecond lives on your computer. Your chats, memory, and keys stay right here with you.");
    expect(welcome).toHaveTextContent("by Calico");
    expect(welcome.querySelectorAll("button")).toHaveLength(2);
    expect(screen.getByTestId("onboarding-get-started")).toHaveTextContent("Get started");
    expect(welcome).toHaveTextContent("Takes about 2 minutes");
    expect(welcome).toHaveTextContent("Already on another computer? Sign in");
    expect(screen.getByTestId("onboarding-welcome-scene")).toBeInTheDocument();
    expect(screen.getByRole("radiogroup", { name: "Look" })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-stages")).toHaveAttribute("aria-label", "Step 1 of 5");
    expect(screen.queryByTestId("onboarding-back")).toBeNull();

    // Give any mount effects (platform info, account status, a stray auto-start) every chance to run.
    await new Promise((r) => setTimeout(r, 30));
    expect(onStartHut).not.toHaveBeenCalled();
    expect(onMintLocalPairCode).not.toHaveBeenCalled();
    expect(onSaveSession).not.toHaveBeenCalled();
    expect(store.getState().connectionMode).not.toBe("live");
    expect(document.body.textContent ?? "").not.toMatch(/\b(home|hut|ember|emberhut)\b/i);
    store.getState().dispose();
  });

  it("Morning and Evening switch the whole app's look", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl, { connected: false });
    fireEvent.click(screen.getByRole("radio", { name: "Evening" }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "Evening" })).toHaveAttribute("aria-checked", "true"));
    expect(screen.getByRole("heading", { name: /Good evening\./ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: "Morning" }));
    await waitFor(() => expect(screen.getByRole("heading", { name: /Good morning\./ })).toBeInTheDocument());
    store.getState().dispose();
  });

  it("asks where OpenSecond lives before starting anything, this computer first", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut } = await renderOnboarding(fetchImpl, { connected: false });

    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    const home = await screen.findByTestId("onboarding-step-home");
    expect(home).toHaveTextContent("Where should OpenSecond live?");
    expect(screen.getByTestId("onboarding-home-local")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("onboarding-home-local")).toHaveTextContent("Recommended");
    expect(home).toHaveTextContent("You can move between them anytime — your memory comes with you.");
    expect(screen.getByTestId("onboarding-stages")).toHaveAttribute("aria-label", "Step 2 of 5");
    expect(onStartHut).not.toHaveBeenCalled();

    // Cloud goes to signing in, and starts nothing on this computer.
    fireEvent.click(screen.getByTestId("onboarding-home-cloud"));
    expect(screen.getByTestId("onboarding-home-cloud")).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    expect(await screen.findByTestId("onboarding-back")).toBeInTheDocument();
    expect(onStartHut).not.toHaveBeenCalled();
    store.getState().dispose();
  });

  it("Get started starts and pairs the local server once, then asks which AI the person already uses", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onMintLocalPairCode, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    getStarted();
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByTestId("onboarding-local-status")).toBeNull());
    expect(onStartHut).toHaveBeenCalledTimes(1);
    expect(onMintLocalPairCode).toHaveBeenCalledTimes(1);
    expect(onSaveSession).toHaveBeenCalledWith(expect.objectContaining({ serverUrl: "http://127.0.0.1:18990", accessToken: "tok-auto" }));
    expect(store.getState().connectionMode).toBe("live");
    expect(screen.getByTestId("onboarding-stages")).toHaveAttribute("aria-label", "Step 3 of 5");

    // Back returns to Where it lives, then the welcome; going forward again does not start a second server.
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-home")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-welcome")).toBeInTheDocument();
    getStarted();
    await screen.findByTestId("onboarding-step-ai");
    expect(onStartHut).toHaveBeenCalledTimes(1);
    store.getState().dispose();
  });

  it("shows a retry when this computer's server cannot start", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    let attempt = 0;
    const { store, onStartHut } = await renderOnboarding(fetchImpl, {
      connected: false,
      onStartHut: () => {
        attempt += 1;
        return Promise.resolve(attempt === 1 ? { ...NOOP_HUT, running: false, url: null, error: "Port 18990 is busy" } : NOOP_HUT);
      },
    });
    getStarted();
    expect(await screen.findByTestId("onboarding-local-error")).toHaveTextContent("Port 18990 is busy");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(store.getState().connectionMode).toBe("live"));
    expect(screen.queryByTestId("onboarding-local-error")).toBeNull();
    expect(onStartHut).toHaveBeenCalledTimes(2);
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Connect to an OpenSecond server on another computer", () => {
  it("offers two ways in, and pairs with a code without starting a local server", async () => {
    const origins: string[] = [];
    const fetchImpl = makeFetchForStatus({ onPair: (origin) => origins.push(origin) });
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    expect(screen.getByRole("heading", { name: "Connect to your OpenSecond server" })).toBeInTheDocument();
    expect(screen.getByText("Two ways in")).toBeInTheDocument();
    expect(screen.getByText("Sealed end to end between your devices")).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-pair-connect")).toBeDisabled();
    expect(document.body.textContent ?? "").not.toMatch(/\b(home|hut|ember|emberhut)\b/i);
    fireEvent.change(screen.getByLabelText("Server address"), { target: { value: "https://home.example.test/" } });
    fireEvent.change(screen.getByLabelText("Pairing code"), { target: { value: "PAIR-5150" } });
    fireEvent.click(screen.getByTestId("onboarding-pair-connect"));

    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(origins).toContain("https://home.example.test");
    expect(onSaveSession).toHaveBeenCalledWith(
      expect.objectContaining({ serverUrl: "https://home.example.test", accessToken: "tok-auto" }),
    );
    expect(onStartHut).not.toHaveBeenCalled();
    // Reconnecting is not a fresh workspace: no First Chat welcome.
    expect(window.localStorage.getItem("opensecond.firstChat")).toBeNull();
    store.getState().dispose();
  });

  it("Sign in shows every way to sign in, and Back returns to the two ways in, then the welcome", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl, { connected: false });
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    fireEvent.click(screen.getByTestId("onboarding-sign-in"));
    expect(screen.getByRole("heading", { name: /Sign in to find/ })).toBeInTheDocument();
    expect(
      ["apple", "google", "github", "email", "device"].map((id) => screen.getByTestId(`cloud-signin-${id}`).textContent?.trim()),
    ).toEqual(["Continue with Apple", "Continue with Google", "Continue with GitHub", "Continue with email", "Sign in with a code"]);
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-connect")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-welcome")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("in the preview, signing in lists the account's servers with their workers", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl, { connected: false });
    act(() => {
      store.getState().setHutStatus({ ...NOOP_HUT, available: false, running: false, url: null });
      store.setState({ connectionMode: "preview" });
    });
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    fireEvent.click(screen.getByTestId("onboarding-sign-in"));
    fireEvent.click(screen.getByTestId("cloud-signin-google"));
    expect(screen.getByRole("heading", { name: "Pick your server" })).toBeInTheDocument();
    const studio = screen.getByTestId("onboarding-server-studio");
    expect(within(studio).getByText("Online")).toBeInTheDocument();
    expect(within(studio).getByText("Office iMac")).toBeInTheDocument();
    expect(within(screen.getByTestId("onboarding-server-office")).getByText("None yet")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-switch-account"));
    expect(screen.getByTestId("onboarding-step-sign-in")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("when signed in with zero servers linked, shows the two-card choice screen and wires Set up here and Wait for it", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const setKeepLit = vi.fn(() => Promise.resolve(NOOP_HUT));
    let listeners: Array<(next: AccountAuthState) => void> = [];
    const signedInEmpty: AccountAuthState = {
      ...SIGNED_OUT,
      phase: "signed_in",
      activeAccount: {
        key: "https://auth.example.com::acct-1",
        accountId: "acct-1",
        email: "user@example.com",
        issuer: "https://auth.example.com",
        clientId: "cli-1",
        directoryUrl: "https://relay.example.com",
        relayDomain: "relay.example.com",
        expiresAt: 9999999999,
      },
      machines: [],
    };
    const listMachines = vi.fn(() => Promise.resolve([]));
    const bridge = getDesktopBridge();
    window.opensecond = {
      ...bridge,
      hut: { ...bridge.hut, setKeepLit },
      account: {
        ...bridge.account,
        getStatus: () => Promise.resolve(signedInEmpty),
        listMachines,
        onChange: (cb) => {
          listeners.push(cb);
          return () => {
            listeners = listeners.filter((l) => l !== cb);
          };
        },
      },
    };

    const { store, onStartHut } = await renderOnboarding(fetchImpl, { connected: false });
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    fireEvent.click(screen.getByTestId("onboarding-sign-in"));

    expect(await screen.findByRole("heading", { name: "Where should OpenSecond live?" })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-live-here")).toHaveTextContent("On this computer");
    expect(screen.getByTestId("onboarding-live-elsewhere")).toHaveTextContent("It's already on another computer");
    expect(document.body.textContent ?? "").not.toMatch(/\b(home|hut|ember|emberhut)\b/i);

    // Wait for it triggers discovery and switches to Pick your server when a server appears.
    fireEvent.click(screen.getByTestId("onboarding-wait-for-server"));
    expect(await screen.findByTestId("onboarding-waiting-status")).toHaveTextContent("Waiting for your server…");
    expect(listMachines).toHaveBeenCalledTimes(1);

    act(() => {
      const updated: AccountAuthState = {
        ...signedInEmpty,
        machines: [
          {
            id: "studio-1",
            publicKey: "pk",
            name: "Studio Mini",
            relayUrl: "wss://relay.example.com/v1/sealed/studio-1",
            connected: true,
            lastSeen: Date.now(),
            linkedAt: Date.now(),
            role: "home",
          },
        ],
      };
      for (const l of listeners) l(updated);
    });
    expect(await screen.findByRole("heading", { name: "Pick your server" })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-server-studio-1")).toHaveTextContent("Studio Mini");

    // Flip back to zero servers, toggle checkboxes, and click Set up here.
    act(() => {
      for (const l of listeners) l(signedInEmpty);
    });
    expect(await screen.findByRole("heading", { name: "Where should OpenSecond live?" })).toBeInTheDocument();
    const keepClosed = screen.getByTestId("onboarding-keep-when-closed");
    const keepLogin = screen.getByTestId("onboarding-keep-at-login");
    expect(keepClosed).toHaveAttribute("aria-checked", "false");
    expect(keepLogin).toHaveAttribute("aria-checked", "false");
    fireEvent.click(keepClosed);
    expect(keepClosed).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByTestId("onboarding-setup-here"));

    await waitFor(() => expect(setKeepLit).toHaveBeenCalledWith({ whenClosed: true, atLogin: false }));
    await waitFor(() => expect(onStartHut).toHaveBeenCalledTimes(1));
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Step 2 Think", () => {
  it("shows Claude, ChatGPT and Gemini, and the three quiet ways to something else", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);
    const step = screen.getByTestId("onboarding-step-ai");
    expect(screen.getByRole("heading", { name: "Use an AI plan you already pay for." })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-plan-claude")).toHaveTextContent("ClaudePro or Max");
    expect(screen.getByTestId("onboarding-plan-claude")).toHaveAttribute("data-state", "idle");
    expect(screen.getByTestId("onboarding-plan-chatgpt")).toHaveTextContent("ChatGPTPlus, Pro or Team");
    expect(screen.getByTestId("onboarding-plan-antigravity")).toHaveTextContent("GeminiGoogle AI Pro or Ultra");
    expect(step).toHaveTextContent(
      "Something else?Start free with OpenSecond Lite·Run it on this computer with Ollama·Use another AI or an API key",
    );
    expect(
      screen.getByText("Your sign-in stays on this computer. You can add more or switch any time in Connections."),
    ).toBeInTheDocument();
    store.getState().dispose();
  });

  it("outlines Claude when it is found and signed in; one click saves it and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const fetchImpl = makeFetchForStatus({ claudeStatus: () => CLAUDE_READY, onSaveProvider: (body) => savedPayloads.push(body) });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);

    const card = await screen.findByTestId("onboarding-plan-claude");
    await waitFor(() => expect(card).toHaveAttribute("data-state", "detected"));
    expect(card).toHaveTextContent("Found, signed in");
    expect(card).toHaveTextContent("Claude Max");
    expect(screen.getByTestId("onboarding-detected-title")).toHaveTextContent(
      "Signed in on this computer as user@example.com. One click adds it, no browser needed.",
    );

    fireEvent.click(screen.getByTestId("onboarding-use-claude-code"));
    await finishSetupSteps();
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(savedPayloads).toEqual([{ provider: "claude" }]);
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    expect(window.localStorage.getItem("opensecond.firstChat.brain")).toBe("Claude Code");
    store.getState().dispose();
  });

  it("ChatGPT runs guided Codex CLI sign-in with device code, then seeds First Chat on ready", async () => {
    let setupPolls = 0;
    const setupBodies: unknown[] = [];
    let seeded = 0;
    const baseFetch = makeFetchForStatus({});
    const fetchImpl = vi.fn<typeof fetch>(async (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.pathname === "/api/runners") {
        return new Response(JSON.stringify({ runners: [{ name: "laptop", place: "This Mac", connected: true }] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.pathname === "/api/runners/laptop/setup-engine" && method === "POST") {
        setupBodies.push(JSON.parse(typeof init?.body === "string" ? init.body : "{}"));
        return new Response(
          JSON.stringify({
            jobId: "job-codex",
            machine: "laptop",
            deviceLabel: "This Mac",
            engine: "codex",
            state: "sign_in",
            steps: [{ id: "login", title: "Sign in to Codex", state: "doing" }],
            signInUrl: "https://auth.openai.com/device",
            signInCode: "WXYZ-1234",
            startedAt: "2026-12-20T10:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.pathname === "/api/runners/laptop/setup-engine/job-codex") {
        setupPolls += 1;
        return new Response(
          JSON.stringify({
            jobId: "job-codex",
            machine: "laptop",
            deviceLabel: "This Mac",
            engine: "codex",
            state: setupPolls >= 1 ? "ready" : "sign_in",
            steps: [{ id: "login", title: "Signed in to Codex", state: "done" }],
            startedAt: "2026-12-20T10:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.pathname === "/api/onboarding/seed" && method === "POST") {
        seeded += 1;
        return new Response(
          JSON.stringify({
            seeded: false,
            state: {
              stage: "new",
              doneCount: 1,
              totalCount: 9,
              requiredDoneCount: 1,
              requiredTotalCount: 7,
              dismissed: false,
              completed: false,
              steps: [],
            },
          }),
          {
            status: 200,
            headers: { "Content-Type": "application/json" },
          },
        );
      }
      return baseFetch(input, init);
    });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-chatgpt"));
    expect(await screen.findByTestId("onboarding-codex-panel")).toBeInTheDocument();
    const startBtn = await screen.findByTestId("engine-signin-start");
    fireEvent.click(startBtn);
    expect(await screen.findByTestId("engine-signin-code")).toHaveTextContent("WXYZ-1234");
    expect(setupBodies).toEqual([{ engine: "codex" }]);
    // Signed in: setup carries on to the first teammates.
    expect(await screen.findByTestId("onboarding-step-teammates", undefined, { timeout: 3000 })).toBeInTheDocument();
    await finishSetupSteps();
    await waitFor(() => expect(seeded).toBeGreaterThanOrEqual(1), { timeout: 3000 });
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    store.getState().dispose();
  });

  it("Antigravity opens guided sign-in and shows no-runner fallback with API key option", async () => {
    const baseFetch = makeFetchForStatus({});
    const fetchImpl = vi.fn<typeof fetch>(async (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
      if (url.pathname === "/api/runners") {
        return new Response(JSON.stringify({ runners: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return baseFetch(input, init);
    });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-antigravity"));
    expect(await screen.findByTestId("onboarding-antigravity-panel")).toBeInTheDocument();
    expect(await screen.findByTestId("engine-signin-no-runner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Use an API key instead" }));
    expect(await screen.findByTestId("onboarding-step-other")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("Lite signs in on its own page when an account provider is configured", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const bridge = getDesktopBridge();
    window.opensecond = { ...bridge, account: { ...bridge.account, getStatus: () => Promise.resolve(SIGNED_OUT) } };
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-lite"));
    expect(screen.getByRole("heading", { name: "Start free with OpenSecond Lite" })).toBeInTheDocument();
    const box = await screen.findByTestId("lite-signin-box");
    expect(box).toHaveTextContent("unlock the free starter AI");
    expect(await screen.findByTestId("cloud-signin-apple")).toBeInTheDocument();
    expect(screen.queryByTestId("onboarding-start-lite-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("onboarding-back-line"));
    expect(screen.getByTestId("onboarding-step-ai")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("Lite shows the allowance + nudge when signed in, saves the starter AI and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const baseFetch = makeFetchForStatus({ onSaveProvider: (body) => savedPayloads.push(body) });
    const combinedFetch = vi.fn<typeof fetch>(async (input, init) => {
      const urlStr = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const url = new URL(urlStr);
      if (url.origin === "https://lite.example.test" && url.pathname === "/v1/quota") {
        return new Response(JSON.stringify({ used: 45, limit: 50, remaining: 5, tier: "Starter" }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return baseFetch(input, init);
    });
    vi.stubGlobal("fetch", combinedFetch);

    const signedIn: AccountAuthState = {
      ...SIGNED_OUT,
      phase: "signed_in",
      activeAccount: {
        key: "https://auth.example.com::acct-1",
        accountId: "acct-1",
        email: "user@example.com",
        issuer: "https://auth.example.com",
        clientId: "cli-1",
        directoryUrl: "https://relay.example.com",
        relayDomain: "relay.example.com",
        expiresAt: 9999999999,
      },
    };
    const bridge = getDesktopBridge();
    window.opensecond = {
      ...bridge,
      platform: {
        getInfo: async () => ({ ...(await bridge.platform.getInfo()), liteUrl: "https://lite.example.test/v1/chat/completions" }),
      },
      account: {
        ...bridge.account,
        getStatus: () => Promise.resolve(signedIn),
        getAccessToken: () => Promise.resolve("clerk-jwt-abc"),
      },
    };

    const { store } = await openThink(combinedFetch);
    fireEvent.click(screen.getByTestId("onboarding-choice-lite"));
    const quotaCard = await screen.findByTestId("lite-quota-card");
    expect(quotaCard).toHaveTextContent("5 of 50 free OpenSecond Lite messages remaining");
    expect(quotaCard).toHaveTextContent("Starter");
    expect(await screen.findByTestId("lite-upgrade-nudge")).toHaveTextContent("Claude, OpenAI, Gemini, or Ollama");

    fireEvent.click(screen.getByTestId("onboarding-start-lite-btn"));
    await waitFor(() => {
      expect(savedPayloads).toEqual([
        { provider: "openai-compatible", baseUrl: "https://lite.example.test/v1", model: "ember-lite", apiKey: "clerk-jwt-abc" },
      ]);
    });
    await finishSetupSteps();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Claude sign-in", () => {
  it("guides sign-in on its own page, saves advanced options and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const seenQueries: Array<URLSearchParams> = [];
    let probes = 0;
    const fetchImpl = makeFetchForStatus({
      // The first probe finds nothing; the sign-in page's own probes then find Claude ready.
      claudeStatus: () => (++probes === 1 ? { state: "not_installed", loggedIn: false } : CLAUDE_READY),
      onGetClaudeQuery: (params) => seenQueries.push(params),
      onSaveProvider: (body) => savedPayloads.push(body),
    });
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-claude"));
    expect(screen.getByRole("heading", { name: "Use your Claude plan" })).toBeInTheDocument();

    const readyBox = await screen.findByTestId("claude-status-ready");
    expect(readyBox).toHaveTextContent("user@example.com");
    expect(readyBox).toHaveTextContent("Claude Max");

    fireEvent.click(screen.getByTestId("claude-advanced-toggle"));
    fireEvent.change(screen.getByLabelText("Custom claude binary path"), { target: { value: "/opt/bin/claude" } });
    fireEvent.change(screen.getByLabelText("CLAUDE_CONFIG_DIR"), { target: { value: "/opt/claude-alt" } });
    fireEvent.click(screen.getByRole("button", { name: /Apply & re-check/i }));
    await waitFor(() => expect(seenQueries.some((q) => q.get("binaryPath") === "/opt/bin/claude")).toBe(true));
    expect(seenQueries.at(-1)?.get("configDir")).toBe("/opt/claude-alt");

    fireEvent.click(screen.getByRole("button", { name: /^Continue with Claude$/ }));
    await finishSetupSteps();
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(savedPayloads).toEqual([{ provider: "claude", binaryPath: "/opt/bin/claude", configDir: "/opt/claude-alt" }]);
    store.getState().dispose();
  });

  it("renders installed_not_logged_in with a Sign in helper and refreshes on window focus", async () => {
    let loggedInNow = false;
    const signInMock = vi
      .fn()
      .mockResolvedValue({ launched: true, command: "claude auth login", method: "terminal", detail: "Opened Terminal." });
    window.opensecond = {
      ...getDesktopBridge(),
      claude: { getStatus: vi.fn().mockResolvedValue(null), signIn: signInMock, install: vi.fn() },
    };
    const fetchImpl = makeFetchForStatus({
      claudeStatus: () =>
        loggedInNow
          ? { state: "ready", binaryPath: "/usr/local/bin/claude", version: "2.1.0", loggedIn: true, subscription: "Claude Pro" }
          : { state: "installed_not_logged_in", binaryPath: "/usr/local/bin/claude", version: "2.1.0", loggedIn: false },
    });

    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-claude"));
    const pendingBox = await screen.findByTestId("claude-status-not-logged-in");
    expect(pendingBox).toHaveTextContent("/usr/local/bin/claude");
    expect(pendingBox).toHaveTextContent("claude auth login");

    fireEvent.click(screen.getByRole("button", { name: /Sign in with Claude/i }));
    await waitFor(() => expect(signInMock).toHaveBeenCalledTimes(1));

    loggedInNow = true;
    fireEvent(window, new Event("focus"));
    await waitFor(() => expect(screen.getByTestId("claude-status-ready")).toBeInTheDocument());
    store.getState().dispose();
  });

  it("not_installed Claude can install, or fall back to a Claude API key", async () => {
    const installMock = vi
      .fn()
      .mockResolvedValue({ launched: true, command: "curl -fsSL https://claude.ai/install.sh | bash", method: "terminal" });
    const openExternalMock = vi.fn().mockResolvedValue(true);
    const bridge = getDesktopBridge();
    window.opensecond = {
      ...bridge,
      shell: { ...bridge.shell, openExternal: openExternalMock },
      claude: { getStatus: vi.fn().mockResolvedValue(null), signIn: vi.fn(), install: installMock },
    };
    let currentState: "not_installed" | "error" = "not_installed";
    const fetchImpl = makeFetchForStatus({
      claudeStatus: () =>
        currentState === "not_installed"
          ? { state: "not_installed", loggedIn: false }
          : { state: "error", binaryPath: "/opt/bin/claude", loggedIn: false, detail: "Timed out checking status" },
    });

    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-claude"));
    const missingBox = await screen.findByTestId("claude-status-not-installed");
    expect(missingBox).toHaveTextContent("https://claude.ai/install");
    const officialLink = screen.getByTestId("claude-official-install-link");
    expect(officialLink).toHaveAttribute("href", CLAUDE_INSTALL_DOCS_URL);
    fireEvent.click(officialLink);
    await waitFor(() => expect(openExternalMock).toHaveBeenCalledWith(CLAUDE_INSTALL_DOCS_URL));
    fireEvent.click(screen.getByRole("button", { name: /Install Claude Code/i }));
    await waitFor(() => expect(installMock).toHaveBeenCalledTimes(1));

    currentState = "error";
    fireEvent.click(screen.getByTestId("claude-recheck-btn"));
    expect(await screen.findByTestId("claude-status-error")).toHaveTextContent("Timed out checking status");

    fireEvent.click(screen.getByRole("button", { name: /Use an API key instead/i }));
    expect(screen.getByTestId("onboarding-step-other")).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-ai-anthropic")).toContainElement(screen.getByTestId("onboarding-byo-panel"));
    expect(screen.getByLabelText("API key")).toBeInTheDocument();
    expect(screen.queryByLabelText(/Base URL/i)).not.toBeInTheDocument();
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Use another AI", () => {
  it("lists every onboarding provider by plan and by key, and search narrows it", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-other"));
    const page = screen.getByTestId("onboarding-step-other");
    expect(screen.getByRole("heading", { name: "Use another AI" })).toBeInTheDocument();
    expect(page).toHaveTextContent("With a plan you pay for");
    expect(page).toHaveTextContent("With an API key, pay as you go");
    for (const provider of ONBOARDING_API_PROVIDERS) expect(screen.getByTestId(`onboarding-ai-${provider.id}`)).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-ai-gemini-plan")).toHaveTextContent("Google AI Pro or Ultra · sign in with Google");
    expect(screen.getByTestId("onboarding-ai-cursor")).toHaveTextContent("Uses your Cursor plan for code");
    expect(screen.getByText("Same list as Connections › AI assistants & agents")).toBeInTheDocument();

    fireEvent.change(screen.getByTestId("onboarding-ai-search"), { target: { value: "mistral" } });
    expect(screen.getByTestId("onboarding-ai-mistral")).toBeInTheDocument();
    expect(screen.queryByTestId("onboarding-ai-openrouter")).toBeNull();
    expect(page).toHaveTextContent("No match.");

    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-ai")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("Ollama opens with no key and a local address; Mistral saves its key and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const fetchImpl = makeFetchForStatus({ onSaveProvider: (body) => savedPayloads.push(body) });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);

    fireEvent.click(screen.getByTestId("onboarding-choice-ollama"));
    expect(screen.getByTestId("onboarding-ai-ollama")).toContainElement(screen.getByTestId("onboarding-byo-panel"));
    expect(screen.queryByLabelText(/API key/i)).not.toBeInTheDocument();
    expect(screen.getByLabelText(/Base URL/i)).toHaveValue("http://localhost:11434");

    const mistral = screen.getByTestId("onboarding-ai-mistral");
    fireEvent.click(within(mistral).getByRole("button", { name: "Add key" }));
    expect(mistral).toContainElement(screen.getByTestId("onboarding-byo-panel"));
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: "mis-test-key" } });
    fireEvent.click(screen.getByRole("button", { name: /Save & start chatting/i }));
    await waitFor(() => {
      expect(savedPayloads).toEqual([
        { provider: "openai-compatible", apiKey: "mis-test-key", baseUrl: "https://api.mistral.ai/v1", model: "mistral-medium-latest" },
      ]);
    });
    await finishSetupSteps();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    store.getState().dispose();
  });

  it("Gemini and Cursor plans finish their sign-in in Connections", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openThink(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-choice-other"));
    fireEvent.click(within(screen.getByTestId("onboarding-ai-cursor")).getByRole("button", { name: "Connect" }));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "settings", pane: "account" }));
    store.getState().dispose();
  });
});

describe("SettingsCredentialsPane", () => {
  it("aligns SettingsCredentialsPane with Claude Subscription default and provider-appropriate fields", async () => {
    const fetchImpl = makeFetchForStatus({
      claudeStatus: () => ({
        state: "ready",
        binaryPath: "/usr/local/bin/claude",
        version: "2.1.322",
        loggedIn: true,
        subscription: "Claude Max",
      }),
      getProvider: () => ({
        provider: "claude",
        keySet: false,
        binaryPath: "/usr/local/bin/claude",
        configDir: "/opt/claude-work",
        usable: true,
        inUse: true,
      }),
    });

    const store = createWorkspaceStore({ fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsCredentialsPane />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const statusReady = await screen.findByTestId("claude-status-ready");
    expect(statusReady).toHaveTextContent("Claude Max");
    expect(screen.queryByLabelText(/API Key/i)).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/Base URL/i)).not.toBeInTheDocument();

    selectProviderOption("Anthropic (Claude API)");
    expect(screen.getByLabelText("API Key")).toBeInTheDocument();
    expect(screen.queryByLabelText(/Base URL/i)).not.toBeInTheDocument();

    selectProviderOption("OpenAI API");
    expect(screen.getByLabelText("API Key")).toBeInTheDocument();
    expect(screen.getByLabelText(/Base URL/i)).toBeInTheDocument();
    store.getState().dispose();
  });
});

/** Records the writes the last two steps make: teammate imports, the morning brief, and what stays local. */
function recordingFetch(opts: { importStatus?: number; privacy?: Record<string, unknown> } = {}) {
  const base = makeFetchForStatus({ claudeStatus: () => CLAUDE_READY });
  const imports: string[] = [];
  const briefings: Record<string, unknown>[] = [];
  const privacyPuts: Record<string, unknown>[] = [];
  const fetchImpl = vi.fn<typeof fetch>(async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
    const method = (init?.method ?? "GET").toUpperCase();
    const body = typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};
    const json = (value: unknown, status = 200) =>
      new Response(JSON.stringify(value), { status, headers: { "Content-Type": "application/json" } });
    if (url.pathname === "/api/teammates/import" && method === "POST") {
      imports.push(String(body.slug));
      return opts.importStatus && opts.importStatus !== 200
        ? json({ error: "Not here yet" }, opts.importStatus)
        : json({ teammate: { name: String(body.slug) } });
    }
    if (url.pathname === "/api/plugins/briefings/config" && method === "POST") {
      briefings.push(body);
      return json({ meetingPrepEnabled: true, nightlyReviewEnabled: false, reportDigestEnabled: true, contextTokenBudget: 4000 });
    }
    if (url.pathname === "/api/privacy/intake") {
      if (method === "PUT") {
        privacyPuts.push(body);
        return json({ ...opts.privacy, ...body });
      }
      return json(opts.privacy ?? {});
    }
    return base(input, init);
  });
  return { fetchImpl, imports, briefings, privacyPuts };
}

/** Get started → this computer → Claude found → the first teammates. */
async function openTeammates(fetchImpl: typeof fetch) {
  const rendered = await openThink(fetchImpl);
  await waitFor(() => expect(screen.getByTestId("onboarding-plan-claude")).toHaveAttribute("data-state", "detected"));
  fireEvent.click(screen.getByTestId("onboarding-use-claude-code"));
  await screen.findByTestId("onboarding-step-teammates");
  return rendered;
}

describe("OnboardingFlow · First teammates and apps", () => {
  it("offers four teammates with three picked, and brings in the picked ones", async () => {
    const { fetchImpl, imports, briefings } = recordingFetch();
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openTeammates(fetchImpl);

    expect(screen.getByRole("heading", { name: "Who should take things off your plate first?" })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-stages")).toHaveAttribute("aria-label", "Step 4 of 5");
    expect(screen.getByTestId("onboarding-teammate-brief")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("onboarding-teammate-renewals")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("onboarding-teammate-releases")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("onboarding-teammate-scout")).toHaveAttribute("aria-checked", "false");
    expect(screen.getByTestId("onboarding-step-teammates")).toHaveTextContent("We picked three to start.");
    expect(screen.getByText("They always ask before anything important.")).toBeInTheDocument();

    // Swap Coding for Research.
    fireEvent.click(screen.getByTestId("onboarding-teammate-releases"));
    fireEvent.click(screen.getByTestId("onboarding-teammate-scout"));
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    await screen.findByTestId("onboarding-step-apps");
    expect(imports.sort()).toEqual(["auto-renewal-watcher", "competitor-pricing-radar"]);
    expect(briefings).toEqual([{ reportDigestEnabled: true, meetingPrepEnabled: true }]);
    store.getState().dispose();
  });

  it("carries on quietly when the server has no ready-made teammates yet", async () => {
    const { fetchImpl, imports } = recordingFetch({ importStatus: 404 });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openTeammates(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    expect(await screen.findByTestId("onboarding-step-apps")).toBeInTheDocument();
    expect(imports).toHaveLength(2);
    expect(screen.queryByText(/Couldn't add/)).toBeNull();
    store.getState().dispose();
  });

  it("keeps personal messages on this computer by default and saves only that list", async () => {
    const { fetchImpl, privacyPuts } = recordingFetch({ privacy: { localOnlyRooms: [7] } });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openTeammates(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    const apps = await screen.findByTestId("onboarding-step-apps");

    expect(screen.getByRole("heading", { name: "Let them see only what you pick." })).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-stages")).toHaveAttribute("aria-label", "Step 5 of 5");
    for (const name of ["Gmail", "Google Calendar", "Slack", "GitHub"]) expect(apps).toHaveTextContent(name);
    const personal = screen.getByTestId("onboarding-app-personal");
    expect(personal).toHaveTextContent("Personal messages");
    expect(personal).toHaveTextContent("Local only · stays on your computer");
    expect(screen.getByRole("switch", { name: "Keep personal messages on this computer" })).toHaveAttribute("aria-checked", "true");

    fireEvent.click(screen.getByTestId("onboarding-continue"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(privacyPuts).toEqual([{ localOnlySources: ["imessage", "whatsapp"] }]);
    expect(window.localStorage.getItem("opensecond.firstChat.brain")).toBe("Claude Code");
    store.getState().dispose();
  });

  it("lets personal messages use cloud AI when the person turns Local only off", async () => {
    const { fetchImpl, privacyPuts } = recordingFetch({ privacy: { localOnlySources: ["whatsapp", "slack"] } });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openTeammates(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    await screen.findByTestId("onboarding-step-apps");
    const toggle = screen.getByRole("switch", { name: "Keep personal messages on this computer" });
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(screen.getByTestId("onboarding-app-personal")).toHaveTextContent("Your teammates may use them with any AI you've connected.");
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    await waitFor(() => expect(privacyPuts).toEqual([{ localOnlySources: ["slack"] }]));
    store.getState().dispose();
  });
});
