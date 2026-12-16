import { useCallback, useEffect, useRef, useState } from "react";
import { cloudAccountApi } from "@/api/account.ts";
import { OpenSecondApiClient } from "@/api/client.ts";
import type { ClaudeCliStatus } from "@/api/types.ts";
import { Badge, Button, Icon, Input, LivingEmberMark, ProgressBar, Select, cn, useToast } from "@/design-system/index.ts";
import { AccountSignInPanel, QUIET_LINK } from "@/features/account/AccountSignInPanel.tsx";
import { ClaudeSubscriptionCard } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import {
  EmberLiteClient,
  EmberLiteError,
  buildEmberLiteProviderRequest,
  summarizeEmberLiteQuota,
  type EmberLiteQuota,
} from "@/features/onboarding/emberLiteClient.ts";
import { markFirstChat } from "@/features/onboarding/firstChat.ts";
import { BrainGlyph, BrainHero, RadarLockArt, TunnelArt, WelcomeOrbit, delay } from "@/features/onboarding/onboardingArt.tsx";
import { ObShell, ObTitle, type StepDirection } from "@/features/onboarding/onboardingParts.tsx";
import {
  ONBOARDING_API_PROVIDERS,
  buildOnboardingProviderRequest,
  buildProviderRequest,
  getOnboardingApiProviderMeta,
  type OnboardingApiProviderId,
} from "@/features/onboarding/providerCatalog.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, SessionTokens, HutStatusSnapshot } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface OnboardingFlowProps {
  onStartHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSaveSession: (tokens: SessionTokens) => Promise<void>;
  onSyncServerTheme: (page: import("@/design-system/theme/types.ts").ThemePage) => void;
}

/** `welcome`: one Get started button. `connect`: join an OpenSecond server on another computer. `brain`: Smart Match. */
type Stage = "welcome" | "connect" | "brain";
type AiSetupChoice = "lite" | "subscription" | "api_key";
type LocalSetupState = "idle" | "starting" | "ready" | "error";

const INTENTS: readonly { id: AiSetupChoice; title: string; text: string; tag?: string }[] = [
  { id: "lite", title: "Start free right now", text: "Included starter AI — ready in seconds", tag: "Recommended" },
  { id: "subscription", title: "Use an AI plan you pay for", text: "Claude Pro/Max or ChatGPT/Codex — guided sign-in" },
  { id: "api_key", title: "100% Private / Bring your own", text: "Local Ollama on this device or an API key" },
];
const INTENT_TEST_IDS: Record<AiSetupChoice, string> = {
  lite: "onboarding-choice-lite",
  subscription: "onboarding-choice-subscription",
  api_key: "onboarding-choice-api-key",
};

const PANEL = "flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4";
const LINK = "text-caption text-[var(--eh-text-muted)] underline underline-offset-4 hover:text-[var(--eh-text)]";

/**
 * Day-0 onboarding, Flow B (local-first). Step 1 is one Get started button and starts nothing until it is pressed;
 * someone who already runs OpenSecond on another computer takes the quiet Connect link instead. Step 2 matches a brain
 * on this computer (Claude Code found → one click, else three plain-intent cards); Step 3 is the First Chat in the
 * main room.
 */
export function OnboardingFlow({ onStartHut, onMintLocalPairCode, onSaveSession, onSyncServerTheme }: OnboardingFlowProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const isConnected = connectionMode === "live" || Boolean(activeUrl);
  // The browser demo: no server of its own to start, so every step runs against preview data.
  const isPreview = connectionMode === "preview" && !hutStatus?.available;

  const [stage, setStageRaw] = useState<Stage>("welcome");
  const [direction, setDirection] = useState<StepDirection>("forward");
  const setStage = (next: Stage, dir: StepDirection = next === "welcome" ? "back" : "forward") => {
    setDirection(dir);
    setStageRaw(next);
  };
  const [localSetup, setLocalSetup] = useState<LocalSetupState>(() => (isConnected || isPreview ? "ready" : "idle"));
  const [localError, setLocalError] = useState<string | null>(null);
  const startRef = useRef<Promise<boolean> | null>(null);

  const [accountAuth, setAccountAuth] = useState<AccountAuthState | null>(null);
  const [liteUrl, setLiteUrl] = useState<string | null>(null);
  const [liteQuota, setLiteQuota] = useState<EmberLiteQuota | null>(null);
  const [liteQuotaLoading, setLiteQuotaLoading] = useState(false);
  const [liteQuotaError, setLiteQuotaError] = useState<string | null>(null);
  const [startingLite, setStartingLite] = useState(false);

  // Smart Match: undefined while checking this computer for AI it already has.
  const [detected, setDetected] = useState<ClaudeCliStatus | null | undefined>(undefined);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [authChoice, setAuthChoice] = useState<AiSetupChoice>("lite");
  // "100% Private" leads with Ollama on this device; an API key is one pick away.
  const [apiProvider, setApiProvider] = useState<OnboardingApiProviderId>("ollama");
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState(() => getOnboardingApiProviderMeta("ollama").defaultUrl);
  const [apiModel, setApiModel] = useState(() => getOnboardingApiProviderMeta("ollama").defaultModel);
  const [claudeBinaryPath, setClaudeBinaryPath] = useState("");
  const [claudeConfigDir, setClaudeConfigDir] = useState("");
  const [testingModel, setTestingModel] = useState(false);

  const [pairOpen, setPairOpen] = useState(false);
  const [remoteUrl, setRemoteUrl] = useState("");
  const [pairCodeInput, setPairCodeInput] = useState("");
  const [connectingRemote, setConnectingRemote] = useState(false);

  const activeEndpointUrl = activeUrl ?? hutStatus?.url ?? null;
  const accountSignedIn = Boolean(accountAuth?.phase === "signed_in" && accountAuth.activeAccount);
  const selectedApiMeta = getOnboardingApiProviderMeta(apiProvider);
  const pickProvider = (next: OnboardingApiProviderId) => {
    const meta = getOnboardingApiProviderMeta(next);
    setApiProvider(next);
    setBaseUrl(meta.takesBaseUrl !== "no" ? meta.defaultUrl : "");
    setApiModel(meta.defaultModel);
  };
  const claudeReady = detected?.state === "ready" && detected.loggedIn;

  const connectSession = useCallback(
    async (url: string, session: SessionTokens) => {
      await onSaveSession(session);
      await store.getState().connect({ primaryUrl: url, accessToken: session.accessToken, session, onThemePage: onSyncServerTheme });
    },
    [onSaveSession, onSyncServerTheme, store],
  );

  /** Starts and pairs this computer's own server. Only ever runs after the person presses "Get started". */
  const startLocal = useCallback(async (): Promise<boolean> => {
    setLocalSetup("starting");
    setLocalError(null);
    try {
      const status = await onStartHut();
      store.getState().setHutStatus(status);
      if (!status.running || !status.url) {
        throw new Error(status.error ?? "Local server did not start cleanly.");
      }
      const code = await onMintLocalPairCode();
      const reply = await new OpenSecondApiClient({ baseUrl: status.url }).pair({ code, name: "OpenSecond Desktop" });
      if (!reply.ok || !reply.access) {
        throw new Error("Local server refused the pairing code.");
      }
      await connectSession(status.url, {
        serverUrl: status.url,
        accessToken: reply.access,
        ...(reply.refresh ? { refreshToken: reply.refresh } : {}),
        ...(reply.device ? { deviceId: reply.device } : {}),
      });
      setLocalSetup("ready");
      return true;
    } catch (err) {
      setLocalSetup("error");
      setLocalError(err instanceof Error ? err.message : "Could not start on this computer.");
      return false;
    }
  }, [connectSession, onMintLocalPairCode, onStartHut, store]);

  /** Resolves once this computer's workspace is up (one start shared by every caller; a failure can be retried). */
  const ensureLocal = useCallback((): Promise<boolean> => {
    if (isConnected || isPreview) return Promise.resolve(true);
    startRef.current ??= startLocal().then((ok) => {
      if (!ok) startRef.current = null;
      return ok;
    });
    return startRef.current;
  }, [isConnected, isPreview, startLocal]);

  useEffect(() => {
    if (isConnected) setLocalSetup("ready");
  }, [isConnected]);

  useEffect(() => {
    let active = true;
    let receivedLiveEvent = false;
    const unsub = cloudAccountApi.onChange((next) => {
      receivedLiveEvent = true;
      if (active) setAccountAuth(next);
    });
    cloudAccountApi
      .getStatus()
      .then((initial) => {
        if (active && !receivedLiveEvent) setAccountAuth(initial);
      })
      .catch(() => undefined);
    getDesktopBridge()
      .platform.getInfo()
      .then((info) => {
        if (active && info.liteUrl) setLiteUrl(info.liteUrl);
      })
      .catch(() => undefined);
    return () => {
      active = false;
      unsub();
    };
  }, []);

  // Smart Match: probe for Claude Code in the background — through this computer's server once it is up, else the
  // desktop helper, which needs no server.
  useEffect(() => {
    if (stage !== "brain") return;
    let active = true;
    const client = localSetup === "ready" && !isPreview ? store.getState().getClient() : null;
    const claude = getDesktopBridge().claude;
    const probe: Promise<ClaudeCliStatus | null> = client
      ? client.getClaudeCliStatus()
      : !isPreview && claude
        ? claude.getStatus({})
        : Promise.resolve(null);
    probe
      .then((status) => {
        if (active) setDetected((prev) => status ?? prev ?? null);
      })
      .catch(() => {
        if (active) setDetected((prev) => prev ?? null);
      });
    return () => {
      active = false;
    };
  }, [isPreview, localSetup, stage, store]);

  // Check the free starter allowance whenever the person is signed in.
  useEffect(() => {
    if (!accountSignedIn) {
      setLiteQuota(null);
      setLiteQuotaError(null);
      setLiteQuotaLoading(false);
      return;
    }
    const bridge = getDesktopBridge();
    if (!bridge.account.getAccessToken) return;

    const ctrl = new AbortController();
    setLiteQuotaLoading(true);
    setLiteQuotaError(null);
    new EmberLiteClient({ endpointUrl: liteUrl, getToken: () => bridge.account.getAccessToken?.() ?? Promise.resolve(null) })
      .getQuota(ctrl.signal)
      .then((quota) => {
        if (!ctrl.signal.aborted) setLiteQuota(quota);
      })
      .catch((err) => {
        if (ctrl.signal.aborted) return;
        if (err instanceof EmberLiteError && err.isQuotaExhausted) {
          setLiteQuota({ used: 1, limit: 1, remaining: 0, usedRatio: 1, resetsAt: null, tier: null, nearingLimit: true, exhausted: true });
          return;
        }
        setLiteQuotaError(err instanceof Error ? err.message : "Could not check free allowance.");
      })
      .finally(() => {
        if (!ctrl.signal.aborted) setLiteQuotaLoading(false);
      });
    return () => ctrl.abort();
  }, [accountSignedIn, liteUrl]);

  /** Step 3: straight into the main room, which opens on the First Chat welcome. */
  const enterFirstChat = (brain: string) => {
    markFirstChat(brain);
    store.getState().navigate({ kind: "room", roomId: 1 });
  };

  /** The live client once this computer is up; null in preview. Throws when the local start failed. */
  const readyClient = async () => {
    if (!(await ensureLocal())) throw new Error("This computer's workspace is not running yet — retry above.");
    return store.getState().connectionMode === "preview" ? null : store.getState().getClient();
  };

  const handleStartWithEmberLite = async () => {
    setStartingLite(true);
    try {
      const client = await readyClient();
      if (client) {
        const bearerToken =
          (await getDesktopBridge()
            .account.getAccessToken?.()
            .catch(() => null)) ?? null;
        await client.saveAgentProvider(buildEmberLiteProviderRequest({ endpointUrl: liteUrl, bearerToken }));
      }
      enterFirstChat("OpenSecond Lite");
    } catch (err) {
      pushToast({
        title: "Could not start the free starter AI",
        description: err instanceof Error ? err.message : "Try again or choose another option.",
        tone: "danger",
      });
    } finally {
      setStartingLite(false);
    }
  };

  const handleSaveClaudeSubscription = async () => {
    setTestingModel(true);
    try {
      const client = await readyClient();
      if (client) {
        await client.saveAgentProvider(
          buildProviderRequest({ provider: "claude", binaryPath: claudeBinaryPath, configDir: claudeConfigDir }),
        );
      }
      enterFirstChat("Claude Code");
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Could not save Claude Subscription", tone: "danger" });
    } finally {
      setTestingModel(false);
    }
  };

  const providerPayload = () => buildOnboardingProviderRequest({ provider: apiProvider, apiKey, baseUrl, model: apiModel });

  const handleTestProvider = async () => {
    setTestingModel(true);
    try {
      const client = await readyClient();
      if (!client) {
        pushToast({ title: "Preview provider verified", tone: "success" });
        return;
      }
      const testRes = await client.testAgentProvider(providerPayload());
      if (!testRes.checked) throw new Error("Provider connection check did not succeed.");
      const firstModel = testRes.models[0]?.id;
      pushToast({ title: firstModel ? `Connected (${firstModel})` : "Provider connection verified", tone: "success" });
    } catch (err) {
      pushToast({ title: "Provider test failed", description: err instanceof Error ? err.message : "Check credentials", tone: "danger" });
    } finally {
      setTestingModel(false);
    }
  };

  const handleTestAndSaveProvider = async () => {
    setTestingModel(true);
    try {
      const client = await readyClient();
      if (client) {
        const payload = providerPayload();
        const testRes = await client.testAgentProvider(payload);
        if (!testRes.checked) throw new Error("Provider test failed before saving.");
        await client.saveAgentProvider(payload);
      }
      enterFirstChat(selectedApiMeta.label);
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Could not save provider", tone: "danger" });
    } finally {
      setTestingModel(false);
    }
  };

  /** A server on another computer, opened from the account's directory: this computer joins it as a window. */
  const openServerSession = async (session: SessionTokens) => {
    await connectSession(session.serverUrl, session);
    store.getState().navigate({ kind: "room", roomId: 1 });
  };

  const handlePairRemote = async () => {
    const cleanUrl = remoteUrl.trim().replace(/\/+$/, "");
    const cleanCode = pairCodeInput.trim();
    if (!cleanUrl || !cleanCode) return;
    setConnectingRemote(true);
    try {
      const reply = await new OpenSecondApiClient({ baseUrl: cleanUrl }).pair({ code: cleanCode, name: "OpenSecond Desktop" });
      if (!reply.ok || !reply.access) throw new Error("Your OpenSecond server rejected the pairing code.");
      await openServerSession({
        serverUrl: cleanUrl,
        accessToken: reply.access,
        ...(reply.refresh ? { refreshToken: reply.refresh } : {}),
        ...(reply.device ? { deviceId: reply.device } : {}),
      });
      pushToast({ title: "Connected to your OpenSecond server", tone: "success" });
    } catch (err) {
      pushToast({
        title: "Connection failed",
        description: err instanceof Error ? err.message : "Check the address and pairing code",
        tone: "danger",
      });
    } finally {
      setConnectingRemote(false);
    }
  };

  const getStarted = () => {
    setStage("brain");
    ensureLocal().catch(() => undefined);
  };

  const quotaSummary = liteQuota ? summarizeEmberLiteQuota(liteQuota) : null;
  const quotaPct = liteQuota && liteQuota.limit > 0 ? Math.min(100, (liteQuota.used / liteQuota.limit) * 100) : 0;

  // ── Step 1: Welcome · one button, one quiet link ───────────────────────────────────────────────────────────────
  if (stage === "welcome") {
    return (
      <ObShell step={1} view="welcome" direction={direction}>
        <div data-testid="onboarding-step-welcome" className="flex w-full max-w-[400px] flex-col items-center">
          <WelcomeOrbit>
            <LivingEmberMark size={52} alt="OpenSecond" />
          </WelcomeOrbit>
          <h1 className="ob-rise mt-6 text-center text-[28px] leading-[34px] font-semibold tracking-[-0.028em] text-[var(--eh-text)]">
            Welcome to OpenSecond
          </h1>
          <p className="ob-rise mt-2.5 text-center text-body text-[var(--eh-text-muted)]" style={delay(60)}>
            Private AI that lives on your computer.
          </p>
          <Button
            variant="primary"
            size="lg"
            data-testid="onboarding-get-started"
            className="ob-rise mt-9 w-full max-w-[320px] justify-center"
            style={delay(120)}
            iconRight={<Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
            onClick={getStarted}
          >
            Get started
          </Button>
          <p className="ob-rise mt-12 text-center text-caption text-[var(--eh-text-faint)]" style={delay(180)}>
            Already use OpenSecond on another computer?{" "}
            <button type="button" data-testid="onboarding-connect-link" className={QUIET_LINK} onClick={() => setStage("connect")}>
              Connect
            </button>
          </p>
        </div>
      </ObShell>
    );
  }

  // ── Connect: sign in to the account's directory, or pair with a code ───────────────────────────────────────────
  if (stage === "connect") {
    const pairToggle = (
      <button
        type="button"
        data-testid="onboarding-pair-toggle"
        aria-expanded={pairOpen}
        onClick={() => setPairOpen((open) => !open)}
        className={QUIET_LINK}
      >
        Pair with a code
      </button>
    );
    return (
      <ObShell step={2} view="connect" direction={direction} onBack={() => setStage("welcome")}>
        <div data-testid="onboarding-step-connect" className="flex w-full max-w-[400px] flex-col items-center gap-5">
          <ObTitle title="Connect to your OpenSecond server" text="Your chats, tasks and AI stay on the other computer." />
          <TunnelArt />
          <AccountSignInPanel
            variant="connect"
            layout="stack"
            activeServerUrl={activeUrl}
            onOpenSession={openServerSession}
            onAuthChange={setAccountAuth}
            links={accountSignedIn ? undefined : pairToggle}
          />
          {accountSignedIn && <div className="flex justify-center">{pairToggle}</div>}
          {pairOpen && (
            <div data-testid="onboarding-pair-panel" className={cn(PANEL, "ob-drawer w-full")}>
              <p className="text-caption text-[var(--eh-text-muted)]">
                Signed in, your account connects you to its Homes with no code. Without an account: on the other computer, open Settings ›
                Devices and generate a pairing code, then enter its address and the code here.
              </p>
              <div className="flex flex-col gap-3">
                <Input
                  label="Server address"
                  monospace
                  value={remoteUrl}
                  onChange={(e) => setRemoteUrl(e.target.value)}
                  placeholder="https://opensecond.example.com"
                />
                <Input
                  label="Pairing code"
                  monospace
                  value={pairCodeInput}
                  onChange={(e) => setPairCodeInput(e.target.value)}
                  placeholder="e.g. PAIR-1234"
                />
              </div>
              <div className="flex">
                <Button
                  variant="primary"
                  className="w-full justify-center"
                  data-testid="onboarding-pair-connect"
                  loading={connectingRemote}
                  disabled={!remoteUrl.trim() || !pairCodeInput.trim()}
                  iconRight={<Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
                  onClick={() => {
                    handlePairRemote().catch(() => undefined);
                  }}
                >
                  Connect
                </Button>
              </div>
            </div>
          )}
        </div>
      </ObShell>
    );
  }

  // ── Step 2: Smart Match · pick a brain ──────────────────────────────────────────────────────────────────────────
  const localLine =
    localSetup === "error" ? (
      <div
        data-testid="onboarding-local-error"
        className="flex w-full flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-warn-text)]"
      >
        <span>{localError ?? "Could not start on this computer."}</span>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            ensureLocal().catch(() => undefined);
          }}
        >
          Retry
        </Button>
      </div>
    ) : (
      <span data-testid="onboarding-local-status" className="flex items-center gap-1.5 text-micro text-[var(--eh-text-faint)]">
        <Icon name={localSetup === "ready" ? "check" : "loader"} className={cn("h-3 w-3", localSetup !== "ready" && "animate-spin")} />
        {localSetup === "ready" ? "Ready on this computer" : "Setting up this computer…"}
      </span>
    );

  if (claudeReady && !optionsOpen) {
    return (
      <ObShell step={2} view="detected" direction={direction} onBack={() => setStage("welcome")}>
        <div data-testid="onboarding-step-detected" className="flex w-full max-w-[520px] flex-col items-center gap-5">
          <RadarLockArt />
          <ObTitle
            eyebrow={
              <>
                <Icon name="search" className="h-3 w-3" />
                Checked this computer for AI you already have
              </>
            }
            title="You're all set to go"
            text="OpenSecond can use the AI plan you already pay for."
          />
          <div
            className="ob-rise flex w-full items-center gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface)] p-4"
            style={delay(320)}
          >
            <span className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] p-2">
              <Icon name="terminal" className="h-4 w-4 text-[var(--eh-text)]" />
            </span>
            <span className="flex min-w-0 flex-1 flex-col">
              <span data-testid="onboarding-detected-title" className="text-list font-semibold text-[var(--eh-text)]">
                Found Claude Code on this computer · Signed in
              </span>
              <span className="text-caption text-balance text-[var(--eh-text-muted)]">
                Uses your existing <span className="whitespace-nowrap">{detected?.subscription ?? "Claude"}</span> plan — nothing extra to
                pay.
              </span>
            </span>
            <Badge tone="neutral">
              <Icon name="check" className="h-3 w-3" /> Ready
            </Badge>
          </div>
          <Button
            variant="primary"
            data-testid="onboarding-use-claude-code"
            className="ob-rise w-full max-w-[300px] justify-center"
            style={delay(380)}
            loading={testingModel}
            iconRight={<Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
            onClick={() => {
              handleSaveClaudeSubscription().catch(() => undefined);
            }}
          >
            Use Claude Code
          </Button>
          <div className="flex flex-wrap items-center justify-center gap-4">
            <button
              type="button"
              data-testid="onboarding-detected-lite"
              className={LINK}
              onClick={() => {
                setAuthChoice("lite");
                setOptionsOpen(true);
              }}
            >
              Or start with free OpenSecond Lite
            </button>
            <button type="button" data-testid="onboarding-detected-other" className={LINK} onClick={() => setOptionsOpen(true)}>
              Other options
            </button>
          </div>
          {localLine}
        </div>
      </ObShell>
    );
  }

  return (
    <ObShell step={2} view="brain" direction={direction} onBack={() => setStage("welcome")}>
      <div data-testid="onboarding-step-ai" className="ob-brain flex w-full max-w-[520px] flex-col items-center gap-5">
        <BrainHero scene={authChoice} />
        <ObTitle title="How should OpenSecond think?" text="Pick what fits — you can change it anytime in Settings." />
        {detected === undefined && (
          <span data-testid="onboarding-probing" className="flex items-center gap-1.5 text-micro text-[var(--eh-text-faint)]">
            <Icon name="loader" className="h-3 w-3 animate-spin" />
            Checking this computer for AI you already have…
          </span>
        )}

        <div className="flex w-full flex-col gap-2" role="radiogroup" aria-label="How OpenSecond thinks">
          {INTENTS.map((intent, i) => {
            const selected = authChoice === intent.id;
            return (
              <button
                key={intent.id}
                type="button"
                role="radio"
                aria-checked={selected}
                data-testid={INTENT_TEST_IDS[intent.id]}
                onClick={() => {
                  setAuthChoice(intent.id);
                  setOptionsOpen(true);
                }}
                data-intent={intent.id}
                style={delay(i * 60)}
                className={cn(
                  "ob-option ob-rise flex items-center gap-3 rounded-[var(--eh-radius-md)] border p-3 text-left",
                  selected ? "" : "border-[var(--eh-border-subtle)] bg-[var(--eh-surface)] hover:border-[var(--eh-border-heavy)]",
                )}
              >
                <span className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)] p-2 text-[var(--eh-text)]">
                  <BrainGlyph scene={intent.id} />
                </span>
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="flex flex-wrap items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                    {intent.title}
                    {intent.tag && <span className="text-micro font-normal text-[var(--eh-text-faint)]">{intent.tag}</span>}
                  </span>
                  <span className="text-caption text-[var(--eh-text-muted)]">{intent.text}</span>
                </span>
                <span className="ob-radio" aria-hidden="true" />
              </button>
            );
          })}
        </div>

        {authChoice === "lite" && (accountSignedIn || accountAuth?.configured) && (
          <div
            data-testid="onboarding-lite-panel"
            className={accountSignedIn ? cn(PANEL, "w-full") : "flex w-full max-w-[380px] flex-col gap-3 self-center"}
          >
            {accountSignedIn ? (
              <>
                {liteQuotaLoading && (
                  <div className="flex items-center gap-2 text-caption text-[var(--eh-text-muted)]">
                    <Icon name="loader" className="h-4 w-4 animate-spin" />
                    <span>Checking your free allowance…</span>
                  </div>
                )}
                {liteQuota && quotaSummary && (
                  <div
                    data-testid="lite-quota-card"
                    className="flex flex-col gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)] p-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2 text-caption">
                      <span className="font-medium text-[var(--eh-text)]">{quotaSummary.headline}</span>
                      {liteQuota.tier && <Badge tone="neutral">{liteQuota.tier}</Badge>}
                    </div>
                    {liteQuota.limit > 0 && (
                      <ProgressBar
                        value={quotaPct}
                        tone={quotaSummary.tone === "danger" ? "danger" : quotaSummary.tone === "warn" ? "warn" : "accent"}
                        size="sm"
                      />
                    )}
                    {liteQuota.resetsAt && <div className="text-caption text-[var(--eh-text-faint)]">Resets {liteQuota.resetsAt}</div>}
                  </div>
                )}
                {liteQuotaError && (
                  <div className="text-caption text-[var(--eh-text-muted)]">
                    Could not preview your allowance right now ({liteQuotaError}). You can still start chatting.
                  </div>
                )}
                {(liteQuota?.nearingLimit || liteQuota?.exhausted) && quotaSummary?.nudge && (
                  <div
                    data-testid="lite-upgrade-nudge"
                    className="flex flex-wrap items-center justify-between gap-2.5 rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-3 py-2.5 text-caption text-[var(--eh-warn-text)]"
                  >
                    <span>{quotaSummary.nudge}</span>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button size="sm" variant="secondary" onClick={() => setAuthChoice("subscription")}>
                        Use my AI plan
                      </Button>
                      <Button size="sm" variant="secondary" onClick={() => setAuthChoice("api_key")}>
                        Use API key / Ollama
                      </Button>
                    </div>
                  </div>
                )}
              </>
            ) : (
              accountAuth?.configured && (
                <div data-testid="lite-signin-box" className="flex flex-col gap-3">
                  <p className="text-center text-caption text-[var(--eh-text-muted)]">
                    Sign in once with your OpenSecond account to unlock the free starter AI — no API key needed.
                  </p>
                  <AccountSignInPanel variant="onboarding" layout="stack" onAuthChange={setAccountAuth} />
                </div>
              )
            )}
          </div>
        )}
        {authChoice === "lite" && (accountSignedIn || !accountAuth?.configured) && (
          <Button
            variant="primary"
            data-testid="onboarding-start-lite-btn"
            className="w-full max-w-[300px] justify-center"
            loading={startingLite}
            iconRight={<Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
            onClick={() => {
              handleStartWithEmberLite().catch(() => undefined);
            }}
          >
            Start free
          </Button>
        )}

        {authChoice === "subscription" && (
          <div data-testid="onboarding-plan-panel" className="flex w-full flex-col gap-3">
            <ClaudeSubscriptionCard
              client={isPreview || localSetup !== "ready" ? null : store.getState().getClient()}
              endpointUrl={activeEndpointUrl}
              isPreview={isPreview}
              binaryPath={claudeBinaryPath}
              configDir={claudeConfigDir}
              onBinaryPathChange={setClaudeBinaryPath}
              onConfigDirChange={setClaudeConfigDir}
              primaryActionLabel="Continue with Claude Subscription"
              primaryActionLoading={testingModel}
              onPrimaryAction={() => {
                handleSaveClaudeSubscription().catch(() => undefined);
              }}
              onSwitchToApiKey={() => {
                pickProvider("anthropic");
                setAuthChoice("api_key");
              }}
            />
            <div className="flex flex-wrap items-center justify-between gap-2 text-caption text-[var(--eh-text-muted)]">
              <span>Using ChatGPT / Codex instead?</span>
              <Button
                size="sm"
                variant="ghost"
                data-testid="onboarding-plan-other"
                onClick={() => {
                  ensureLocal()
                    .then((ok) => {
                      if (!ok) return;
                      markFirstChat();
                      store.getState().navigate({ kind: "settings", pane: "account" });
                    })
                    .catch(() => undefined);
                }}
              >
                Set it up in Settings › Providers
              </Button>
            </div>
          </div>
        )}

        {authChoice === "api_key" && (
          <div data-testid="onboarding-byo-panel" className={cn(PANEL, "w-full")}>
            <Select
              label="Provider"
              value={apiProvider}
              onChange={pickProvider}
              options={ONBOARDING_API_PROVIDERS.map((p) => ({ value: p.id, label: p.label }))}
            />
            {selectedApiMeta.takesKey !== "no" && (
              <Input
                label={selectedApiMeta.takesKey === "optional" ? "API Key (optional)" : "API Key"}
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="Paste provider API key"
              />
            )}
            {selectedApiMeta.takesBaseUrl !== "no" && (
              <Input
                label={selectedApiMeta.takesBaseUrl === "required" ? "Base URL" : "Base URL (optional)"}
                monospace
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder={selectedApiMeta.defaultUrl || "https://api.example.com/v1"}
              />
            )}
            {(selectedApiMeta.defaultModel !== "" || selectedApiMeta.serverProvider === "openai-compatible") && (
              <Input
                label="Model (optional)"
                monospace
                value={apiModel}
                onChange={(e) => setApiModel(e.target.value)}
                placeholder={selectedApiMeta.defaultModel || "model-id"}
              />
            )}
            <div className="flex items-center justify-end gap-2 pt-1">
              <Button
                variant="secondary"
                loading={testingModel}
                onClick={() => {
                  handleTestProvider().catch(() => undefined);
                }}
              >
                Test connection
              </Button>
              <Button
                variant="primary"
                loading={testingModel}
                iconRight={<Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
                onClick={() => {
                  handleTestAndSaveProvider().catch(() => undefined);
                }}
              >
                Save &amp; start chatting
              </Button>
            </div>
          </div>
        )}

        {localLine}
      </div>
    </ObShell>
  );
}
