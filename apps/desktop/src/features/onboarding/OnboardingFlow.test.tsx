import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ClaudeCliStatus } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { CLAUDE_INSTALL_DOCS_URL } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import { OnboardingFlow } from "@/features/onboarding/OnboardingFlow.tsx";
import { ONBOARDING_API_PROVIDERS } from "@/features/onboarding/providerCatalog.ts";
import { SettingsCredentialsPane } from "@/features/settings/SettingsCredentialsAndAgentsPanes.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, HutStatusSnapshot } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

function selectProviderOption(label: string) {
  fireEvent.click(screen.getByLabelText("Provider"));
  fireEvent.click(screen.getByRole("option", { name: label }));
}

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  delete window.opensecond;
  vi.unstubAllGlobals();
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

/** Step 1 → "Get started" → the plain-intent cards (nothing detected), then picks `tab`. */
async function openIntentCards(fetchImpl: typeof fetch, tab: "lite" | "subscription" | "api_key" = "lite") {
  const rendered = await renderOnboarding(fetchImpl);
  fireEvent.click(screen.getByTestId("onboarding-get-started"));
  await screen.findByTestId("onboarding-step-ai");
  await waitFor(() => expect(screen.queryByTestId("onboarding-probing")).toBeNull());
  if (tab === "subscription") fireEvent.click(screen.getByTestId("onboarding-choice-subscription"));
  if (tab === "api_key") fireEvent.click(screen.getByTestId("onboarding-choice-api-key"));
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

describe("OnboardingFlow · Step 1 zero-card welcome", () => {
  it("starts nothing on mount: one Get started button, one quiet Connect link, the privacy line and the step bars", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onMintLocalPairCode, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    expect(screen.getByRole("heading", { name: "Welcome to OpenSecond" })).toBeInTheDocument();
    expect(screen.getByText("Private AI that lives on your computer.")).toBeInTheDocument();
    // No choice cards: one primary button and one quiet link.
    const welcome = screen.getByTestId("onboarding-step-welcome");
    expect(welcome.querySelectorAll("button")).toHaveLength(2);
    expect(screen.getByTestId("onboarding-get-started")).toHaveTextContent("Get started");
    // Quiet Monochrome: inside onboarding the primary action, selection and focus take the theme's ink, not indigo.
    expect(screen.getByTestId("onboarding-flow")).toHaveClass("ob-mono");
    expect(screen.getByTestId("onboarding-get-started").className).toContain("bg-[var(--eh-cta)]");
    expect(screen.getByTestId("onboarding-welcome-orbit")).toContainElement(screen.getByTestId("eclipse-mark"));
    expect(welcome).toHaveTextContent("Already use OpenSecond on another computer? Connect");
    expect(screen.getByTestId("onboarding-connect-link")).toHaveTextContent(/^Connect$/);
    expect(screen.queryByText(/^or$/i)).toBeNull();
    expect(screen.getByText("Nothing leaves this computer until you choose")).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-step-bars")).toHaveAttribute("aria-label", "Step 1 of 3");
    // The official eclipse mark, not the old mascot.
    expect(screen.getByRole("img", { name: "OpenSecond" })).toContainElement(screen.getByTestId("eclipse-mark"));
    expect(screen.queryByTestId("ember-mark")).toBeNull();
    expect(screen.queryByTestId("onboarding-back")).toBeNull();

    // Give any mount effects (platform info, account status, a stray auto-start) every chance to run.
    await new Promise((r) => setTimeout(r, 30));
    expect(onStartHut).not.toHaveBeenCalled();
    expect(onMintLocalPairCode).not.toHaveBeenCalled();
    expect(onSaveSession).not.toHaveBeenCalled();
    expect(store.getState().connectionMode).not.toBe("live");
    expect(document.body.textContent ?? "").not.toMatch(/\b(home|hut|ember|emberhut|symploc)\b/i);
    store.getState().dispose();
  });

  it("Get started starts and pairs the local server once, then opens Smart Match", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onMintLocalPairCode, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("onboarding-local-status")).toHaveTextContent("Ready on this computer"));
    expect(onStartHut).toHaveBeenCalledTimes(1);
    expect(onMintLocalPairCode).toHaveBeenCalledTimes(1);
    expect(onSaveSession).toHaveBeenCalledWith(expect.objectContaining({ serverUrl: "http://127.0.0.1:18990", accessToken: "tok-auto" }));
    expect(store.getState().connectionMode).toBe("live");
    expect(screen.getByTestId("onboarding-step-bars")).toHaveAttribute("aria-label", "Step 2 of 3");
    expect(screen.getByTestId("onboarding-choice-lite")).toHaveAttribute("aria-checked", "true");

    // Back returns to the welcome; going forward again does not start a second server.
    fireEvent.click(screen.getByTestId("onboarding-back"));
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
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
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    expect(await screen.findByTestId("onboarding-local-error")).toHaveTextContent("Port 18990 is busy");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByTestId("onboarding-local-status")).toHaveTextContent("Ready on this computer"));
    expect(onStartHut).toHaveBeenCalledTimes(2);
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Connect to an OpenSecond server on another computer", () => {
  it("shows the connect diagram and account directory, and pairs with a code without starting a local server", async () => {
    const origins: string[] = [];
    const fetchImpl = makeFetchForStatus({ onPair: (origin) => origins.push(origin) });
    vi.stubGlobal("fetch", fetchImpl);
    const { store, onStartHut, onSaveSession } = await renderOnboarding(fetchImpl, { connected: false });

    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    const step = screen.getByTestId("onboarding-step-connect");
    expect(screen.getByRole("heading", { name: "Connect to your OpenSecond server" })).toBeInTheDocument();
    const visual = screen.getByTestId("onboarding-reconnect-visual");
    expect(visual).toHaveTextContent("This computer");
    expect(visual).toHaveTextContent("OpenSecond server");
    // A calm single column: the sealed-link diagram, one vertical stack of uniform sign-in buttons, no Provider toggle.
    expect(step).toContainElement(visual);
    expect(visual).toHaveAttribute("role", "img");
    const panel = screen.getByTestId("cloud-account-panel");
    expect(panel).toHaveAttribute("data-layout", "stack");
    expect(screen.getByTestId("cloud-signin-buttons").className).toContain("flex-col");
    expect(["apple", "google", "github", "email"].map((id) => screen.getByTestId(`cloud-signin-${id}`).textContent?.trim())).toEqual([
      "Continue with Apple",
      "Continue with Google",
      "Continue with GitHub",
      "Continue with Email",
    ]);
    expect(screen.getByTestId("cloud-signin-email").className).not.toContain("cta");
    expect(screen.queryByRole("button", { name: "Provider" })).toBeNull();
    // Pair with a code and device-code sign-in share one quiet link row.
    const links = screen.getByTestId("cloud-signin-links");
    expect(links).toContainElement(screen.getByTestId("onboarding-pair-toggle"));
    expect(links).toHaveTextContent("Pair with a code·Sign in with device code");

    expect(screen.queryByTestId("onboarding-pair-panel")).toBeNull();
    fireEvent.click(screen.getByTestId("onboarding-pair-toggle"));
    expect(screen.getByTestId("onboarding-pair-connect")).toBeDisabled();
    expect(screen.getByLabelText("Server address")).toHaveValue("");
    expect(document.body.textContent ?? "").not.toMatch(/\b(home|hut|ember|emberhut|symploc)\b/i);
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

  it("goes back to the welcome", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl, { connected: false });
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-welcome")).toBeInTheDocument();
    store.getState().dispose();
  });
});

describe("OnboardingFlow · Step 2 Smart Match", () => {
  it("leads with Claude Code when it is found and signed in; one click saves it and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const fetchImpl = makeFetchForStatus({ claudeStatus: () => CLAUDE_READY, onSaveProvider: (body) => savedPayloads.push(body) });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl);

    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    expect(await screen.findByTestId("onboarding-step-detected")).toBeInTheDocument();
    expect(screen.getByText("You're all set to go")).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-detected-title")).toHaveTextContent("Found Claude Code on this computer · Signed in");
    expect(screen.getByTestId("onboarding-step-detected")).toHaveTextContent("Uses your existing Claude Max plan");
    expect(screen.getByTestId("onboarding-detected-lite")).toHaveTextContent("Or start with free OpenSecond Lite");
    expect(screen.getByTestId("onboarding-detected-other")).toHaveTextContent("Other options");

    fireEvent.click(screen.getByTestId("onboarding-use-claude-code"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(savedPayloads).toEqual([{ provider: "claude" }]);
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    // The First Chat says which AI is connected; no toast lands on top of the composer.
    expect(window.localStorage.getItem("opensecond.firstChat.brain")).toBe("Claude Code");
    expect(screen.queryByText("Claude Code connected")).toBeNull();
    store.getState().dispose();
  });

  it("keeps the plain-intent cards one quiet link away from the detected card", async () => {
    const fetchImpl = makeFetchForStatus({ claudeStatus: () => CLAUDE_READY });
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await renderOnboarding(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    fireEvent.click(await screen.findByTestId("onboarding-detected-other"));
    expect(screen.getByTestId("onboarding-step-ai")).toBeInTheDocument();
    expect(screen.getAllByRole("radio")).toHaveLength(3);

    fireEvent.click(screen.getByTestId("onboarding-back"));
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    // Once the person has opened the options, a late probe never yanks them back to the detected card.
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();

    cleanup();
    const second = await renderOnboarding(fetchImpl);
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    fireEvent.click(await screen.findByTestId("onboarding-detected-lite"));
    expect(screen.getByTestId("onboarding-choice-lite")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("onboarding-start-lite-btn")).toHaveTextContent("Start free");
    store.getState().dispose();
    second.store.getState().dispose();
  });

  it("shows the three plain-intent cards in plain words when nothing is detected", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const { store } = await openIntentCards(fetchImpl);
    expect(screen.getByText("How should OpenSecond think?")).toBeInTheDocument();
    expect(screen.getByTestId("onboarding-choice-lite")).toHaveTextContent("Start free right now");
    expect(screen.getByTestId("onboarding-choice-lite")).toHaveTextContent("Included starter AI — ready in seconds");
    expect(screen.getByTestId("onboarding-choice-subscription")).toHaveTextContent("Use an AI plan you pay for");
    expect(screen.getByTestId("onboarding-choice-subscription")).toHaveTextContent("Claude Pro/Max or ChatGPT/Codex — guided sign-in");
    expect(screen.getByTestId("onboarding-choice-api-key")).toHaveTextContent("100% Private / Bring your own");
    expect(screen.getByTestId("onboarding-choice-api-key")).toHaveTextContent("Local Ollama on this device or an API key");
    expect(screen.queryByTestId("onboarding-step-detected")).toBeNull();

    // The hero shows the picked option's scene; each option names its scene so hovering it can preview it.
    const hero = screen.getByTestId("onboarding-brain-hero");
    expect(hero).toHaveAttribute("data-scene", "lite");
    expect(screen.getByTestId("onboarding-choice-api-key")).toHaveAttribute("data-intent", "api_key");
    expect(hero.querySelector('[data-scene="api_key"]')).toHaveAttribute("data-on", "false");
    fireEvent.click(screen.getByTestId("onboarding-choice-subscription"));
    expect(hero).toHaveAttribute("data-scene", "subscription");
    expect(hero.querySelector('[data-scene="subscription"]')).toHaveAttribute("data-on", "true");
    store.getState().dispose();
  });

  it("Start free signs in inline (no separate step) when an account provider is configured", async () => {
    const fetchImpl = makeFetchForStatus({});
    vi.stubGlobal("fetch", fetchImpl);
    const signedOut: AccountAuthState = {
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
    const bridge = getDesktopBridge();
    window.opensecond = { ...bridge, account: { ...bridge.account, getStatus: () => Promise.resolve(signedOut) } };
    const { store } = await openIntentCards(fetchImpl, "lite");
    const box = await screen.findByTestId("lite-signin-box");
    expect(box).toHaveTextContent("unlock the free starter AI");
    expect(await screen.findByTestId("cloud-signin-apple")).toBeInTheDocument();
    expect(screen.queryByTestId("onboarding-start-lite-btn")).toBeNull();
    expect(screen.getByTestId("onboarding-step-ai")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("Start free shows the allowance + nudge when signed in, saves the starter AI and opens the First Chat", async () => {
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

    const signedInState: AccountAuthState = {
      configured: true,
      defaultConfig: {
        issuer: "https://auth.example.com",
        clientId: "cli-1",
        directoryUrl: "https://relay.example.com",
        relayDomain: "relay.example.com",
      },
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
      accounts: [],
      signIn: null,
      machines: null,
      fetchingMachines: false,
      error: null,
    };
    const bridge = getDesktopBridge();
    window.opensecond = {
      ...bridge,
      platform: {
        getInfo: async () => ({ ...(await bridge.platform.getInfo()), liteUrl: "https://lite.example.test/v1/chat/completions" }),
      },
      account: {
        ...bridge.account,
        getStatus: () => Promise.resolve(signedInState),
        getAccessToken: () => Promise.resolve("clerk-jwt-abc"),
      },
    };

    const { store } = await openIntentCards(combinedFetch, "lite");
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
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    store.getState().dispose();
  });

  it("AI plan card expands Claude sign-in inline, saves advanced options and opens the First Chat", async () => {
    const savedPayloads: Array<Record<string, unknown>> = [];
    const seenQueries: Array<URLSearchParams> = [];
    let probes = 0;
    const fetchImpl = makeFetchForStatus({
      // The first (Smart Match) probe finds nothing; the card's own probes then find Claude ready.
      claudeStatus: () => (++probes === 1 ? { state: "not_installed", loggedIn: false } : CLAUDE_READY),
      onGetClaudeQuery: (params) => seenQueries.push(params),
      onSaveProvider: (body) => savedPayloads.push(body),
    });
    const { store } = await openIntentCards(fetchImpl, "subscription");
    expect(screen.getByTestId("onboarding-plan-panel")).toHaveTextContent("Using ChatGPT / Codex instead?");

    const readyBox = await screen.findByTestId("claude-status-ready");
    expect(readyBox).toHaveTextContent("user@example.com");
    expect(readyBox).toHaveTextContent("Claude Max");

    fireEvent.click(screen.getByTestId("claude-advanced-toggle"));
    fireEvent.change(screen.getByLabelText("Custom claude binary path"), { target: { value: "/opt/bin/claude" } });
    fireEvent.change(screen.getByLabelText("CLAUDE_CONFIG_DIR"), { target: { value: "/opt/claude-alt" } });
    fireEvent.click(screen.getByRole("button", { name: /Apply & re-check/i }));
    await waitFor(() => expect(seenQueries.some((q) => q.get("binaryPath") === "/opt/bin/claude")).toBe(true));
    expect(seenQueries.at(-1)?.get("configDir")).toBe("/opt/claude-alt");

    fireEvent.click(screen.getByRole("button", { name: /Continue with Claude Subscription/i }));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(savedPayloads).toEqual([{ provider: "claude", binaryPath: "/opt/bin/claude", configDir: "/opt/claude-alt" }]);
    store.getState().dispose();
  });

  it("AI plan card: ChatGPT / Codex goes to Settings › Providers", async () => {
    const fetchImpl = makeFetchForStatus({});
    const { store } = await openIntentCards(fetchImpl, "subscription");
    fireEvent.click(screen.getByTestId("onboarding-plan-other"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "settings", pane: "account" }));
    store.getState().dispose();
  });

  it("AI plan card renders installed_not_logged_in with Sign in helper and refreshes on window focus", async () => {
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

    const { store } = await openIntentCards(fetchImpl, "subscription");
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

  it("Private card keeps every provider: not_installed Claude falls back to the key form, saves Gemini BYO AI", async () => {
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

    const savedPayloads: Array<Record<string, unknown>> = [];
    let currentState: "not_installed" | "error" = "not_installed";
    const fetchImpl = makeFetchForStatus({
      claudeStatus: () =>
        currentState === "not_installed"
          ? { state: "not_installed", loggedIn: false }
          : { state: "error", binaryPath: "/opt/bin/claude", loggedIn: false, detail: "Timed out checking status" },
      onSaveProvider: (body) => savedPayloads.push(body),
    });

    const { store } = await openIntentCards(fetchImpl, "subscription");
    const missingBox = await screen.findByTestId("claude-status-not-installed");
    expect(missingBox).toHaveTextContent("https://claude.ai/install");
    expect(screen.getByTestId("claude-install-command")).toHaveTextContent("https://claude.ai/install");
    expect(screen.getByTestId("claude-copy-install-btn")).toBeInTheDocument();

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
    expect(screen.getByTestId("onboarding-choice-api-key")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByLabelText("Provider")).toBeInTheDocument();
    expect(screen.getByLabelText("API Key")).toBeInTheDocument();
    expect(screen.queryByLabelText(/Base URL/i)).not.toBeInTheDocument();

    selectProviderOption("Ollama (Local)");
    expect(screen.queryByLabelText(/API Key/i)).not.toBeInTheDocument();
    expect(screen.getByLabelText(/Base URL/i)).toBeInTheDocument();

    selectProviderOption("Google Gemini");
    fireEvent.change(screen.getByLabelText("API Key"), { target: { value: "gem-test-key" } });
    fireEvent.click(screen.getByRole("button", { name: /Save & start chatting/i }));
    await waitFor(() => {
      expect(savedPayloads).toEqual([
        {
          provider: "openai-compatible",
          apiKey: "gem-test-key",
          baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
          model: "gemini-2.5-flash",
        },
      ]);
    });
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    store.getState().dispose();
  });

  it("Private card offers every onboarding provider", async () => {
    const fetchImpl = makeFetchForStatus({});
    const { store } = await openIntentCards(fetchImpl, "api_key");
    expect(screen.getByTestId("onboarding-byo-panel")).toBeInTheDocument();
    // 100% Private leads with Ollama on this device: no key, a local address.
    expect(screen.getByLabelText("Provider")).toHaveTextContent("Ollama (Local)");
    expect(screen.queryByLabelText(/API Key/i)).not.toBeInTheDocument();
    expect(screen.getByLabelText(/Base URL/i)).toBeInTheDocument();
    fireEvent.click(screen.getByLabelText("Provider"));
    const labels = screen.getAllByRole("option").map((o) => o.textContent?.trim());
    for (const provider of ONBOARDING_API_PROVIDERS) expect(labels).toContain(provider.label);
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
