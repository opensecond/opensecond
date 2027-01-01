import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type {
  ChromePairing,
  ChromeProfile,
  EnvironmentsPage,
  MacStatus,
  RunnerCode,
  RunnerRow,
  SetupPage,
  SwitchPage,
  WhatsAppState,
} from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Checkbox,
  EmptyState,
  Icon,
  Input,
  SegmentedControl,
  Switch,
  cn,
  useToast,
} from "@/design-system/index.ts";
import { AddHutDialog } from "@/features/huts/AddHutDialog.tsx";
import {
  PREVIEW_CHROME,
  PREVIEW_ENVIRONMENTS,
  PREVIEW_RUNNERS,
  PREVIEW_SETUP,
  PREVIEW_SWITCHES,
  PREVIEW_WHATSAPP,
} from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
const LazyExternalPluginsPanel = lazy(() => import("@/plugins/external/ExternalPluginsPanel.tsx"));
const LazyWakeSettingsPanel = lazy(() => import("@/plugins/wake/WakeSettingsPanel.tsx"));
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { CALENDAR_PAGE_ROUTE_ID, isCalendarPluginEnabled, navigateToCalendarRoute } from "@/plugins/calendar/index.ts";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import {
  buildConnectionsHubItems,
  buildGmailConnectPrompt,
  buildGmailOAuthClientPrompt,
  buildSlackSecretNames,
  buildSlackSecretPrompt,
  gmailNeedsOAuthClient,
  sanitizeSlug,
  type ConnectionHubItem,
  type ConnectionId,
} from "./connectionsCatalog.ts";
import { McpPluginSetupModal } from "./McpPluginSetupModal.tsx";
import {
  MCP_PLUGIN_CATALOG,
  filterConnectionsByQuery,
  filterMcpPluginsByQuery,
  findMcpCatalogEntry,
  isCanonicalBuiltinId,
  isCanonicalMcpPluginId,
  normalizePluginId,
  resolveMcpPluginLiveState,
  type McpPluginCatalogEntry,
  type PluginCategoryFilter,
} from "./pluginsCatalog.ts";
import { WhatsAppSetupModal } from "./WhatsAppSetupModal.tsx";

const EMPTY_ENVS_PAGE: EnvironmentsPage = { at: "", summary: { ok: 0, warn: 0, down: 0 }, groups: [] };
const EMPTY_SWITCHES_PAGE: SwitchPage = { at: "", account: null, live: false, mcp: [], skills: [], note: null };

function CopyableCommand({ label, value }: { label: string; value: string }) {
  const { pushToast } = useToast();
  const [copied, setCopied] = useState(false);

  const copy = () => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(value).catch(() => undefined);
    }
    setCopied(true);
    pushToast({ title: `Copied ${label}`, tone: "info" });
    window.setTimeout(() => setCopied(false), 1500);
  };

  return (
    <div className="flex flex-col gap-1">
      <div className="text-caption font-medium text-[var(--eh-text-muted)]">{label}</div>
      <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-1.5">
        <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-caption text-[var(--eh-text)] select-all">
          {value}
        </code>
        <Button
          size="sm"
          variant="ghost"
          iconLeft={
            copied ? <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" /> : <Icon name="copy" className="h-3.5 w-3.5" />
          }
          onClick={copy}
        >
          {copied ? "Copied" : "Copy"}
        </Button>
      </div>
    </div>
  );
}

export interface SettingsConnectionsPaneProps {
  initialPluginId?: string;
}

/** Settings pane: Searchable Plugins & Connections hub, 1-click WhatsApp QR modal, curated MCP catalog, and Environment Health. */
export function SettingsConnectionsPane({ initialPluginId }: SettingsConnectionsPaneProps = {}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const bridge = useMemo(() => getDesktopBridge(), []);
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const primaryUrl = useWorkspace((s) => s.primaryUrl);
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const deepLinkSeq = useWorkspace((s) => s.deepLinkSeq);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const calendarEnabled = useMemo(() => {
    void kernelVersion;
    return isCalendarPluginEnabled();
  }, [kernelVersion]);
  const isPreview = connectionMode === "preview";

  const hubBaseUrl = (activeUrl ?? primaryUrl ?? hutStatus?.url ?? "http://127.0.0.1:18990").replace(/\/+$/, "");

  const [setupPage, setSetupPage] = useState<SetupPage | null>(() => (isPreview ? PREVIEW_SETUP : null));
  const [envPage, setEnvPage] = useState<EnvironmentsPage>(() => (isPreview ? PREVIEW_ENVIRONMENTS : EMPTY_ENVS_PAGE));
  const [switches, setSwitches] = useState<SwitchPage>(() => (isPreview ? PREVIEW_SWITCHES : EMPTY_SWITCHES_PAGE));
  const [runners, setRunners] = useState<readonly RunnerRow[]>(() => (isPreview ? PREVIEW_RUNNERS : []));
  const [whatsapp, setWhatsapp] = useState<WhatsAppState | null>(() => (isPreview ? PREVIEW_WHATSAPP : null));
  const [macStatus, setMacStatus] = useState<MacStatus | null>(() => (isPreview ? { online: true, locked: false, idle: 12 } : null));
  const [chromeProfiles, setChromeProfiles] = useState<ChromeProfile[]>(() => [...(state?.chrome ?? (isPreview ? PREVIEW_CHROME : []))]);
  const [chromePairings, setChromePairings] = useState<ChromePairing[]>(() => [...(state?.chromePairing ?? [])]);

  const [refreshing, setRefreshing] = useState(false);
  const [checkingId, setCheckingId] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<ConnectionId | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [category, setCategory] = useState<PluginCategoryFilter>("all");
  const [waModalOpen, setWaModalOpen] = useState(false);
  const [selectedMcpPlugin, setSelectedMcpPlugin] = useState<McpPluginCatalogEntry | null>(null);
  const [highlightedPluginId, setHighlightedPluginId] = useState<string | null>(null);
  const [unknownDeepLinkId, setUnknownDeepLinkId] = useState<string | null>(null);
  const handledFocusRef = useRef<string | null>(null);
  const pluginRowRefs = useRef<Record<string, HTMLDivElement | null>>({});

  // Gmail state
  const [gmailAccount, setGmailAccount] = useState("personal");
  const [gmailEmail, setGmailEmail] = useState("");
  const [sendingGmailPrompt, setSendingGmailPrompt] = useState(false);
  const [gmailPromptSent, setGmailPromptSent] = useState<string | null>(null);

  // Slack state
  const [slackWorkspace, setSlackWorkspace] = useState("workspace");
  const [slackSocketMode, setSlackSocketMode] = useState(true);
  const [sendingSlackPrompt, setSendingSlackPrompt] = useState(false);
  const [slackPromptSent, setSlackPromptSent] = useState<string | null>(null);

  // Calendar state
  const [calendarCount, setCalendarCount] = useState<number | null>(null);
  const [calendarNote, setCalendarNote] = useState<string | null>(null);
  const [checkingCalendar, setCheckingCalendar] = useState(false);

  // Chrome quick-pair state
  const [chromeLabel, setChromeLabel] = useState("Main Chrome");
  const [pairingChrome, setPairingChrome] = useState(false);

  // Mac helper state
  const [checkingMac, setCheckingMac] = useState(false);
  const [lockingMac, setLockingMac] = useState(false);

  // Runner pairing state
  const [runnerCode, setRunnerCode] = useState<RunnerCode | null>(null);
  const [creatingRunnerCode, setCreatingRunnerCode] = useState(false);
  const [addRunnerOpen, setAddRunnerOpen] = useState(false);

  useEffect(() => {
    if (state?.chrome) setChromeProfiles([...state.chrome]);
    if (state?.chromePairing) setChromePairings([...state.chromePairing]);
  }, [state?.chrome, state?.chromePairing]);

  const loadAll = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setSetupPage(isPreview ? PREVIEW_SETUP : null);
      setEnvPage(isPreview ? PREVIEW_ENVIRONMENTS : EMPTY_ENVS_PAGE);
      setSwitches(isPreview ? PREVIEW_SWITCHES : EMPTY_SWITCHES_PAGE);
      setRunners(isPreview ? PREVIEW_RUNNERS : []);
      setWhatsapp(isPreview ? PREVIEW_WHATSAPP : null);
      setMacStatus(isPreview ? { online: true, locked: false, idle: 12 } : null);
      return;
    }
    setRefreshing(true);
    try {
      const [setupRes, envRes, switchRes, runnersRes, waRes, macRes] = await Promise.allSettled([
        client.getSetup(),
        client.getEnvironments(),
        client.getSwitches(),
        client.listRunners(),
        client.getWhatsApp(),
        client.getMacStatus(),
      ]);
      if (setupRes.status === "fulfilled") setSetupPage(setupRes.value);
      if (envRes.status === "fulfilled") setEnvPage(envRes.value);
      if (switchRes.status === "fulfilled") setSwitches(switchRes.value);
      if (runnersRes.status === "fulfilled") setRunners(runnersRes.value.runners ?? []);
      if (waRes.status === "fulfilled") setWhatsapp(waRes.value);
      if (macRes.status === "fulfilled") setMacStatus(macRes.value);
    } finally {
      setRefreshing(false);
    }
  }, [isPreview, store]);

  useEffect(() => {
    loadAll().catch(() => undefined);
  }, [loadAll]);

  const hubItems = useMemo(
    () =>
      buildConnectionsHubItems({
        setupPage,
        envPage,
        switches,
        runners,
        chromeProfiles,
        whatsapp,
        macStatus,
        calendarCount,
        calendarNote,
      }),
    [calendarCount, calendarNote, chromeProfiles, envPage, macStatus, runners, setupPage, switches, whatsapp],
  );

  const connectedCount = useMemo(() => hubItems.filter((item) => item.status === "connected").length, [hubItems]);
  const hasQuery = searchQuery.trim().length > 0;
  const showBuiltins = category !== "mcp";
  const showMcp = category !== "builtin";
  const filteredBuiltins = useMemo(
    () => (showBuiltins ? filterConnectionsByQuery(hubItems, searchQuery) : []),
    [hubItems, searchQuery, showBuiltins],
  );
  const messagingItems = useMemo(() => filteredBuiltins.filter((item) => item.group === "messaging"), [filteredBuiltins]);
  const toolItems = useMemo(() => filteredBuiltins.filter((item) => item.group === "tools"), [filteredBuiltins]);
  const filteredMcpPlugins = useMemo(
    () => (showMcp ? filterMcpPluginsByQuery(MCP_PLUGIN_CATALOG, searchQuery) : []),
    [searchQuery, showMcp],
  );

  useEffect(() => {
    const normalized = normalizePluginId(initialPluginId);
    if (!normalized) return;
    const token = `${normalized}:${deepLinkSeq}`;
    if (handledFocusRef.current === token) return;
    handledFocusRef.current = token;

    setSearchQuery("");
    setCategory("all");
    setUnknownDeepLinkId(null);

    if (normalized === "whatsapp") {
      setHighlightedPluginId("whatsapp");
      setExpandedId(null);
      setSelectedMcpPlugin(null);
      setWaModalOpen(true);
    } else if (isCanonicalMcpPluginId(normalized)) {
      const entry = findMcpCatalogEntry(normalized) ?? null;
      setHighlightedPluginId(normalized);
      setExpandedId(null);
      setWaModalOpen(false);
      setSelectedMcpPlugin(entry);
    } else if (isCanonicalBuiltinId(normalized) || normalized === "mcp") {
      setHighlightedPluginId(normalized);
      setWaModalOpen(false);
      setSelectedMcpPlugin(null);
      setExpandedId(normalized);
    } else {
      setHighlightedPluginId(null);
      setWaModalOpen(false);
      setSelectedMcpPlugin(null);
      setSearchQuery(normalized);
      setUnknownDeepLinkId(normalized);
    }

    const timer = window.setTimeout(() => {
      pluginRowRefs.current[normalized]?.scrollIntoView?.({ block: "nearest" });
    }, 0);
    return () => window.clearTimeout(timer);
  }, [deepLinkSeq, initialPluginId]);

  const gmailSetupDetail = setupPage?.items.find((i) => i.id === "gmail")?.detail ?? null;
  const waSetupState = setupPage?.items.find((i) => i.id === "whatsapp")?.state ?? null;

  const copyText = (value: string, label: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(value).catch(() => undefined);
    }
    pushToast({ title: `Copied ${label}`, tone: "info" });
  };

  const handleSendSetupPrompt = async (prompt: string, kind: "gmail" | "slack", description: string) => {
    const setBusy = kind === "gmail" ? setSendingGmailPrompt : setSendingSlackPrompt;
    const setSent = kind === "gmail" ? setGmailPromptSent : setSlackPromptSent;
    setBusy(true);
    try {
      await store.getState().sendPrompt(1, prompt);
      setSent(description);
      pushToast({ title: "Setup request sent to Main chat", description, tone: "success" });
    } catch (err) {
      pushToast({
        title: "Could not start setup in chat",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setBusy(false);
    }
  };

  const handleToggleSwitch = async (kind: "mcp" | "skill", name: string, on: boolean) => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setSwitches((prev) => ({
        ...prev,
        mcp: kind === "mcp" ? prev.mcp.map((m) => (m.name === name ? { ...m, on, state: on ? "connected" : "off" } : m)) : prev.mcp,
        skills: kind === "skill" ? prev.skills.map((s) => (s.name === name ? { ...s, on } : s)) : prev.skills,
      }));
      return;
    }
    const next = await client.setSwitch({ kind, name, on });
    setSwitches(next);
  };

  const handleReconnect = async (name: string) => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setSwitches((prev) => ({
        ...prev,
        mcp: prev.mcp.map((m) => (m.name === name ? { ...m, state: "connected", error: null, on: true } : m)),
      }));
      pushToast({ title: `Reconnected ${name}`, tone: "success" });
      return;
    }
    const next = await client.setSwitch({ kind: "reconnect", name });
    setSwitches(next);
  };

  const handleCheckEnv = async (id: string, kind = "check") => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      pushToast({ title: `Checked ${id} connection health`, tone: "info" });
      return;
    }
    setCheckingId(id);
    try {
      const next = await client.checkEnvironment(id, kind);
      setEnvPage(next);
    } catch (err) {
      pushToast({ title: "Connection health check failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setCheckingId(null);
    }
  };

  const handleCheckCalendar = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setCalendarCount(5);
      setCalendarNote(null);
      pushToast({ title: "Calendar sync healthy (5 events)", tone: "info" });
      return;
    }
    setCheckingCalendar(true);
    try {
      const today = new Date();
      const plus7 = new Date(Date.now() + 7 * 86_400_000);
      const fmt = (d: Date) => d.toISOString().slice(0, 10);
      const page = await client.getCalendar(fmt(today), fmt(plus7));
      setCalendarCount(page.events.length);
      setCalendarNote(page.note ?? null);
      pushToast({
        title: page.note ? "Calendar using cached events" : `Calendar synced (${page.events.length} events in next 7 days)`,
        description: page.note ?? undefined,
        tone: page.note ? "warn" : "success",
      });
    } catch (err) {
      pushToast({ title: "Calendar check failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setCheckingCalendar(false);
    }
  };

  const handleQuickPairChrome = async () => {
    const label = chromeLabel.trim() || "Main Chrome";
    const client = store.getState().getClient();
    if (!client || isPreview) {
      const code = "CHRM-4821";
      setChromePairings((prev) => [
        {
          code,
          link: `${hubBaseUrl}/chrome/pair#${code}`,
          label,
          name: sanitizeSlug(label, true) || "main-chrome",
          device: null,
          until: new Date(Date.now() + 10 * 60_000).toISOString(),
          paired: false,
        },
        ...prev,
      ]);
      pushToast({ title: `Created Chrome pairing link for ${label}`, tone: "success" });
      return;
    }
    setPairingChrome(true);
    try {
      const res = await client.chromeAction({ kind: "add", label });
      if (res.chrome) setChromeProfiles(res.chrome);
      if (res.chromePairing) {
        setChromePairings(res.chromePairing);
      } else if (res.pairing) {
        setChromePairings((prev) => [res.pairing!, ...prev]);
      }
      await store.getState().refreshRoomState();
      pushToast({ title: `Created Chrome pairing link for ${label}`, tone: "success" });
    } catch (err) {
      pushToast({ title: "Chrome pairing failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setPairingChrome(false);
    }
  };

  const handleCheckMac = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setMacStatus({ online: true, locked: false, idle: 4 });
      pushToast({ title: "Mac Helper (Hands) is online", tone: "success" });
      return;
    }
    setCheckingMac(true);
    try {
      const next = await client.getMacStatus();
      setMacStatus(next);
      await loadAll();
      pushToast({
        title: next.online ? "Mac Helper (Hands) is online" : "Mac Helper (Hands) is offline",
        tone: next.online ? "success" : "warn",
      });
    } catch (err) {
      pushToast({ title: "Mac Helper check failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setCheckingMac(false);
    }
  };

  const handleLockMac = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      pushToast({ title: "Lock Mac screen triggered (preview)", tone: "info" });
      return;
    }
    setLockingMac(true);
    try {
      await client.lockMac();
      await handleCheckMac();
      pushToast({ title: "Mac screen locked", tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not lock Mac screen", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setLockingMac(false);
    }
  };

  const handleGenerateRunnerCode = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setRunnerCode({
        code: "PAIR-9241",
        expiresAt: new Date(Date.now() + 10 * 60_000).toISOString(),
        server: hubBaseUrl,
        reachable: true,
        install: {
          command: `opensecond-runner pair --server ${hubBaseUrl} --code PAIR-9241`,
          shell: "curl -fsSL https://opensecond.ai/install.sh | sh && opensecond-runner pair --code PAIR-9241",
          powershell: "irm https://opensecond.ai/install.ps1 | iex; opensecond-runner pair --code PAIR-9241",
        },
      });
      return;
    }
    setCreatingRunnerCode(true);
    try {
      const code = await client.createRunnerCode(null);
      setRunnerCode(code);
    } catch (err) {
      pushToast({ title: "Could not create Runner code", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setCreatingRunnerCode(false);
    }
  };

  const renderConnectionPanel = (item: ConnectionHubItem) => {
    switch (item.id) {
      case "gmail": {
        const needsClient = gmailNeedsOAuthClient(gmailSetupDetail);
        const callbackUrl = `${hubBaseUrl}/gmail/callback`;
        return (
          <div className="flex flex-col gap-3">
            <CopyableCommand label="Google OAuth callback URL" value={callbackUrl} />
            {needsClient && (
              <div
                data-testid="gmail-oauth-client-step"
                className="flex flex-col gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] p-3"
              >
                <div className="text-caption font-semibold text-[var(--eh-text)]">
                  Step 1: Save Google OAuth Client credentials on your Home
                </div>
                <p className="text-caption text-[var(--eh-text-muted)]">
                  This Home needs <code className="font-mono">gmail-client-id</code> and{" "}
                  <code className="font-mono">gmail-client-secret</code> saved privately before OAuth sign-in can start.
                </p>
                <div>
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={sendingGmailPrompt}
                    onClick={() => {
                      handleSendSetupPrompt(
                        buildGmailOAuthClientPrompt(),
                        "gmail",
                        "One-time secret form requested in Main chat for Google OAuth credentials.",
                      ).catch(() => undefined);
                    }}
                  >
                    Create OAuth secret form in chat
                  </Button>
                </div>
              </div>
            )}
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <Input
                label="Account label (lowercase)"
                inputSize="sm"
                monospace
                value={gmailAccount}
                onChange={(e) => setGmailAccount(e.target.value)}
                placeholder="personal"
              />
              <Input
                label="Gmail address (optional check)"
                inputSize="sm"
                value={gmailEmail}
                onChange={(e) => setGmailEmail(e.target.value)}
                placeholder="you@example.com"
              />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                loading={sendingGmailPrompt}
                iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleSendSetupPrompt(
                    buildGmailConnectPrompt(gmailAccount, gmailEmail),
                    "gmail",
                    "Requested a one-time read-only Gmail OAuth link in Main chat.",
                  ).catch(() => undefined);
                }}
              >
                Start Google OAuth sign-in
              </Button>
              <Button
                size="sm"
                variant="ghost"
                loading={refreshing}
                onClick={() => {
                  loadAll().catch(() => undefined);
                }}
              >
                Re-check status
              </Button>
            </div>
            {gmailPromptSent && (
              <div
                data-testid="gmail-prompt-sent"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] bg-[var(--eh-success-soft)] px-3 py-2 text-caption text-[var(--eh-success-text)]"
              >
                <span>{gmailPromptSent}</span>
                <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "room", roomId: 1 })}>
                  Open Main chat
                </Button>
              </div>
            )}
          </div>
        );
      }

      case "slack": {
        const secretNames = buildSlackSecretNames(slackWorkspace, slackSocketMode);
        return (
          <div className="flex flex-col gap-3">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <Input
                label="Workspace slug"
                inputSize="sm"
                monospace
                value={slackWorkspace}
                onChange={(e) => setSlackWorkspace(e.target.value)}
                placeholder="acme"
              />
              <div className="flex items-end pb-1">
                <Checkbox
                  checked={slackSocketMode}
                  onCheckedChange={setSlackSocketMode}
                  label="Include Socket Mode app token"
                  description="Adds slack-<workspace>-app for real-time DMs and mentions."
                />
              </div>
            </div>
            <CopyableCommand label="Secrets saved privately on your Home (never in chat)" value={secretNames.join(", ")} />
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                loading={sendingSlackPrompt}
                iconLeft={<Icon name="shield-check" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleSendSetupPrompt(
                    buildSlackSecretPrompt(slackWorkspace, slackSocketMode),
                    "slack",
                    `Requested a one-time secret page for ${secretNames.join(", ")} in Main chat.`,
                  ).catch(() => undefined);
                }}
              >
                Open one-time token form in chat
              </Button>
              <Button
                size="sm"
                variant="ghost"
                loading={refreshing}
                onClick={() => {
                  loadAll().catch(() => undefined);
                }}
              >
                Re-check status
              </Button>
            </div>
            {slackPromptSent && (
              <div
                data-testid="slack-prompt-sent"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] bg-[var(--eh-success-soft)] px-3 py-2 text-caption text-[var(--eh-success-text)]"
              >
                <span>{slackPromptSent}</span>
                <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "room", roomId: 1 })}>
                  Open Main chat
                </Button>
              </div>
            )}
          </div>
        );
      }

      case "whatsapp":
        return null;

      case "calendar":
        return (
          <div className="flex flex-col gap-3">
            <p className="text-caption text-[var(--eh-text-muted)]">
              Calendar syncs macOS Calendars &amp; Reminders via OpenSecond Hands alongside your workspace deadlines and check-ins.
            </p>
            <div className="flex flex-wrap items-center gap-2">
              {calendarEnabled && (
                <Button
                  size="sm"
                  variant="primary"
                  iconLeft={<Icon name="calendar" className="h-3.5 w-3.5" />}
                  onClick={() => navigateToCalendarRoute(store.getState().navigate, CALENDAR_PAGE_ROUTE_ID)}
                >
                  Open Calendar
                </Button>
              )}
              <Button
                size="sm"
                variant="secondary"
                loading={checkingCalendar}
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleCheckCalendar().catch(() => undefined);
                }}
              >
                Check calendar sync
              </Button>
              {!macStatus?.online && (
                <Button size="sm" variant="ghost" onClick={() => setExpandedId("mac")}>
                  Set up Mac Helper
                </Button>
              )}
            </div>
          </div>
        );

      case "chrome":
        return (
          <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-[180px] flex-1">
                <Input
                  label="Browser profile label"
                  inputSize="sm"
                  value={chromeLabel}
                  onChange={(e) => setChromeLabel(e.target.value)}
                  placeholder="Work Chrome"
                />
              </div>
              <Button
                size="sm"
                variant="primary"
                loading={pairingChrome}
                iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleQuickPairChrome().catch(() => undefined);
                }}
              >
                Generate pairing link
              </Button>
            </div>

            {chromePairings.length > 0 && (
              <div className="flex flex-col gap-2" data-testid="chrome-hub-pairings">
                {chromePairings.map((pair) => (
                  <div
                    key={pair.code}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="text-caption font-semibold text-[var(--eh-text)]">
                        {pair.label} · <span className="font-mono">{pair.code}</span>
                      </div>
                      <div className="truncate font-mono text-caption text-[var(--eh-text-muted)]">{pair.link}</div>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <Button
                        size="sm"
                        variant="secondary"
                        iconLeft={<Icon name="external-link" className="h-3 w-3" />}
                        onClick={() => {
                          bridge.shell.openExternal(pair.link).catch(() => undefined);
                        }}
                      >
                        Open in Chrome
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => copyText(pair.link, "Chrome pairing link")}>
                        Copy
                      </Button>
                    </div>
                  </div>
                ))}
              </div>
            )}

            {chromeProfiles.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {chromeProfiles.map((prof) => (
                  <Badge key={prof.id} tone={prof.connected ? "success" : "neutral"} dot>
                    {prof.label} ({prof.connected ? "Online" : "Offline"})
                  </Badge>
                ))}
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}>
                Manage Chrome Profiles
              </Button>
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                onClick={() => {
                  bridge.shell.openExternal(`${hubBaseUrl}/chrome/opensecond-extension.zip`).catch(() => undefined);
                }}
              >
                Download extension zip
              </Button>
            </div>
          </div>
        );

      case "mac":
        return (
          <div className="flex flex-col gap-3">
            {macStatus?.online ? (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2.5">
                <div className="text-caption text-[var(--eh-text)]">
                  Mac Helper (Hands) is online · {macStatus.locked ? "Screen locked" : "Screen unlocked"}
                  {typeof macStatus.idle === "number" ? ` · idle ${Math.round(macStatus.idle)}s` : ""}
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={checkingMac}
                    onClick={() => {
                      handleCheckMac().catch(() => undefined);
                    }}
                  >
                    Check health
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    loading={lockingMac}
                    iconLeft={<Icon name="lock" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleLockMac().catch(() => undefined);
                    }}
                  >
                    Lock Mac screen
                  </Button>
                </div>
              </div>
            ) : (
              <>
                <p className="text-caption text-[var(--eh-text-muted)]">
                  Install <strong>OpenSecond Hands</strong> on your Mac, grant Accessibility &amp; Screen Recording permissions in macOS
                  System Settings, and configure your Home with the helper URL and bearer token:
                </p>
                <CopyableCommand label="1. Bundle Mac Helper from repository" value="cargo xtask bundle-hands" />
                <CopyableCommand
                  label="2. Point your Home at your Mac Helper"
                  value="OPENSECOND_MAC_HELPER_URL=http://127.0.0.1:18992 OPENSECOND_MAC_HELPER_TOKEN_FILE=~/.config/opensecond/hands-token"
                />
                <div>
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={checkingMac}
                    iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleCheckMac().catch(() => undefined);
                    }}
                  >
                    Check Mac Helper health
                  </Button>
                </div>
              </>
            )}
          </div>
        );

      case "runners":
        return (
          <div className="flex flex-col gap-3">
            {runners.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {runners.map((runner) => (
                  <Badge key={runner.name} tone={runner.connected ? "success" : "neutral"} dot>
                    {runner.place ?? runner.name} ({runner.platform ?? "runner"})
                  </Badge>
                ))}
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                loading={creatingRunnerCode}
                iconLeft={<Icon name="terminal" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleGenerateRunnerCode().catch(() => undefined);
                }}
              >
                Generate Runner install command
              </Button>
              <Button size="sm" variant="secondary" onClick={() => setAddRunnerOpen(true)}>
                Open live pairing wizard
              </Button>
              <Button size="sm" variant="ghost" onClick={() => store.getState().navigate({ kind: "machines" })}>
                Open Machines
              </Button>
            </div>

            {runnerCode && (
              <div className="flex flex-col gap-2" data-testid="runner-install-snippets">
                <CopyableCommand label={`1. If runner binary is installed (code ${runnerCode.code})`} value={runnerCode.install.command} />
                <CopyableCommand label="2. Install & pair on macOS / Linux" value={runnerCode.install.shell} />
                <CopyableCommand label="3. Install & pair on Windows PowerShell" value={runnerCode.install.powershell} />
              </div>
            )}
          </div>
        );

      case "mcp": {
        const failedServers = switches.mcp.filter((m) => m.state === "failed" || m.state === "needs-auth");
        return (
          <div className="flex flex-col gap-2.5">
            <p className="text-caption text-[var(--eh-text-muted)]">
              MCP tool servers run on your Home and propagate toggle states to connected Runner/Worker machines. Use the switches in the{" "}
              <strong>MCP Servers</strong> section below to enable, disable, or reconnect any server.
            </p>
            {failedServers.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                {failedServers.map((srv) => (
                  <Button
                    key={srv.name}
                    size="sm"
                    variant="secondary"
                    iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleReconnect(srv.name).catch(() => undefined);
                    }}
                  >
                    Reconnect {srv.name}
                  </Button>
                ))}
              </div>
            )}
          </div>
        );
      }
    }
  };

  const renderHubGroup = (title: string, subtitle: string, items: readonly ConnectionHubItem[]) => {
    if (items.length === 0) return null;
    return (
      <Card>
        <CardBody className="flex flex-col gap-2.5 py-3.5">
          <div>
            <div className="text-list font-semibold text-[var(--eh-text)]">{title}</div>
            <div className="text-caption text-[var(--eh-text-muted)]">{subtitle}</div>
          </div>
          <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
            {items.map((item) => {
              const isWhatsApp = item.id === "whatsapp";
              const isExpanded = !isWhatsApp && expandedId === item.id;
              const isHighlighted = highlightedPluginId === item.id;
              return (
                <div
                  key={item.id}
                  ref={(el) => {
                    pluginRowRefs.current[item.id] = el;
                  }}
                  data-testid={`connection-row-${item.id}`}
                  className={cn(
                    "flex flex-col gap-3 py-3 first:pt-1 last:pb-1",
                    isHighlighted && "rounded-[var(--eh-radius-md)] bg-[var(--eh-selected-bg)]/35 px-2.5 ring-2 ring-[var(--eh-text)]/45",
                  )}
                >
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="flex min-w-0 flex-1 items-start gap-2.5">
                      <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]">
                        <Icon name={item.icon} className="h-4 w-4" />
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-list font-semibold text-[var(--eh-text)]">{item.name}</span>
                          <Badge data-testid={`connection-status-${item.id}`} tone={item.badgeTone} dot>
                            {item.statusLabel}
                          </Badge>
                          <Badge tone="neutral">Built-in · Zero install</Badge>
                        </div>
                        <div className="mt-0.5 text-caption text-[var(--eh-text)]">{item.unlocks}</div>
                        <div
                          className={cn(
                            "mt-0.5 text-caption",
                            item.errorText ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text-muted)]",
                          )}
                        >
                          {item.detail}
                        </div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      {item.id === "chrome" && (
                        <Button
                          size="sm"
                          variant="ghost"
                          data-testid="connection-chrome-profiles-link"
                          onClick={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}
                        >
                          Profiles ({chromeProfiles.length})
                        </Button>
                      )}
                      {isWhatsApp ? (
                        <Button
                          size="sm"
                          variant={item.status !== "connected" ? "primary" : "secondary"}
                          data-testid="connection-action-whatsapp"
                          aria-haspopup="dialog"
                          iconRight={<Icon name="arrow-right" className="h-3.5 w-3.5" />}
                          onClick={() => setWaModalOpen(true)}
                        >
                          {item.status === "connected" ? "Manage" : "Connect WhatsApp (Scan QR)"}
                        </Button>
                      ) : (
                        <Button
                          size="sm"
                          variant={item.status === "needs_setup" ? "primary" : "secondary"}
                          data-testid={`connection-action-${item.id}`}
                          aria-expanded={isExpanded}
                          iconRight={<Icon name={isExpanded ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" />}
                          onClick={() => setExpandedId((prev) => (prev === item.id ? null : item.id))}
                        >
                          {isExpanded ? "Hide" : item.actionLabel}
                        </Button>
                      )}
                    </div>
                  </div>

                  {isExpanded && (
                    <div
                      data-testid={`connection-panel-${item.id}`}
                      className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5"
                    >
                      {renderConnectionPanel(item)}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </CardBody>
      </Card>
    );
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-connections">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-chat font-semibold text-[var(--eh-text)]">Connections</h2>
            <Badge data-testid="connections-summary-badge" tone="accent">
              {connectedCount} of {hubItems.length} connected
            </Badge>
            <Badge tone="info">{MCP_PLUGIN_CATALOG.length} MCP plugins</Badge>
          </div>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Capabilities plane: built-in integrations, Chrome profiles, curated MCP plugins, and skills.
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="ghost"
            loading={refreshing}
            iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
            onClick={() => {
              loadAll().catch(() => undefined);
            }}
          >
            Refresh
          </Button>
          <Button
            size="sm"
            variant="secondary"
            data-testid="connections-diagnostics-btn"
            iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().navigate({ kind: "environment" })}
          >
            Connection Diagnostics
          </Button>
        </div>
      </div>

      {/* Instant Search & Category Filters */}
      <div data-testid="plugins-hub-toolbar" className="flex flex-wrap items-center gap-2.5">
        <div className="min-w-[220px] flex-1">
          <Input
            data-testid="plugins-search-input"
            aria-label="Search plugins and connections"
            leading={<Icon name="search" className="h-3.5 w-3.5" />}
            value={searchQuery}
            onChange={(e) => {
              setSearchQuery(e.target.value);
              setUnknownDeepLinkId(null);
            }}
            onClear={() => {
              setSearchQuery("");
              setUnknownDeepLinkId(null);
            }}
            placeholder="Search plugins & connections (e.g. whatsapp, github, postgres)..."
          />
        </div>
        <SegmentedControl
          size="sm"
          aria-label="Filter plugins and connections"
          value={category}
          onChange={setCategory}
          options={[
            { value: "all", label: "All" },
            { value: "builtin", label: "Built-in" },
            { value: "mcp", label: "MCP Plugins" },
          ]}
        />
      </div>

      {unknownDeepLinkId && (
        <div
          data-testid="unknown-plugin-banner"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-warn-text)]"
        >
          <span>
            No built-in or curated plugin matched <code className="font-mono font-semibold">{unknownDeepLinkId}</code>.
          </span>
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                setSearchQuery("");
                setUnknownDeepLinkId(null);
                setSelectedMcpPlugin(findMcpCatalogEntry("custom-mcp") ?? null);
              }}
            >
              Configure Custom MCP
            </Button>
          </div>
        </div>
      )}

      {/* Guided Built-in Connections */}
      {renderHubGroup("Messaging & Personal Data", "Inbox, chat channels, and calendar context.", messagingItems)}
      {renderHubGroup("Browser, Helpers, Runners & Tool Servers", "Execution hosts, Mac tools, browser automation, and MCP.", toolItems)}

      {/* Curated Installable MCP Plugins */}
      {showMcp && filteredMcpPlugins.length > 0 && (
        <Card data-testid="mcp-plugins-section">
          <CardBody className="flex flex-col gap-2.5 py-3.5">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">Curated MCP Plugins</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                Installable Model Context Protocol servers with Home JSON templates and private env checklists.
              </div>
            </div>
            <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
              {filteredMcpPlugins.map((entry) => {
                const live = resolveMcpPluginLiveState(entry, switches);
                const isHighlighted = highlightedPluginId === entry.id;
                return (
                  <div
                    key={entry.id}
                    ref={(el) => {
                      pluginRowRefs.current[entry.id] = el;
                    }}
                    data-testid={`mcp-plugin-card-${entry.id}`}
                    className={cn(
                      "flex flex-wrap items-start justify-between gap-3 py-3 first:pt-1 last:pb-1",
                      isHighlighted && "rounded-[var(--eh-radius-md)] bg-[var(--eh-selected-bg)]/35 px-2.5 ring-2 ring-[var(--eh-text)]/45",
                    )}
                  >
                    <div className="flex min-w-0 flex-1 items-start gap-2.5">
                      <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]">
                        <Icon name={entry.icon} className="h-4 w-4" />
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-list font-semibold text-[var(--eh-text)]">{entry.name}</span>
                          <Badge tone={live.badgeTone} dot>
                            {live.statusLabel}
                          </Badge>
                          <Badge tone="info">Installable MCP</Badge>
                          <Badge tone="neutral">{entry.transport}</Badge>
                        </div>
                        <div className="mt-0.5 text-caption text-[var(--eh-text)]">{entry.unlocks}</div>
                        <div className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                          <code className="font-mono">{entry.packageOrEndpoint}</code>
                          {entry.envChecklist.length > 0 && ` · Env: ${entry.envChecklist.map((req) => req.name).join(", ")}`}
                        </div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Button
                        size="sm"
                        variant={live.status === "connected" ? "secondary" : "primary"}
                        data-testid={`mcp-plugin-action-${entry.id}`}
                        aria-haspopup="dialog"
                        iconRight={<Icon name="arrow-right" className="h-3.5 w-3.5" />}
                        onClick={() => setSelectedMcpPlugin(entry)}
                      >
                        {live.status === "connected" ? "Manage" : "Configure"}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          </CardBody>
        </Card>
      )}

      {/* Search Empty State */}
      {hasQuery && filteredBuiltins.length === 0 && filteredMcpPlugins.length === 0 && (
        <Card data-testid="plugins-empty-state">
          <CardBody className="py-2">
            <EmptyState
              icon={<Icon name="search" className="h-5 w-5" />}
              title={`No plugins or connections match "${searchQuery.trim()}"`}
              description="Try another keyword like whatsapp, gmail, github, or postgres, or add your own Custom MCP server."
              action={
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => {
                    setSearchQuery("");
                    setCategory("all");
                    setUnknownDeepLinkId(null);
                  }}
                >
                  Clear search
                </Button>
              }
              secondaryAction={
                <Button size="sm" variant="secondary" onClick={() => setSelectedMcpPlugin(findMcpCatalogEntry("custom-mcp") ?? null)}>
                  Configure Custom MCP
                </Button>
              }
            />
          </CardBody>
        </Card>
      )}

      {/* Connection Health Probes (from /api/environments, shown when not actively filtering) */}
      {!hasQuery &&
        category !== "mcp" &&
        envPage.groups.map((grp) => (
          <Card key={grp.id}>
            <CardBody className="flex flex-col gap-2.5 py-3.5">
              <div className="text-list font-semibold text-[var(--eh-text)]">{grp.title}</div>
              <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
                {grp.items.map((item) => {
                  const errText = item.error ?? item.lastError?.error;
                  const repairAction = item.actions.find((a) => a.id !== "check" && a.id !== "unlink");
                  const needsRepair = item.state === "down" || item.state === "warn";
                  return (
                    <div key={item.id} className="flex flex-wrap items-center justify-between gap-2.5 py-2 first:pt-0.5 last:pb-0.5">
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <span className="text-list font-medium text-[var(--eh-text)]">{item.name}</span>
                          <Badge
                            tone={
                              item.state === "ok"
                                ? "success"
                                : item.state === "warn"
                                  ? "warn"
                                  : item.state === "down"
                                    ? "danger"
                                    : "neutral"
                            }
                            dot
                          >
                            {item.status}
                          </Badge>
                        </div>
                        <div className="truncate text-caption text-[var(--eh-text-muted)]">{item.detail}</div>
                        {errText && <div className="truncate text-caption text-[var(--eh-danger-text)]">{errText}</div>}
                      </div>
                      <div className="flex items-center gap-1.5">
                        <Button
                          size="sm"
                          variant="ghost"
                          loading={checkingId === item.id}
                          onClick={() => {
                            handleCheckEnv(item.id, "check").catch(() => undefined);
                          }}
                        >
                          Check now
                        </Button>
                        {needsRepair &&
                          (repairAction ? (
                            <Button
                              size="sm"
                              variant="secondary"
                              loading={checkingId === item.id}
                              onClick={() => {
                                handleCheckEnv(item.id, repairAction.id).catch(() => undefined);
                              }}
                            >
                              {repairAction.label || "Reconnect"}
                            </Button>
                          ) : (
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => store.getState().navigate({ kind: "environment", environmentId: item.id })}
                            >
                              Configure
                            </Button>
                          ))}
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => store.getState().navigate({ kind: "environment", environmentId: item.id })}
                        >
                          Inspect
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </CardBody>
          </Card>
        ))}

      {/* MCP Servers */}
      {!hasQuery && category !== "builtin" && (
        <Card>
          <CardBody className="flex flex-col gap-2.5 py-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                <Icon name="plug" className="h-4 w-4 text-[var(--eh-text)]" />
                <span>MCP Servers ({switches.mcp.length})</span>
              </div>
              <Button
                size="sm"
                variant="ghost"
                loading={refreshing}
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  loadAll().catch(() => undefined);
                }}
              >
                Check now
              </Button>
            </div>
            <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
              {switches.mcp.map((srv) => (
                <div key={srv.name} className="flex flex-wrap items-center justify-between gap-2.5 py-2.5 first:pt-1 last:pb-1">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="font-mono text-caption font-medium text-[var(--eh-text)]">{srv.name}</span>
                      <Badge
                        tone={
                          srv.state === "connected"
                            ? "success"
                            : srv.state === "failed"
                              ? "danger"
                              : srv.state === "needs-auth"
                                ? "warn"
                                : "neutral"
                        }
                      >
                        {srv.state}
                      </Badge>
                    </div>
                    {(srv.note || srv.error) && (
                      <div className="truncate text-caption text-[var(--eh-text-muted)]">{srv.error ?? srv.note}</div>
                    )}
                  </div>
                  <div className="flex items-center gap-2">
                    {(srv.state === "failed" || srv.state === "needs-auth") && (
                      <Button
                        size="sm"
                        variant="ghost"
                        iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                        onClick={() => {
                          handleReconnect(srv.name).catch(() => undefined);
                        }}
                      >
                        Reconnect
                      </Button>
                    )}
                    <Switch
                      checked={srv.on}
                      disabled={srv.fixed}
                      onCheckedChange={(checked) => {
                        handleToggleSwitch("mcp", srv.name, checked).catch(() => undefined);
                      }}
                      aria-label={`Toggle ${srv.name}`}
                    />
                  </div>
                </div>
              ))}
            </div>
          </CardBody>
        </Card>
      )}

      {/* Skills */}
      {!hasQuery && category !== "mcp" && (
        <Card>
          <CardBody className="flex flex-col gap-2.5 py-3.5">
            <div className="text-list font-semibold text-[var(--eh-text)]">Agent Skills ({switches.skills.length})</div>
            <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
              {switches.skills.map((skill) => (
                <div key={skill.name} className="flex items-center justify-between gap-3 py-2.5 first:pt-1 last:pb-1">
                  <div className="min-w-0">
                    <div className="text-list font-medium text-[var(--eh-text)]">{skill.name}</div>
                    <div className="truncate text-caption text-[var(--eh-text-muted)]">{skill.description}</div>
                  </div>
                  <Switch
                    checked={skill.on}
                    onCheckedChange={(checked) => {
                      handleToggleSwitch("skill", skill.name, checked).catch(() => undefined);
                    }}
                    aria-label={`Toggle ${skill.name}`}
                  />
                </div>
              ))}
            </div>
          </CardBody>
        </Card>
      )}

      {(category === "all" || category === "mcp") &&
        (!hasQuery || "external plugins loopback out-of-process".includes(searchQuery.trim().toLowerCase())) && (
          <PluginErrorBoundary pluginId="external-plugins" pluginName="External Plugins" slotId="connections-external-plugins">
            <Suspense fallback={null}>
              <LazyExternalPluginsPanel />
            </Suspense>
          </PluginErrorBoundary>
        )}

      <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />

      {(category === "all" || category === "builtin") &&
        (!hasQuery || "wake active shadow gate voc".includes(searchQuery.trim().toLowerCase())) && (
          <PluginErrorBoundary pluginId="wake" pluginName="Wake" slotId="wake-settings">
            <Suspense fallback={null}>
              <LazyWakeSettingsPanel />
            </Suspense>
          </PluginErrorBoundary>
        )}

      <WhatsAppSetupModal
        open={waModalOpen}
        onOpenChange={setWaModalOpen}
        whatsapp={whatsapp}
        waSetupState={waSetupState}
        hubBaseUrl={hubBaseUrl}
        isPreview={isPreview}
        onStateUpdated={setWhatsapp}
        onRefreshAll={loadAll}
      />

      <McpPluginSetupModal
        entry={selectedMcpPlugin}
        onClose={() => setSelectedMcpPlugin(null)}
        switches={switches}
        onToggleMcp={(name, on) => handleToggleSwitch("mcp", name, on)}
        onReconnectMcp={handleReconnect}
      />

      <AddHutDialog
        open={addRunnerOpen}
        onOpenChange={setAddRunnerOpen}
        onJoined={() => {
          loadAll().catch(() => undefined);
        }}
      />
    </div>
  );
}

/** Settings pane: Paired Chrome Extension Profiles CRUD, pause/resume, handback, and pairing links. */
export function SettingsChromePane() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const isPreview = connectionMode === "preview";
  const [profiles, setProfiles] = useState<ChromeProfile[]>(() => [...(state?.chrome ?? (isPreview ? PREVIEW_CHROME : []))]);
  const [pairings, setPairings] = useState<ChromePairing[]>(() => [...(state?.chromePairing ?? [])]);
  const [newLabel, setNewLabel] = useState("");
  const [renamingId, setRenamingId] = useState<number | null>(null);
  const [renameText, setRenameText] = useState("");

  useEffect(() => {
    if (state?.chrome) setProfiles([...state.chrome]);
    if (state?.chromePairing) setPairings([...state.chromePairing]);
  }, [state?.chrome, state?.chromePairing]);

  const runAction = async (
    action:
      | { kind: "add"; label: string }
      | { kind: "rename"; id: number; label: string }
      | { kind: "pause"; id: number; minutes?: number | null }
      | { kind: "handback"; id: number }
      | { kind: "unpair"; id: number }
      | { kind: "cancel"; code: string },
  ) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      if (action.kind === "add") {
        const next: ChromeProfile = {
          id: Date.now(),
          name: action.label.toLowerCase().replace(/[^a-z0-9]+/g, "-"),
          label: action.label,
          email: null,
          machine: "local-browser",
          os: "Desktop",
          version: "1.4.2",
          browser: "Chrome",
          outdated: false,
          connected: false,
          seen: null,
          created: new Date().toISOString(),
          grant: null,
          paused: null,
          control: "owner",
          handoff: null,
          task: null,
          tasks: [],
        };
        setProfiles((prev) => [...prev, next]);
      } else if (action.kind === "rename") {
        setProfiles((prev) => prev.map((p) => (p.id === action.id ? { ...p, label: action.label } : p)));
      } else if (action.kind === "unpair") {
        setProfiles((prev) => prev.filter((p) => p.id !== action.id));
      } else if (action.kind === "pause") {
        setProfiles((prev) =>
          prev.map((p) =>
            p.id === action.id
              ? { ...p, paused: action.minutes === 0 ? null : { why: "Paused by user", until: Date.now() + 30 * 60_000 } }
              : p,
          ),
        );
      } else if (action.kind === "handback") {
        setProfiles((prev) => prev.map((p) => (p.id === action.id ? { ...p, control: "agent" } : p)));
      }
      pushToast({ title: "Updated browser profile", tone: "success" });
      return;
    }

    const res = await client.chromeAction(action);
    if (res.chrome) setProfiles(res.chrome);
    if (res.chromePairing) setPairings(res.chromePairing);
    await store.getState().refreshRoomState();
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-chrome">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Chrome Extension Profiles</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">
          Manage browser profiles allowed to share tabs, take over sessions, and hand control back to your assistant.
        </p>
      </div>

      {/* Add profile */}
      <Card>
        <CardBody className="flex flex-wrap items-end gap-2.5 py-3.5">
          <div className="min-w-[200px] flex-1">
            <Input
              label="New browser profile label"
              value={newLabel}
              onChange={(e) => setNewLabel(e.target.value)}
              placeholder="e.g. Work Chrome"
            />
          </div>
          <Button
            size="md"
            variant="primary"
            disabled={!newLabel.trim()}
            iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
            onClick={() => {
              const label = newLabel.trim();
              setNewLabel("");
              runAction({ kind: "add", label }).catch(() => undefined);
            }}
          >
            Add profile
          </Button>
        </CardBody>
      </Card>

      {/* Pending pairings */}
      {pairings.map((pair) => (
        <Card key={pair.code} className="border-[var(--eh-warn)]/40">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">Pairing code for {pair.label}</div>
              <div className="font-mono text-caption text-[var(--eh-text-muted)]">
                {pair.code} · {pair.link}
              </div>
            </div>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                runAction({ kind: "cancel", code: pair.code }).catch(() => undefined);
              }}
            >
              Cancel
            </Button>
          </CardBody>
        </Card>
      ))}

      {/* Profiles list */}
      <div className="flex flex-col gap-3">
        {profiles.map((prof) => {
          const isPaused = Boolean(prof.paused);
          const editing = renamingId === prof.id;
          return (
            <Card key={prof.id}>
              <CardBody className="flex flex-col gap-3 py-3.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Icon name="globe" className="h-4 w-4 text-[var(--eh-text)]" />
                    <span className="text-body font-semibold text-[var(--eh-text)]">{prof.label}</span>
                    <Badge tone={prof.connected ? "success" : "neutral"} dot>
                      {prof.connected ? "Connected" : "Offline"}
                    </Badge>
                    {isPaused && <Badge tone="warn">Paused</Badge>}
                    {prof.outdated && <Badge tone="danger">Extension update needed</Badge>}
                  </div>
                  <Badge tone="neutral">{prof.control === "agent" ? "Agent control" : "Owner control"}</Badge>
                </div>

                <div className="text-caption text-[var(--eh-text-muted)]">
                  {[prof.browser, prof.machine, prof.email, prof.version ? `v${prof.version}` : null].filter(Boolean).join(" · ")}
                </div>

                {editing ? (
                  <div className="flex items-center gap-2">
                    <Input value={renameText} onChange={(e) => setRenameText(e.target.value)} className="max-w-[220px]" />
                    <Button
                      size="sm"
                      variant="primary"
                      onClick={() => {
                        const label = renameText.trim();
                        setRenamingId(null);
                        if (label) runAction({ kind: "rename", id: prof.id, label }).catch(() => undefined);
                      }}
                    >
                      Save
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setRenamingId(null)}>
                      Cancel
                    </Button>
                  </div>
                ) : (
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        setRenamingId(prof.id);
                        setRenameText(prof.label);
                      }}
                    >
                      Rename
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      iconLeft={isPaused ? <Icon name="play" className="h-3.5 w-3.5" /> : <Icon name="pause" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        runAction({ kind: "pause", id: prof.id, minutes: isPaused ? 0 : 30 }).catch(() => undefined);
                      }}
                    >
                      {isPaused ? "Resume" : "Pause 30m"}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        runAction(
                          prof.control === "agent" ? { kind: "pause", id: prof.id, minutes: 10 } : { kind: "handback", id: prof.id },
                        ).catch(() => undefined);
                      }}
                    >
                      {prof.control === "agent" ? "Take control" : "Hand back to agent"}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={
                        prof.connected ? <Icon name="shield-off" className="h-3.5 w-3.5" /> : <Icon name="trash" className="h-3.5 w-3.5" />
                      }
                      onClick={() => {
                        runAction({ kind: "unpair", id: prof.id }).catch(() => undefined);
                      }}
                    >
                      Unpair
                    </Button>
                  </div>
                )}
              </CardBody>
            </Card>
          );
        })}
      </div>
    </div>
  );
}
