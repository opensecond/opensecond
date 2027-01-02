import { Suspense, lazy, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { cloudAccountApi } from "@/api/account.ts";
import { OpenSecondApiClient } from "@/api/client.ts";
import type { CatalogEntry, ClaudeCliStatus } from "@/api/types.ts";
import { Badge, Button, Icon, Input, ItemRow, LogoTile, ProgressBar, cn, useToast } from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import {
  BrowserWaitNote,
  ConnectChoose,
  ConnectServers,
  ConnectSignIn,
  PREVIEW_SERVERS,
  useAccountAuth,
} from "@/features/onboarding/ConnectScreens.tsx";
import { ClaudeSubscriptionCard } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import {
  EmberLiteClient,
  EmberLiteError,
  buildEmberLiteProviderRequest,
  summarizeEmberLiteQuota,
  type EmberLiteQuota,
} from "@/features/onboarding/emberLiteClient.ts";
import { markFirstChat } from "@/features/onboarding/firstChat.ts";
import claudeLogo from "@/design-system/logos/claude.svg";
import cursorLogo from "@/design-system/logos/cursor.svg";
import geminiLogo from "@/design-system/logos/gemini.svg";
import mistralLogo from "@/design-system/logos/mistral.svg";
import ollamaLogo from "@/design-system/logos/ollama.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import openrouterLogo from "@/design-system/logos/openrouter.svg";
import { Accent, BackLine, PlanCard, SetupShell, SubTitle, type StepDirection } from "@/features/onboarding/onboardingParts.tsx";
import {
  buildOnboardingProviderRequest,
  buildProviderRequest,
  getOnboardingApiProviderMeta,
  type OnboardingApiProviderId,
} from "@/features/onboarding/providerCatalog.ts";
import { PERSONAL_MESSAGE_SOURCES, withSourceLocalOnly } from "@/features/privacy/intakePrivacy.ts";
import { useIntakePrivacy } from "@/features/privacy/useIntakePrivacy.ts";
import { useAgentsPluginEnabled, useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import {
  AppsStep,
  HomeStep,
  TeammatesStep,
  WelcomeStep,
  type AppConnectState,
  type HomeChoice,
  type StarterApp,
} from "@/features/onboarding/warmSteps.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, AccountSignInProvider, HutKeepLit, HutStatusSnapshot, SessionTokens } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface OnboardingFlowProps {
  onStartHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSaveSession: (tokens: SessionTokens) => Promise<void>;
  onSyncServerTheme: (page: import("@/design-system/theme/types.ts").ThemePage) => void;
  /** macOS: the setup header is the window's top bar, inset for the traffic lights. */
  windowChrome?: boolean;
  /** Opens on a later step (the browser preview's `?demo=setup-<step>`); real setup always starts at the welcome. */
  initialStage?: OnboardingDemoStage;
}

const LazyConnectFlowDialog = lazy(() =>
  import("@/features/connections/ConnectFlowDialog.tsx").then((m) => ({ default: m.ConnectFlowDialog })),
);

const LazyEngineSignInPanel = lazy(() =>
  import("@/features/connections/EngineSignInPanel.tsx").then((m) => ({ default: m.EngineSignInPanel })),
);

/**
 * `welcome`: one Get started button. `connect`: join an OpenSecond server on another computer. `think`: which AI the
 * person already uses. `other`: every other AI, by plan or by key. `claude`: guided Claude sign-in. `codex`: guided
 * Codex CLI sign-in. `antigravity`: guided Antigravity CLI sign-in. `lite`: the free starter AI. `home`: this computer
 * or OpenSecond Cloud. `teammates`: the first teammates. `apps`: the first apps, personal messages kept local.
 */
type Stage =
  | "welcome"
  | "home"
  | "connect"
  | "sign-in"
  | "servers"
  | "think"
  | "other"
  | "claude"
  | "codex"
  | "antigravity"
  | "lite"
  | "teammates"
  | "apps";
/** The steps a preview can open on. */
export type OnboardingDemoStage = "welcome" | "home" | "think" | "teammates" | "apps";

type LocalSetupState = "idle" | "starting" | "ready" | "error";

/** AIs signed in with a plan that are set up from Connections for now (their sign-in lives there). */
type PlanRowId = "gemini-plan" | "cursor";

interface OtherAi {
  id: OnboardingApiProviderId | PlanRowId;
  title: string;
  detail: string;
  icon: ReactNode;
  action: string;
  group: "plan" | "key";
}

const linkIcon = (
  <span className="grid h-[38px] w-[38px] shrink-0 place-items-center rounded-[10px] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]">
    <Icon name="link" className="h-[18px] w-[18px]" />
  </span>
);

/** The Use another AI list: the same AIs as Connections › AI assistants & agents. */
const OTHER_AIS: readonly OtherAi[] = [
  {
    id: "gemini-plan",
    title: "Gemini",
    detail: "Google AI Pro or Ultra · sign in with Google",
    icon: <LogoTile src={geminiLogo} size="md" />,
    action: "Connect",
    group: "plan",
  },
  {
    id: "cursor",
    title: "Cursor",
    detail: "Uses your Cursor plan for code",
    icon: <LogoTile src={cursorLogo} mono size="md" />,
    action: "Connect",
    group: "plan",
  },
  {
    id: "openrouter",
    title: "OpenRouter",
    detail: "One key, hundreds of models",
    icon: <LogoTile src={openrouterLogo} mono size="md" />,
    action: "Add key",
    group: "key",
  },
  {
    id: "mistral",
    title: "Mistral",
    detail: "Fast European models",
    icon: <LogoTile src={mistralLogo} mono size="md" />,
    action: "Add key",
    group: "key",
  },
  {
    id: "openai-compatible",
    title: "Any OpenAI-compatible URL",
    detail: "DeepSeek, Groq, your own server",
    icon: linkIcon,
    action: "Set up",
    group: "key",
  },
  {
    id: "anthropic",
    title: "Claude API",
    detail: "An Anthropic API key",
    icon: <LogoTile src={claudeLogo} size="md" />,
    action: "Add key",
    group: "key",
  },
  {
    id: "openai",
    title: "OpenAI API",
    detail: "An OpenAI API key",
    icon: <LogoTile src={openaiLogo} mono size="md" />,
    action: "Add key",
    group: "key",
  },
  {
    id: "gemini",
    title: "Gemini API",
    detail: "A Google AI Studio key",
    icon: <LogoTile src={geminiLogo} size="md" />,
    action: "Add key",
    group: "key",
  },
  {
    id: "anthropic-compatible",
    title: "Any Anthropic-compatible URL",
    detail: "A proxy or your own server",
    icon: linkIcon,
    action: "Set up",
    group: "key",
  },
  {
    id: "ollama",
    title: "Ollama",
    detail: "Runs on this computer, free",
    icon: <LogoTile src={ollamaLogo} mono size="md" />,
    action: "Set up",
    group: "key",
  },
];

const isPlanRow = (id: OtherAi["id"]): id is PlanRowId => id === "gemini-plan" || id === "cursor";

const PANEL = "flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-4";
const MORE_LINK =
  "text-[var(--eh-text-muted)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:text-[var(--eh-text)] hover:decoration-[var(--eh-text)]";

/**
 * Day-0 onboarding, Flow B (local-first), drawn from the approved canvas frames. Step 1 is one Get started button and
 * starts nothing until it is pressed; someone who already runs OpenSecond on another computer takes the quiet Connect
 * link instead. Step 2 asks which AI the person already uses (Claude found on this computer → one click); Step 3 is
 * the First Chat in the main room.
 */
export function OnboardingFlow({
  onStartHut,
  onMintLocalPairCode,
  onSaveSession,
  onSyncServerTheme,
  windowChrome = false,
  initialStage,
}: OnboardingFlowProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const isConnected = connectionMode === "live" || Boolean(activeUrl);
  // The browser demo: no server of its own to start, so every step runs against preview data.
  const isPreview = connectionMode === "preview" && !hutStatus?.available;

  const [stage, setStageRaw] = useState<Stage>(initialStage ?? "welcome");
  const [direction, setDirection] = useState<StepDirection>("forward");
  const setStage = (next: Stage, dir: StepDirection = next === "welcome" ? "back" : "forward") => {
    setDirection(dir);
    setStageRaw(next);
  };
  // OB3–OB6: where it lives, the AI it thinks with, optional starter teammates (when `agents` enabled), and first apps.
  const agentsEnabled = useAgentsPluginEnabled();
  const agentsRuntime = useAgentsRuntime();
  const [home, setHome] = useState<HomeChoice>("local");
  const [brain, setBrain] = useState<string | null>(null);
  const [picks, setPicks] = useState<string[]>(() => (agentsRuntime ? [...agentsRuntime.defaultStarterPicks] : []));
  const [picksInitialized, setPicksInitialized] = useState(() => Boolean(agentsRuntime));
  useEffect(() => {
    if (!picksInitialized && agentsRuntime) {
      setPicks([...agentsRuntime.defaultStarterPicks]);
      setPicksInitialized(true);
    }
  }, [agentsRuntime, picksInitialized]);
  const [addingTeammates, setAddingTeammates] = useState(false);
  const [appStates, setAppStates] = useState<Record<string, AppConnectState>>({});
  const [connectingApp, setConnectingApp] = useState<CatalogEntry | null>(null);
  const [personalLocal, setPersonalLocal] = useState(true);
  const [finishing, setFinishing] = useState(false);
  const privacy = useIntakePrivacy();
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
  // "100% Private" leads with Ollama on this device; an API key is one pick away.
  const [apiProvider, setApiProvider] = useState<OnboardingApiProviderId>("ollama");
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState(() => getOnboardingApiProviderMeta("ollama").defaultUrl);
  const [apiModel, setApiModel] = useState(() => getOnboardingApiProviderMeta("ollama").defaultModel);
  const [claudeBinaryPath, setClaudeBinaryPath] = useState("");
  const [claudeConfigDir, setClaudeConfigDir] = useState("");
  const [testingModel, setTestingModel] = useState(false);

  const connectAuth = useAccountAuth();
  const [previewProvider, setPreviewProvider] = useState<AccountSignInProvider | null>(null);
  const connectSignedIn = connectAuth?.phase === "signed_in";
  // A browser or code sign-in finishing on 1c moves on to the account's servers.
  useEffect(() => {
    if (stage !== "sign-in" || !connectSignedIn) return;
    setDirection("forward");
    setStageRaw("servers");
  }, [stage, connectSignedIn]);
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
  const thinking = stage !== "welcome" && stage !== "connect";
  useEffect(() => {
    if (!thinking) return;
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
  }, [isPreview, localSetup, thinking, store]);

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

  /** Your AI is set: on to starter teammates when `agents` is enabled, else straight to first apps. */
  const enterFirstChat = (chosen: string) => {
    setBrain(chosen);
    setStage(agentsEnabled && agentsRuntime ? "teammates" : "apps");
  };

  /** The last step: keep personal messages where the person said, then into the main room with its greeting. */
  const finishSetup = async () => {
    setFinishing(true);
    try {
      if (privacy.canSave) {
        const sources = PERSONAL_MESSAGE_SOURCES.reduce(
          (config, key) => withSourceLocalOnly(config, key, personalLocal),
          privacy.config,
        ).localOnlySources;
        const same =
          sources.length === privacy.config.localOnlySources.length && sources.every((s) => privacy.config.localOnlySources.includes(s));
        if (!same && !(await privacy.save({ localOnlySources: sources }))) {
          pushToast({
            title: "Couldn't save your privacy choice",
            description: "Personal messages stay as they were. Change it any time in Settings, Privacy.",
            tone: "warn",
          });
        }
      }
    } finally {
      setFinishing(false);
    }
    markFirstChat(brain ?? undefined);
    const liveClient = store.getState().connectionMode === "preview" ? null : store.getState().getClient();
    if (liveClient) {
      liveClient
        .seedOnboarding()
        .then((res) => {
          if (res?.seeded && res.message) {
            store.getState().appendRoomMessages(1, [res.message]);
          }
          if (res?.state && Array.isArray(res.state.steps)) {
            store.getState().setOnboardingState(res.state);
          }
        })
        .catch(() => undefined);
    }
    store.getState().navigate({ kind: "room", roomId: 1 });
  };

  /** OB5 → OB6: brings the picked teammates in when `agents` is enabled. */
  const addTeammates = async () => {
    const liveClient = store.getState().connectionMode === "preview" ? null : store.getState().getClient();
    if (liveClient && agentsRuntime && picks.length > 0) {
      setAddingTeammates(true);
      try {
        const outcome = await agentsRuntime.importStarterTeammates(picks);
        if (outcome.failed.length > 0) {
          const names = outcome.failed.map((f) => agentsRuntime.starterTeammates.find((t) => t.id === f.id)?.name ?? f.id).join(", ");
          pushToast({ title: `Couldn't add ${names} yet`, description: "Add it any time from Teammates.", tone: "warn" });
        }
      } finally {
        setAddingTeammates(false);
      }
    }
    setStage("apps");
  };

  /** OB6: Connect opens the same connect window as Apps; the browser demo just shows it connected. */
  const connectStarterApp = async (app: StarterApp) => {
    const liveClient = store.getState().connectionMode === "preview" ? null : store.getState().getClient();
    if (!liveClient) {
      setAppStates((prev) => ({ ...prev, [app.id]: "connected" }));
      return;
    }
    setAppStates((prev) => ({ ...prev, [app.id]: "connecting" }));
    try {
      const page = await liveClient.getConnectionsCatalog({ q: app.name });
      const entry = page.entries.find((e) => e.id === app.id) ?? page.entries.find((e) => e.title.toLowerCase() === app.name.toLowerCase());
      if (!entry) {
        setAppStates((prev) => ({ ...prev, [app.id]: "later" }));
        return;
      }
      setAppStates((prev) => ({ ...prev, [app.id]: entry.connected ? "connected" : "idle" }));
      if (!entry.connected) setConnectingApp(entry);
    } catch {
      setAppStates((prev) => ({ ...prev, [app.id]: "later" }));
    }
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

  const [openRow, setOpenRow] = useState<OnboardingApiProviderId | null>(null);
  const [search, setSearch] = useState("");

  const getStarted = () => {
    setStage("think");
    ensureLocal().catch(() => undefined);
  };
  const handleSetupHere = (keep: HutKeepLit) => {
    getDesktopBridge()
      .hut.setKeepLit(keep)
      .then((status) => store.getState().setHutStatus(status))
      .catch(() => undefined);
    getStarted();
  };
  const backToThink = () => setStage("think", "back");
  const backToWelcome = () => setStage("welcome", "back");

  /** AIs whose sign-in lives in Connections for now: finish setup there. */
  const openConnections = () => {
    ensureLocal()
      .then((ok) => {
        if (!ok) return;
        markFirstChat();
        store.getState().navigate({ kind: "settings", pane: "account" });
      })
      .catch(() => undefined);
  };

  const openKeyRow = (id: OnboardingApiProviderId) => {
    if (openRow === id) {
      setOpenRow(null);
      return;
    }
    pickProvider(id);
    setApiKey("");
    setOpenRow(id);
  };

  const quotaSummary = liteQuota ? summarizeEmberLiteQuota(liteQuota) : null;
  const quotaPct = liteQuota && liteQuota.limit > 0 ? Math.min(100, (liteQuota.used / liteQuota.limit) * 100) : 0;

  // ── OB1 / OB2 · Welcome: Morning or Evening, one golden button, one quiet link ────────────────────────────────
  if (stage === "welcome") {
    return <WelcomeStep windowChrome={windowChrome} onGetStarted={() => setStage("home")} onSignIn={() => setStage("connect")} />;
  }

  // ── OB3 · Where should OpenSecond live? ─────────────────────────────────────────────────────────────────────
  if (stage === "home") {
    const cloudSignedIn = connectAuth?.phase === "signed_in" && connectAuth.activeAccount != null;
    return (
      <SetupShell
        windowChrome={windowChrome}
        step={2}
        view="home"
        direction={direction}
        onBack={backToWelcome}
        onContinue={() => {
          if (home === "local") getStarted();
          else setStage(cloudSignedIn ? "servers" : "sign-in");
        }}
        note={
          home === "local" ? (
            <>
              <Icon name="lock" className="h-3.5 w-3.5" />
              Nothing leaves this computer until you choose
            </>
          ) : (
            <>
              <Icon name="lock" className="h-3.5 w-3.5" />
              Sealed end to end between your devices
            </>
          )
        }
      >
        <HomeStep choice={home} onChoose={setHome} />
      </SetupShell>
    );
  }

  // ── OB5 · Pick your first teammates (only when `agents` extension is enabled) ───────────────────────────────
  if (stage === "teammates" && agentsRuntime) {
    return (
      <SetupShell
        windowChrome={windowChrome}
        step={4}
        view="teammates"
        direction={direction}
        onBack={backToThink}
        onContinue={() => {
          addTeammates().catch(() => undefined);
        }}
        continueLoading={addingTeammates}
        note="They always ask before anything important."
      >
        <TeammatesStep
          starters={agentsRuntime.starterTeammates}
          picks={picks}
          onToggle={(id) => setPicks((prev) => (prev.includes(id) ? prev.filter((p) => p !== id) : [...prev, id]))}
        />
      </SetupShell>
    );
  }

  // ── OB6 · Plug in your first apps, private by default ──────────────────────────────────────────────────────
  if (stage === "apps" || stage === "teammates") {
    const privacyNote =
      privacy.status === "unsupported"
        ? "Your server will keep them local once it's updated."
        : privacy.status === "offline"
          ? "We'll save this when your server answers."
          : null;
    return (
      <SetupShell
        windowChrome={windowChrome}
        step={5}
        view="apps"
        direction={direction}
        onBack={() => setStage(agentsEnabled && agentsRuntime ? "teammates" : "think", "back")}
        onContinue={() => {
          finishSetup().catch(() => undefined);
        }}
        continueLabel="Finish"
        continueLoading={finishing}
        note="You can add more apps, or turn any of them local, in Apps."
      >
        <AppsStep
          states={appStates}
          onConnect={(app) => {
            connectStarterApp(app).catch(() => undefined);
          }}
          personalLocal={personalLocal}
          onPersonalLocal={setPersonalLocal}
          privacyNote={privacyNote}
        />
        {connectingApp && (
          <Suspense fallback={null}>
            <LazyConnectFlowDialog
              entry={null}
              catalogEntry={connectingApp}
              onConnected={() => {
                setAppStates((prev) => ({ ...prev, [connectingApp.id]: "connected" }));
              }}
              onClose={() => setConnectingApp(null)}
            />
          </Suspense>
        )}
      </SetupShell>
    );
  }

  // ── Connect (canvas 1b–1d): sign in and pick a server, or pair with a code ────────────────────────────────────
  if (stage === "connect" || stage === "sign-in" || stage === "servers") {
    const signedIn = connectAuth?.phase === "signed_in" && connectAuth.activeAccount != null;
    const sealed = (
      <>
        <Icon name="lock" className="h-3.5 w-3.5" />
        Sealed end to end between your devices
      </>
    );
    const unavailable = () =>
      pushToast({ title: "Signing in isn't set up in this version yet", description: "Pair with a code instead.", tone: "info" });
    const pick = (provider: AccountSignInProvider) => {
      if (isPreview) {
        setPreviewProvider(provider);
        setStage("servers");
      } else if (!connectAuth?.configured) unavailable();
      else cloudAccountApi.startPkce(undefined, provider).catch(() => undefined);
    };
    const code = () => {
      if (isPreview || connectAuth?.configured) cloudAccountApi.startDeviceGrant().catch(() => undefined);
      else unavailable();
    };
    const leaveSignIn = () => {
      if (connectAuth?.phase === "signing_in") cloudAccountApi.cancelSignIn().catch(() => undefined);
      setStage("connect", "back");
    };
    const shell = (view: Stage, onBack: () => void, note: ReactNode, body: ReactNode) => (
      <SetupShell
        windowChrome={windowChrome}
        step={1}
        view={view}
        direction={direction}
        note={note}
        onBack={onBack}
        onWelcome={backToWelcome}
      >
        {body}
      </SetupShell>
    );
    if (stage === "connect") {
      return shell(
        "connect",
        backToWelcome,
        sealed,
        <ConnectChoose
          onSignIn={() => setStage(signedIn ? "servers" : "sign-in")}
          pair={{
            url: remoteUrl,
            code: pairCodeInput,
            busy: connectingRemote,
            setUrl: setRemoteUrl,
            setCode: setPairCodeInput,
            submit: () => {
              handlePairRemote().catch(() => undefined);
            },
          }}
        />,
      );
    }
    if (stage === "sign-in") {
      return shell(
        "sign-in",
        leaveSignIn,
        <BrowserWaitNote auth={connectAuth} />,
        <ConnectSignIn auth={connectAuth} onPick={pick} onCode={code} />,
      );
    }
    const switchAccount = () => {
      setPreviewProvider(null);
      if (connectAuth?.activeAccount) cloudAccountApi.signOut(connectAuth.activeAccount.key).catch(() => undefined);
      setStage("sign-in", "back");
    };
    return shell(
      "servers",
      () => setStage("connect", "back"),
      sealed,
      isPreview && !signedIn ? (
        <ConnectServers
          email="you@example.com"
          machines={PREVIEW_SERVERS}
          initialKeep={hutStatus?.keep}
          onSwitch={switchAccount}
          onOpenPreview={() => store.getState().navigate({ kind: "room", roomId: 1 })}
          onSetupHere={handleSetupHere}
          onPairWithCode={() => setStage("connect", "back")}
          {...(previewProvider ? { provider: previewProvider } : {})}
        />
      ) : !signedIn ? (
        <ConnectSignIn auth={connectAuth} onPick={pick} onCode={code} />
      ) : (
        <ConnectServers
          email={connectAuth.activeAccount?.email ?? connectAuth.activeAccount?.accountId ?? ""}
          machines={connectAuth.machines}
          initialKeep={hutStatus?.keep}
          onSwitch={switchAccount}
          onOpened={openServerSession}
          onSetupHere={handleSetupHere}
          onPairWithCode={() => setStage("connect", "back")}
        />
      ),
    );
  }

  // ── Step 2 · every Think page shows how this computer's own setup is going ────────────────────────────────────
  const localLine =
    localSetup === "error" ? (
      <div
        data-testid="onboarding-local-error"
        className="mt-6 flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-warn-text)]"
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
    ) : localSetup === "ready" ? null : (
      <span data-testid="onboarding-local-status" className="mt-6 flex items-center gap-1.5 text-micro text-[var(--eh-text-faint)]">
        <Icon name="loader" className="h-3 w-3 animate-spin" />
        Setting up this computer…
      </span>
    );

  const thinkShell = (view: Stage, note: ReactNode, children: ReactNode) => (
    <SetupShell
      windowChrome={windowChrome}
      step={3}
      view={view}
      direction={direction}
      note={note}
      onBack={view === "think" ? () => setStage("home", "back") : backToThink}
      onWelcome={backToWelcome}
      align={view === "think" ? "top" : "tight"}
    >
      {children}
      {localLine}
    </SetupShell>
  );
  const signInNote = (
    <>
      <Icon name="lock" className="h-3.5 w-3.5" />
      Your sign-in stays on this computer. You can add more or switch any time in Connections.
    </>
  );
  const backLine = <BackLine onClick={backToThink}>Back to Claude, ChatGPT and Antigravity</BackLine>;

  // ── Claude: guided install and sign-in ─────────────────────────────────────────────────────────────────────────
  if (stage === "claude") {
    return thinkShell(
      "claude",
      signInNote,
      <div data-testid="onboarding-plan-panel" className="flex max-w-[640px] flex-col">
        {backLine}
        <SubTitle title="Use your Claude plan" text="Claude Code on this computer signs in with your Pro or Max plan." />
        <div className="mt-6">
          <ClaudeSubscriptionCard
            client={isPreview || localSetup !== "ready" ? null : store.getState().getClient()}
            endpointUrl={activeEndpointUrl}
            isPreview={isPreview}
            binaryPath={claudeBinaryPath}
            configDir={claudeConfigDir}
            onBinaryPathChange={setClaudeBinaryPath}
            onConfigDirChange={setClaudeConfigDir}
            primaryActionLabel="Continue with Claude"
            primaryActionLoading={testingModel}
            onPrimaryAction={() => {
              handleSaveClaudeSubscription().catch(() => undefined);
            }}
            onSwitchToApiKey={() => {
              setStage("other");
              if (openRow !== "anthropic") openKeyRow("anthropic");
            }}
          />
        </div>
      </div>,
    );
  }

  // ── Codex & Antigravity: guided CLI setup and sign-in ──────────────────────────────────────────────────────────
  if (stage === "codex" || stage === "antigravity") {
    const isCodex = stage === "codex";
    const engineTitle = isCodex ? "Use your ChatGPT plan" : "Use your Antigravity plan";
    const engineText = isCodex
      ? "Codex CLI on this computer signs in with your ChatGPT Plus, Pro, or Team plan."
      : "Antigravity CLI (agy) on this computer signs in with your Google AI Pro or Ultra account.";
    return thinkShell(
      stage,
      signInNote,
      <div data-testid={`onboarding-${stage}-panel`} className="flex max-w-[640px] flex-col">
        {backLine}
        <SubTitle title={engineTitle} text={engineText} />
        <div className="mt-6">
          <Suspense
            fallback={
              <div className="flex items-center gap-2 py-4 text-list text-[var(--eh-text-muted)]">
                <Icon name="loader" className="h-4 w-4 animate-spin" />
                Loading sign-in panel…
              </div>
            }
          >
            <LazyEngineSignInPanel
              engine={stage}
              client={isPreview || localSetup !== "ready" ? null : store.getState().getClient()}
              isPreview={isPreview}
              onConnected={() => enterFirstChat(isCodex ? "Codex" : "Antigravity")}
              onFallbackApiKey={() => {
                setStage("other");
                openKeyRow(isCodex ? "openai" : "gemini");
              }}
              onOpenDevices={openConnections}
            />
          </Suspense>
        </div>
      </div>,
    );
  }

  // ── Lite: the free starter AI ──────────────────────────────────────────────────────────────────────────────────
  if (stage === "lite") {
    const canStart = accountSignedIn || !accountAuth?.configured;
    return thinkShell(
      "lite",
      signInNote,
      <div data-testid="onboarding-lite-panel" className="flex max-w-[440px] flex-col">
        {backLine}
        <SubTitle
          title="Start free with OpenSecond Lite"
          text="An included starter AI, ready in seconds. You can switch any time in Connections."
        />
        <div className="mt-6 flex flex-col gap-3">
          {accountSignedIn && liteQuotaLoading && (
            <div className="flex items-center gap-2 text-caption text-[var(--eh-text-muted)]">
              <Icon name="loader" className="h-4 w-4 animate-spin" />
              <span>Checking your free allowance…</span>
            </div>
          )}
          {accountSignedIn && liteQuota && quotaSummary && (
            <div data-testid="lite-quota-card" className={PANEL}>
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
          {accountSignedIn && liteQuotaError && (
            <div className="text-caption text-[var(--eh-text-muted)]">
              Could not preview your allowance right now ({liteQuotaError}). You can still start chatting.
            </div>
          )}
          {accountSignedIn && (liteQuota?.nearingLimit || liteQuota?.exhausted) && quotaSummary?.nudge && (
            <div
              data-testid="lite-upgrade-nudge"
              className="flex flex-wrap items-center justify-between gap-2.5 rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-3 py-2.5 text-caption text-[var(--eh-warn-text)]"
            >
              <span>{quotaSummary.nudge}</span>
              <Button size="sm" variant="secondary" onClick={backToThink}>
                Use my AI plan
              </Button>
            </div>
          )}
          {!accountSignedIn && accountAuth?.configured && (
            <div data-testid="lite-signin-box" className="flex flex-col gap-3">
              <p className="text-caption text-[var(--eh-text-muted)]">
                Sign in once with your OpenSecond account to unlock the free starter AI. No API key needed.
              </p>
              <AccountSignInPanel variant="onboarding" layout="stack" onAuthChange={setAccountAuth} />
            </div>
          )}
          {canStart && (
            <Button
              variant="primary"
              size="lg"
              data-testid="onboarding-start-lite-btn"
              className="self-start"
              loading={startingLite}
              iconRight={<Icon name="arrow-right" className="ob-arrow h-[15px] w-[15px]" />}
              onClick={() => {
                handleStartWithEmberLite().catch(() => undefined);
              }}
            >
              Start free
            </Button>
          )}
        </div>
      </div>,
    );
  }

  // ── Use another AI: by plan, or by key ─────────────────────────────────────────────────────────────────────────
  if (stage === "other") {
    const q = search.trim().toLowerCase();
    const shown = OTHER_AIS.filter((ai) => !q || `${ai.title} ${ai.detail}`.toLowerCase().includes(q));
    const keyForm = (
      <div data-testid="onboarding-byo-panel" className={cn(PANEL, "ob-drawer mt-3")}>
        {selectedApiMeta.takesKey !== "no" && (
          <Input
            label={selectedApiMeta.takesKey === "optional" ? "API key (optional)" : "API key"}
            type="password"
            value={apiKey}
            onChange={(e) => setApiKey(e.target.value)}
            placeholder={`Paste your ${selectedApiMeta.label} key`}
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
            iconRight={<Icon name="arrow-right" className="ob-arrow h-[15px] w-[15px]" />}
            onClick={() => {
              handleTestAndSaveProvider().catch(() => undefined);
            }}
          >
            Save &amp; start chatting
          </Button>
        </div>
      </div>
    );
    const column = (group: OtherAi["group"], label: string) => {
      const rows = shown.filter((ai) => ai.group === group);
      return (
        <div>
          <div className="mt-[18px] mb-1 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">{label}</div>
          {rows.map((ai) => {
            const open = !isPlanRow(ai.id) && openRow === ai.id;
            return (
              <ItemRow
                key={ai.id}
                testId={`onboarding-ai-${ai.id}`}
                icon={ai.icon}
                title={ai.title}
                detail={ai.detail}
                action={
                  <Button
                    size="lg"
                    variant="secondary"
                    aria-expanded={isPlanRow(ai.id) ? undefined : open}
                    onClick={() => {
                      if (isPlanRow(ai.id)) openConnections();
                      else openKeyRow(ai.id);
                    }}
                  >
                    {ai.action}
                  </Button>
                }
              >
                {open && keyForm}
              </ItemRow>
            );
          })}
          {rows.length === 0 && (
            <p className="border-t border-[var(--eh-border-subtle)] py-3.5 text-caption text-[var(--eh-text-faint)]">No match.</p>
          )}
        </div>
      );
    };
    return thinkShell(
      "other",
      "Same list as Connections › AI assistants & agents",
      <div data-testid="onboarding-step-other" className="flex flex-col">
        {backLine}
        <SubTitle title="Use another AI" text="Pick any one to start. You can add more later in Connections." />
        <label className="mt-[22px] flex h-[42px] items-center gap-2.5 rounded-[var(--eh-radius-pill)] border border-[var(--eh-border)] px-4 text-list text-[var(--eh-text-faint)] focus-within:border-[var(--eh-border-heavy)]">
          <Icon name="search" className="h-[15px] w-[15px]" />
          <input
            data-testid="onboarding-ai-search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={`Search ${OTHER_AIS.length} AIs`}
            aria-label="Search AIs"
            className="min-w-0 flex-1 bg-transparent text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
          />
        </label>
        <div className="mt-3 grid gap-x-9 md:grid-cols-2">
          {column("plan", "With a plan you pay for")}
          {column("key", "With an API key, pay as you go")}
        </div>
      </div>,
    );
  }

  // ── Step 2: Which AI do you already use? ──────────────────────────────────────────────────────────────────────
  const claudeFound = claudeReady;
  const claudeHint =
    detected === undefined ? (
      <span data-testid="onboarding-probing" className="flex items-center gap-1.5">
        <Icon name="loader" className="h-3 w-3 animate-spin" />
        Checking this computer…
      </span>
    ) : claudeFound ? (
      <>
        <Icon name="check" className="h-[13px] w-[13px] text-[var(--eh-success)]" />
        Found, signed in
      </>
    ) : undefined;
  const claudeNote = claudeFound
    ? detected?.email
      ? `Signed in on this computer as ${detected.email}. One click adds it, no browser needed.`
      : "Signed in on this computer. One click adds it, no browser needed."
    : "Uses Claude Code on this computer. We'll guide you through installing it and signing in.";
  const claudePlans =
    claudeFound && detected?.subscription ? `${detected.subscription[0]!.toUpperCase()}${detected.subscription.slice(1)}` : "Pro or Max";

  return thinkShell(
    "think",
    signInNote,
    <div data-testid="onboarding-step-ai" className="flex flex-col">
      <h1 className="text-hero font-semibold tracking-[-0.035em]">
        Use an AI plan you <Accent>already pay for.</Accent>
      </h1>
      <p className="mt-2.5 max-w-[760px] text-body-lg text-[var(--eh-text-faint)]">
        No second bill. Sign in with the plan you have and OpenSecond thinks with it. No API keys needed.
      </p>
      <section className="mt-7 grid gap-4 md:grid-cols-3">
        <PlanCard
          testId="onboarding-plan-claude"
          logo={<LogoTile src={claudeLogo} />}
          name="Claude"
          plans={claudePlans}
          note={<span data-testid={claudeFound ? "onboarding-detected-title" : undefined}>{claudeNote}</span>}
          detected={claudeFound}
          hint={claudeHint}
          action={
            claudeFound ? (
              <Button
                variant="primary"
                size="lg"
                data-testid="onboarding-use-claude-code"
                loading={testingModel}
                iconRight={<Icon name="arrow-right" className="ob-arrow h-[15px] w-[15px]" />}
                onClick={() => {
                  handleSaveClaudeSubscription().catch(() => undefined);
                }}
              >
                Use this account
              </Button>
            ) : (
              <Button variant="secondary" size="lg" data-testid="onboarding-choice-claude" onClick={() => setStage("claude")}>
                Continue with Claude
              </Button>
            )
          }
        />
        <PlanCard
          testId="onboarding-plan-chatgpt"
          logo={<LogoTile src={openaiLogo} mono />}
          name="ChatGPT"
          plans="Plus, Pro or Team"
          note="Sign in on OpenAI's page. Works with Codex too."
          action={
            <Button
              variant="secondary"
              size="lg"
              data-testid="onboarding-choice-chatgpt"
              onClick={() => {
                setStage("codex");
                ensureLocal().catch(() => undefined);
              }}
            >
              Continue with ChatGPT
            </Button>
          }
        />
        <PlanCard
          testId="onboarding-plan-antigravity"
          logo={<LogoTile src={geminiLogo} />}
          name="Gemini"
          plans="Google AI Pro or Ultra"
          note="Signs in through Antigravity, Google's agent, with your Google account."
          action={
            <Button
              variant="secondary"
              size="lg"
              data-testid="onboarding-choice-antigravity"
              onClick={() => {
                setStage("antigravity");
                ensureLocal().catch(() => undefined);
              }}
            >
              Continue with Gemini
            </Button>
          }
        />
      </section>
      <p className="mt-[26px] flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-list text-[var(--eh-text-faint)]">
        Something else?
        <button type="button" data-testid="onboarding-choice-lite" className={MORE_LINK} onClick={() => setStage("lite")}>
          Start free with OpenSecond Lite
        </button>
        <i className="text-[var(--eh-border-heavy)] not-italic">·</i>
        <button
          type="button"
          data-testid="onboarding-choice-ollama"
          className={MORE_LINK}
          onClick={() => {
            setStage("other");
            if (openRow !== "ollama") openKeyRow("ollama");
          }}
        >
          Run it on this computer with Ollama
        </button>
        <i className="text-[var(--eh-border-heavy)] not-italic">·</i>
        <button type="button" data-testid="onboarding-choice-other" className={MORE_LINK} onClick={() => setStage("other")}>
          Use another AI or an API key
        </button>
      </p>
    </div>,
  );
}
