import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type {
  CatalogEntry,
  CatalogPage,
  ChromeProfile,
  ConnectionKpis,
  ConnectionView,
  ConnectorRequestView,
  ConnectorRoutingView,
  DiscoveredChromeProfile,
  EnvironmentsPage,
  InboundClientsPage,
  InboundMemoryConfig,
  MacStatus,
  Machine,
  RunnerRow,
  SetupPage,
  SpaceView,
  SuggestionsPage,
  SwitchPage,
  WhatsAppState,
} from "@/api/types.ts";
import { Badge, Button, Icon, Input, ItemRow, LogoTile, OsMark, cn, useToast } from "@/design-system/index.ts";
import chromeLogo from "@/design-system/logos/chrome.svg";
import claudeLogo from "@/design-system/logos/claude.svg";
import cursorLogo from "@/design-system/logos/cursor.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import {
  PREVIEW_CHROME,
  PREVIEW_ENVIRONMENTS,
  PREVIEW_RUNNERS,
  PREVIEW_SETUP,
  PREVIEW_SWITCHES,
  PREVIEW_WHATSAPP,
} from "@/features/phase4PreviewData.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { buildConnectionsHubItems } from "@/features/settings/connectionsCatalog.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddMcpServerDialog } from "./AddMcpServerDialog.tsx";
import { AddSecondAccountDialog } from "./AddSecondAccountDialog.tsx";
import { AppsByAppView, type AppGroupCardModel } from "./AppsByAppView.tsx";
import { AppsBySpaceView, type SpaceCardModel } from "./AppsBySpaceView.tsx";
import { ConnectFlowDialog } from "./ConnectFlowDialog.tsx";
import { ConnectionDetail } from "./ConnectionDetail.tsx";
import { ConnectorMultiAccountView, type MultiAccountCardModel } from "./ConnectorMultiAccountView.tsx";
import { markForConnector } from "./connectorMarks.ts";
import { CATEGORIES, buildDirectory, matchesEntry, yoursOf, type CategoryId, type DirectoryEntry, type Mark } from "./directory.ts";
import { EditSpaceDialog } from "./EditSpaceDialog.tsx";
import {
  disconnectPreviewAccount,
  reorderPreviewAccounts,
  updatePreviewAccount,
  updatePreviewRouting,
  usePreviewMultiAccount,
} from "./previewMultiAccount.ts";
import { spaceOf, weeklyStats, withStubs } from "./serverStubs.ts";
import { SpaceChips } from "./SpaceChips.tsx";
import { AppsW1Page } from "./AppsW1Page.tsx";
import { isW1Demo } from "@/state/w1Fixtures.ts";

const LazyCreateSpaceDialog = lazy(() => import("@/features/shell/CreateSpaceDialog.tsx").then((m) => ({ default: m.CreateSpaceDialog })));
const MULTI_ACCOUNT_CONNECTORS = new Set(["gmail", "outlook", "google-calendar", "google-drive", "imap", "slack"]);

function connectorDisplayTitle(connector: string, fallback?: string): string {
  switch (connector) {
    case "gmail":
      return "Gmail";
    case "outlook":
      return "Outlook";
    case "google-calendar":
      return "Google Calendar";
    case "google-drive":
      return "Google Drive";
    case "imap":
      return "IMAP Mail";
    case "slack":
      return "Slack";
    case "github":
      return "GitHub";
    case "linear":
      return "Linear";
    case "claude":
      return "Claude";
    case "chatgpt":
    case "codex":
      return "ChatGPT";
    case "whatsapp":
      return "WhatsApp";
    default:
      return fallback || connector.charAt(0).toUpperCase() + connector.slice(1);
  }
}

function summarizeLiveGroups(conn: ConnectionView): string {
  if (conn.state === "read_only") return "reads only · never sends";
  const allow = conn.groups.filter((g) => g.policy === "allow").map((g) => g.id);
  const ask = conn.groups.filter((g) => g.policy === "ask").map((g) => g.id);
  if (allow.length === 0 && ask.length === 0) return "no actions allowed";
  const parts: string[] = [];
  if (allow.length > 0) parts.push(allow.join(", "));
  if (ask.length > 0) parts.push(`${ask.join(", ")} asks you`);
  return parts.join(" · ");
}

function AppsViewSwitcher({
  view,
  onChange,
  onNewSpace,
}: {
  view: "all" | "space" | "app";
  onChange: (next: "all" | "space" | "app") => void;
  onNewSpace: () => void;
}) {
  return (
    <div className="mb-4 flex flex-wrap items-center gap-2">
      {(
        [
          ["all", "All"],
          ["space", "By space"],
          ["app", "By app"],
        ] as const
      ).map(([id, label]) => (
        <button
          key={id}
          type="button"
          data-testid={`apps-view-${id}`}
          aria-pressed={view === id}
          onClick={() => onChange(id)}
          className={cn(
            "inline-flex h-8 items-center rounded-full border px-3.5 text-list transition-colors",
            view === id
              ? "border-[var(--eh-text)] bg-[var(--eh-text)] font-semibold text-[var(--eh-bg)]"
              : "border-[var(--eh-border)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)]",
          )}
        >
          {label}
        </button>
      ))}
      <button
        type="button"
        data-testid="apps-new-space"
        onClick={onNewSpace}
        className="inline-flex h-8 items-center rounded-full border border-dashed border-[var(--eh-border)] px-3.5 text-list text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)]"
      >
        + New space
      </button>
      <p className="ml-auto text-caption text-[var(--eh-text-faint)]">A space is one part of your life: home, or each job you have</p>
    </div>
  );
}

const LazyInboundMcpDialog = lazy(() => import("./InboundMcpDialog.tsx").then((m) => ({ default: m.InboundMcpDialog })));
const LazyMoveServerDialog = lazy(() => import("@/features/huts/MoveServerDialog.tsx").then((m) => ({ default: m.MoveServerDialog })));
const LazyCloudProvisionerDialog = lazy(() =>
  import("@/features/huts/CloudProvisionerDialog.tsx").then((m) => ({ default: m.CloudProvisionerDialog })),
);

const EMPTY_SWITCHES: SwitchPage = { at: "", account: null, live: false, mcp: [], skills: [], note: null };

interface HubData {
  setup: SetupPage | null;
  envs: EnvironmentsPage | null;
  switches: SwitchPage;
  runners: readonly RunnerRow[];
  whatsapp: WhatsAppState | null;
  mac: MacStatus | null;
}

const PREVIEW_HUB: HubData = {
  setup: PREVIEW_SETUP,
  envs: PREVIEW_ENVIRONMENTS,
  switches: PREVIEW_SWITCHES,
  runners: PREVIEW_RUNNERS,
  whatsapp: PREVIEW_WHATSAPP,
  mac: { online: true, locked: false, idle: 12 },
};
const EMPTY_HUB: HubData = { setup: null, envs: null, switches: EMPTY_SWITCHES, runners: [], whatsapp: null, mac: null };

/** Things on your own machines, shown under "Your computer" instead of the Connected grid. */
const COMPUTER = new Set(["chrome", "mac", "runners"]);

/** Preview/offline directory hook (never fakes numbers on a live server). */
function useDirectory(enabled: boolean): { entries: DirectoryEntry[]; chrome: readonly ChromeProfile[]; loaded: boolean } {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const [hub, setHub] = useState<HubData>(isPreview ? PREVIEW_HUB : EMPTY_HUB);
  const [loaded, setLoaded] = useState(isPreview || !enabled);
  const providers = useProviders({ client: enabled ? client : null, preview: isPreview });

  const load = useCallback(async () => {
    if (!enabled) return;
    loadProviders({ client, preview: isPreview });
    const c = store.getState().getClient();
    if (!c || isPreview) {
      setHub(isPreview ? PREVIEW_HUB : EMPTY_HUB);
      setLoaded(true);
      return;
    }
    const [setup, envs, switches, runners, whatsapp, mac] = await Promise.allSettled([
      c.getSetup(),
      c.getEnvironments(),
      c.getSwitches(),
      c.listRunners(),
      c.getWhatsApp(),
      c.getMacStatus(),
    ]);
    const ok = <T,>(r: PromiseSettledResult<T>): T | null => (r.status === "fulfilled" ? r.value : null);
    setHub({
      setup: ok(setup),
      envs: ok(envs),
      switches: ok(switches) ?? EMPTY_SWITCHES,
      runners: ok(runners)?.runners ?? [],
      whatsapp: ok(whatsapp),
      mac: ok(mac),
    });
    setLoaded(true);
  }, [client, enabled, isPreview, store]);

  useEffect(() => {
    if (!enabled) return undefined;
    load().catch(() => undefined);
    const onFocus = () => {
      load().catch(() => undefined);
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [enabled, load]);

  const chrome = useMemo(() => state?.chrome ?? (isPreview ? PREVIEW_CHROME : []), [state?.chrome, isPreview]);
  const entries = useMemo(
    () =>
      withStubs(
        buildDirectory({
          hubItems: buildConnectionsHubItems({
            setupPage: hub.setup,
            envPage: hub.envs,
            switches: hub.switches,
            runners: hub.runners,
            chromeProfiles: chrome,
            whatsapp: hub.whatsapp,
            macStatus: hub.mac,
          }),
          switches: hub.switches,
          providers: providers.page?.instances ?? [],
        }),
        isPreview,
      ),
    [hub, isPreview, providers.page, chrome],
  );
  return { entries, chrome, loaded };
}

interface LiveConnectionsState {
  spaces: SpaceView[];
  connections: ConnectionView[];
  kpis: ConnectionKpis | null;
  catalog: CatalogPage | null;
  suggestions: SuggestionsPage | null;
  requests: ConnectorRequestView[];
  discoveredChrome: DiscoveredChromeProfile[];
  inbound: InboundClientsPage | null;
  memoryConfig: InboundMemoryConfig;
  mac: MacStatus | null;
  machines: Machine[];
  runners: RunnerRow[];
  loaded: boolean;
  refresh: () => Promise<void>;
}

/** Live backend hook calling `/api/spaces`, `/api/connections/*`, `/api/chrome/discovered`, and device health with SSE updates. */
function useLiveConnections(enabled: boolean, spaceId: number | null, searchQuery: string): LiveConnectionsState {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const [spaces, setSpaces] = useState<SpaceView[]>([]);
  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [kpis, setKpis] = useState<ConnectionKpis | null>(null);
  const [catalog, setCatalog] = useState<CatalogPage | null>(null);
  const [suggestions, setSuggestions] = useState<SuggestionsPage | null>(null);
  const [requests, setRequests] = useState<ConnectorRequestView[]>([]);
  const [discoveredChrome, setDiscoveredChrome] = useState<DiscoveredChromeProfile[]>([]);
  const [inbound, setInbound] = useState<InboundClientsPage | null>(null);
  const [memoryConfig, setMemoryConfig] = useState<InboundMemoryConfig>({ externalMemoryEnabled: false, allowedSpaces: [] });
  const [mac, setMac] = useState<MacStatus | null>(null);
  const [machines, setMachines] = useState<Machine[]>([]);
  const [runners, setRunners] = useState<RunnerRow[]>([]);
  const [loaded, setLoaded] = useState(false);

  const loadAll = useCallback(async () => {
    if (!enabled || !client) return;
    const spaceOpt = spaceId !== null ? { space: spaceId } : undefined;
    const q = searchQuery.trim() || undefined;
    const [spacesRes, connsRes, catalogRes, sugRes, reqRes, chromeRes, inboundRes, memoryRes, macRes, machinesRes, runnersRes] =
      await Promise.allSettled([
        client.listSpaces(),
        client.listConnections(spaceOpt),
        client.getConnectionsCatalog({ ...(spaceOpt ?? {}), ...(q ? { q } : {}) }),
        client.getConnectionsSuggestions(spaceOpt),
        client.listConnectorRequests(),
        client.listDiscoveredChromeProfiles(),
        client.listInboundClients(),
        client.getInboundMemoryConfig(),
        client.getMacStatus(),
        client.listMachines(undefined, { history: false }),
        client.listRunners(),
      ]);
    if (spacesRes.status === "fulfilled" && Array.isArray(spacesRes.value?.spaces)) {
      setSpaces(spacesRes.value.spaces);
      store.getState().setSpaces(spacesRes.value.spaces);
    }
    if (connsRes.status === "fulfilled" && Array.isArray(connsRes.value?.connections)) {
      setConnections(connsRes.value.connections);
      setKpis(connsRes.value.kpis ?? null);
      if (spaceId === null) {
        store.setState({ connectionsCache: connsRes.value.connections });
      }
    }
    if (catalogRes.status === "fulfilled" && Array.isArray(catalogRes.value?.entries)) {
      setCatalog(catalogRes.value);
    }
    if (sugRes.status === "fulfilled" && Array.isArray(sugRes.value?.recommendedConnectors)) {
      setSuggestions(sugRes.value);
    }
    if (reqRes.status === "fulfilled" && Array.isArray(reqRes.value?.requests)) {
      setRequests(reqRes.value.requests);
    }
    if (chromeRes.status === "fulfilled" && Array.isArray(chromeRes.value?.profiles)) {
      setDiscoveredChrome(chromeRes.value.profiles);
    }
    if (inboundRes.status === "fulfilled" && Array.isArray(inboundRes.value?.clients)) {
      setInbound(inboundRes.value);
    }
    if (memoryRes.status === "fulfilled" && typeof memoryRes.value?.externalMemoryEnabled === "boolean") {
      setMemoryConfig(memoryRes.value);
    }
    if (macRes.status === "fulfilled" && typeof macRes.value?.online === "boolean") {
      setMac(macRes.value);
    }
    if (machinesRes.status === "fulfilled" && Array.isArray(machinesRes.value?.machines)) {
      setMachines(machinesRes.value.machines);
    }
    if (runnersRes.status === "fulfilled" && Array.isArray(runnersRes.value?.runners)) {
      setRunners(runnersRes.value.runners);
    }
    setLoaded(true);
  }, [client, enabled, searchQuery, spaceId, store]);

  // Initial load & Space change refresh.
  useEffect(() => {
    if (!enabled || !client) return undefined;
    const timer = window.setTimeout(
      () => {
        loadAll().catch(() => undefined);
      },
      searchQuery.trim() ? 200 : 0,
    );
    return () => window.clearTimeout(timer);
  }, [client, enabled, loadAll, searchQuery]);

  // Refetch on window focus.
  useEffect(() => {
    if (!enabled || !client) return undefined;
    const onFocus = () => {
      loadAll().catch(() => undefined);
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [client, enabled, loadAll]);

  // Follow live `/api/connections/events` SSE stream.
  useEffect(() => {
    if (!enabled || !client) return undefined;
    const ctrl = new AbortController();
    client
      .followConnectionEvents({
        signal: ctrl.signal,
        onEvent: (kind, evt) => {
          if (
            kind === "connection.changed" ||
            kind === "connection.removed" ||
            kind === "connection.auth_expired" ||
            kind === "connection.recovered" ||
            (kind === "connection.flow" && (evt.flow?.state === "completed" || evt.flow?.state === "failed"))
          ) {
            loadAll().catch(() => undefined);
          }
        },
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, enabled, loadAll]);

  return {
    spaces,
    connections,
    kpis,
    catalog,
    suggestions,
    requests,
    discoveredChrome,
    inbound,
    memoryConfig,
    mac,
    machines,
    runners,
    loaded,
    refresh: loadAll,
  };
}

function EntryMark({ mark, size, lifted }: { mark: Mark; size: "sm" | "xs" | "row"; lifted?: boolean }) {
  return (
    <LogoTile src={mark.logo} mono={mark.mono} size={size} {...(lifted ? { className: "bg-[var(--eh-surface-popover)]" } : {})}>
      {mark.icon ? <Icon name={mark.icon} className="h-[18px] w-[18px]" /> : <span className="text-lead leading-none">+</span>}
    </LogoTile>
  );
}

function SectionLabel({ label, note }: { label: string; note?: ReactNode }) {
  return (
    <div className="mt-7 mb-1 flex items-baseline justify-between text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
      <span>{label}</span>
      {note && <span className="text-caption font-normal tracking-normal normal-case">{note}</span>}
    </div>
  );
}

const STATUS_LABEL = { connected: "Connected", attention: "Needs you", paused: "Paused", available: "" } as const;
const statusOf = (e: Pick<DirectoryEntry, "state" | "readOnly">) =>
  e.readOnly && e.state === "connected" ? "Read only" : STATUS_LABEL[e.state];

function liveStatusToEntryState(state: ConnectionView["state"]): "connected" | "attention" | "paused" {
  if (state === "needs_you") return "attention";
  if (state === "paused" || state === "asleep") return "paused";
  return "connected";
}

function spaceBadgeText(conn: Pick<ConnectionView, "allSpaces" | "spaces">, spaces: readonly SpaceView[]): string[] {
  if (conn.allSpaces) return ["All spaces"];
  if (spaces.length === 0) return [];
  return conn.spaces.map((id) => spaces.find((s) => s.id === id)?.name).filter((n): n is string => Boolean(n));
}

/** Canvas Connection Tile: one service in the grid; the whole tile opens it. */
function ConnectionTile({
  entry,
  onOpen,
  meta,
}: {
  entry: Pick<DirectoryEntry, "id" | "name" | "detail" | "state" | "mark" | "readOnly">;
  onOpen: () => void;
  meta?: ReactNode;
}) {
  const { state } = entry;
  return (
    <button
      type="button"
      data-testid={`connection-tile-${entry.id}`}
      data-state={state}
      onClick={onOpen}
      className={cn(
        "flex h-full min-h-[150px] flex-col gap-1 rounded-[var(--eh-radius-lg)] border p-4 text-left text-[var(--eh-text)] transition-[border-color] duration-150",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        state === "available"
          ? "border-dashed border-[var(--eh-border)] bg-transparent hover:border-[var(--eh-border-heavy)]"
          : state === "attention"
            ? "border-[var(--eh-border)] bg-[var(--eh-surface-raised)]"
            : "border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] hover:border-[var(--eh-border)]",
        state === "paused" && "opacity-55",
      )}
    >
      <span className="mb-3 flex items-center justify-between gap-2">
        <EntryMark mark={entry.mark} size="sm" lifted={state === "attention"} />
        {state !== "available" && (
          <span
            className={cn(
              "flex items-center gap-1.5 text-caption",
              state === "attention" ? "font-semibold text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]",
            )}
          >
            <span
              className={cn(
                "h-1.5 w-1.5 rounded-full",
                state === "connected"
                  ? "bg-[var(--eh-success)]"
                  : state === "attention"
                    ? "bg-[var(--eh-text)]"
                    : "bg-[var(--eh-text-faint)]",
              )}
            />
            {statusOf(entry)}
          </span>
        )}
      </span>
      <span className="text-body-lg font-semibold">{entry.name}</span>
      <span className="line-clamp-2 text-caption leading-[1.45] text-[var(--eh-text-faint)]">{entry.detail}</span>
      {meta && <span className="mt-1 flex flex-wrap items-center gap-1.5">{meta}</span>}
      {(state === "available" || state === "attention") && (
        <span
          className={cn(
            "mt-auto inline-flex h-[30px] items-center self-start rounded-full border px-3.5 text-caption font-semibold",
            state === "attention" ? "border-[var(--eh-cta)] bg-[var(--eh-cta)] text-[var(--eh-cta-fg)]" : "border-[var(--eh-border)]",
          )}
        >
          {state === "attention" ? "Fix" : "Connect"}
        </span>
      )}
    </button>
  );
}

/** Canvas List Row in the A to Z list: mark, name, a line, and a + or the state on the right. */
function AppRow({
  entry,
  onOpen,
}: {
  entry: Pick<DirectoryEntry, "id" | "name" | "detail" | "state" | "mark" | "readOnly">;
  onOpen: () => void;
}) {
  return (
    <button
      type="button"
      data-testid={`connection-row-${entry.id}`}
      onClick={onOpen}
      className="group flex w-full items-center gap-3 border-t border-[var(--eh-border-subtle)] py-3.5 text-left focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
    >
      <EntryMark mark={entry.mark} size="xs" />
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-body-lg text-[var(--eh-text)]">{entry.name}</span>
        <span className="truncate text-caption text-[var(--eh-text-faint)]">{entry.detail}</span>
      </span>
      {entry.state === "available" ? (
        <span className="grid h-[30px] w-[30px] shrink-0 place-items-center rounded-full border border-[var(--eh-border)] text-[var(--eh-text)] transition-colors group-hover:border-[var(--eh-border-heavy)]">
          <Icon name="plus" className="h-3.5 w-3.5" />
        </span>
      ) : (
        <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">{statusOf(entry)}</span>
      )}
    </button>
  );
}

const ANYTHING_ELSE = {
  id: "add-mcp",
  name: "Anything else",
  detail: "Any app with an MCP server, by URL",
  state: "available",
  mark: {},
} as const;

type Tab = "yours" | "browse";
type ViewMode = "all" | "space" | "app";

/**
 * The Apps page. In the browser preview's W1 demo (`?demo=1`) it opens on the W1 board (Spaces, Gmail's accounts,
 * memory sharing); Browse, By app and Add lead on to the full page.
 */
export function ConnectionsPage() {
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const [classic, setClassic] = useState<{ tab: Tab; view: ViewMode } | null>(null);
  const w1 = isPreview && typeof window !== "undefined" && isW1Demo(new URLSearchParams(window.location.search).get("demo"));
  if (w1 && !classic) return <AppsW1Page onOpenClassic={(tab, view) => setClassic({ tab, view })} />;
  return <ConnectionsPageClassic initialTab={classic?.tab} initialView={classic?.view} />;
}

function ConnectionsPageClassic({ initialTab, initialView }: { initialTab?: Tab; initialView?: ViewMode }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const pairedChromeState = useWorkspace((s) => s.state?.chrome);
  const isLive = Boolean(!isPreview && client);
  const previewMulti = usePreviewMultiAccount();

  const initialViewMode: ViewMode = (() => {
    if (initialView) return initialView;
    if (typeof window === "undefined") return "all";
    const demo = new URLSearchParams(window.location.search).get("demo");
    if (demo === "apps-by-space") return "space";
    if (demo === "apps-by-app") return "app";
    return "all";
  })();

  const [tab, setTab] = useState<Tab>(initialTab ?? "yours");
  const [viewMode, setViewMode] = useState<ViewMode>(initialViewMode);
  const [selectedSpaceId, setSelectedSpaceId] = useState<number | null>(() => (activeSpaceId > 1 ? activeSpaceId : null));
  const prevActiveSpaceRef = useRef(activeSpaceId);
  useEffect(() => {
    if (prevActiveSpaceRef.current !== activeSpaceId) {
      prevActiveSpaceRef.current = activeSpaceId;
      setSelectedSpaceId(activeSpaceId > 1 ? activeSpaceId : null);
    }
  }, [activeSpaceId]);
  const [connecting, setConnecting] = useState<DirectoryEntry | null>(null);
  const [connectingCatalog, setConnectingCatalog] = useState<CatalogEntry | null>(null);
  const [multiConnector, setMultiConnector] = useState<string | null>(() => {
    if (typeof window === "undefined") return null;
    return new URLSearchParams(window.location.search).get("demo") === "multi-account" ? "gmail" : null;
  });
  const [detailId, setDetailId] = useState<string | null>(null);
  const [detailParentConnector, setDetailParentConnector] = useState<string | null>(null);
  const [createSpaceOpen, setCreateSpaceOpen] = useState(false);
  const [editingSpace, setEditingSpace] = useState<SpaceView | null>(null);
  const [addAccountConnector, setAddAccountConnector] = useState<string | null>(null);
  const [routingByConnector, setRoutingByConnector] = useState<Record<string, ConnectorRoutingView>>({});
  const [savingRouting, setSavingRouting] = useState(false);
  const [pick, setPick] = useState<string>("all");
  const [query, setQuery] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const [inboundOpen, setInboundOpen] = useState(false);
  const [moveOpen, setMoveOpen] = useState(false);
  const [provisionOpen, setProvisionOpen] = useState(false);
  const [pairingProfile, setPairingProfile] = useState<string | null>(null);
  const [reqName, setReqName] = useState("");
  const [reqUrl, setReqUrl] = useState("");
  const [reqNotes, setReqNotes] = useState("");
  const [reqSaving, setReqSaving] = useState(false);
  const searchRef = useRef<HTMLInputElement | null>(null);

  const live = useLiveConnections(isLive, selectedSpaceId, tab === "browse" ? query : "");
  const fallback = useDirectory(!isLive);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (e.key !== "/" || e.metaKey || e.ctrlKey || t?.closest("input, textarea, [contenteditable=true]")) return;
      e.preventDefault();
      searchRef.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const openFallback = (entry: DirectoryEntry) => {
    const { action } = entry;
    if (entry.state !== "available") return setDetailId(entry.id);
    if (action.kind === "ai") store.getState().navigate({ kind: "settings", pane: "account" });
    else if (action.kind === "plugin") store.getState().navigate({ kind: "settings", pane: "connections", pluginId: action.pluginId });
    else setConnecting(entry);
  };

  const openCatalogEntry = (cat: CatalogEntry) => {
    if (cat.connected && cat.connectionIds.length === 1) {
      setDetailId(cat.connectionIds[0]!);
      return;
    }
    if (cat.id === "openai-compatible") {
      store.getState().navigate({ kind: "settings", pane: "account" });
      return;
    }
    if (cat.id === "chrome") {
      store.getState().navigate({ kind: "settings", pane: "chrome" });
      return;
    }
    if (cat.id === "hands" || cat.id === "whatsapp") {
      store.getState().navigate({ kind: "settings", pane: "connections", pluginId: cat.id === "hands" ? "mac" : "whatsapp" });
      return;
    }
    if (cat.id === "mcp") {
      setAddOpen(true);
      return;
    }
    setConnectingCatalog(cat);
  };

  const pairDiscoveredChrome = async (profile: DiscoveredChromeProfile) => {
    if (!client) return;
    const key = `${profile.browser}:${profile.profileDir}`;
    setPairingProfile(key);
    try {
      const reply = await client.chromeAction({ kind: "add", label: profile.name || profile.profileDir });
      if (reply.pairing?.link) {
        getDesktopBridge()
          .shell.openExternal(reply.pairing.link)
          .catch(() => undefined);
        pushToast({ title: `Pairing link created for ${profile.name}`, description: `Code: ${reply.pairing.code}`, tone: "success" });
      } else {
        store.getState().navigate({ kind: "settings", pane: "chrome" });
      }
      await live.refresh();
    } catch (err) {
      pushToast({
        title: "Could not start Chrome pairing",
        description: err instanceof Error ? err.message : undefined,
        tone: "danger",
      });
    } finally {
      setPairingProfile(null);
    }
  };

  const submitRequest = async () => {
    if (!client || !reqName.trim()) return;
    setReqSaving(true);
    try {
      await client.createConnectorRequest({
        name: reqName.trim(),
        ...(reqUrl.trim() ? { url: reqUrl.trim() } : {}),
        ...(reqNotes.trim() ? { notes: reqNotes.trim() } : {}),
      });
      setReqName("");
      setReqUrl("");
      setReqNotes("");
      pushToast({ title: "Request saved", tone: "success" });
      await live.refresh();
    } catch (err) {
      pushToast({ title: "Could not submit request", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setReqSaving(false);
    }
  };

  const withdrawRequest = async (id: number) => {
    if (!client) return;
    try {
      await client.deleteConnectorRequest(id);
      pushToast({ title: "Request withdrawn", tone: "success" });
      await live.refresh();
    } catch (err) {
      pushToast({ title: "Could not withdraw request", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    }
  };

  const prefillStarterPrompt = (prompt: string) => {
    store.getState().setDraft(1, prompt);
    store.getState().navigate({ kind: "room", roomId: 1 });
  };

  const activeInboundCount = live.inbound?.clients.filter((c) => c.active).length ?? 0;

  // Fetch persisted multi-account routing whenever a connector view opens in live mode.
  useEffect(() => {
    if (!isLive || !client || !multiConnector) return undefined;
    let active = true;
    client
      .getConnectorRouting(multiConnector)
      .then((routing) => {
        if (!active) return;
        setRoutingByConnector((prev) => ({ ...prev, [multiConnector]: routing }));
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [client, isLive, multiConnector]);

  const saveLiveRouting = async (connector: string, next: ConnectorRoutingView) => {
    if (!client) return;
    setRoutingByConnector((prev) => ({ ...prev, [connector]: next }));
    setSavingRouting(true);
    try {
      const saved = await client.putConnectorRouting(connector, {
        priorityOrder: next.priorityOrder,
        replyUsesOriginal: next.replyUsesOriginal,
        projectDefaults: next.projectDefaults,
        whenUnsure: next.whenUnsure,
      });
      setRoutingByConnector((prev) => ({ ...prev, [connector]: saved }));
    } catch (err) {
      pushToast({
        title: "Could not save account routing",
        description: err instanceof Error ? err.message : undefined,
        tone: "danger",
      });
    } finally {
      setSavingRouting(false);
    }
  };

  // Detail view (live or preview)
  if (isLive && detailId) {
    const initialConnection = live.connections.find((c) => c.id === detailId);
    const parentConn = detailParentConnector
      ? { connector: detailParentConnector, title: connectorDisplayTitle(detailParentConnector) }
      : undefined;
    const settingsAction =
      initialConnection?.kind === "ai"
        ? () => store.getState().navigate({ kind: "settings", pane: "account" })
        : initialConnection?.kind === "device"
          ? () => store.getState().navigate({ kind: "settings", pane: initialConnection.id.startsWith("chrome:") ? "chrome" : "devices" })
          : undefined;
    return (
      <ConnectionDetail
        connectionId={detailId}
        initialConnection={initialConnection}
        spaces={live.spaces}
        {...(parentConn ? { parentConnector: parentConn } : {})}
        onBack={() => {
          setDetailId(null);
          if (parentConn) {
            setMultiConnector(parentConn.connector);
            setDetailParentConnector(null);
          }
        }}
        onBackToApps={() => {
          setDetailId(null);
          setDetailParentConnector(null);
          setMultiConnector(null);
        }}
        onSignIn={settingsAction ?? (() => setDetailId(null))}
        {...(settingsAction ? { onSettings: settingsAction } : {})}
        onUpdated={() => {
          live.refresh().catch(() => undefined);
        }}
        onDeleted={() => {
          live.refresh().catch(() => undefined);
        }}
      />
    );
  }

  // Live multi-account connector view (C1)
  if (isLive && multiConnector) {
    const groupConns = live.connections.filter((c) => c.connector === multiConnector);
    const routing: ConnectorRoutingView = routingByConnector[multiConnector] ?? {
      connector: multiConnector,
      priorityOrder: groupConns.map((c) => c.id),
      replyUsesOriginal: true,
      projectDefaults: {},
      whenUnsure: "ask",
    };
    const accountCards: MultiAccountCardModel[] = groupConns.map((c) => ({
      id: c.id,
      label: c.label,
      detail: c.account || c.id,
      summary: summarizeLiveGroups(c),
      projectsLine: spaceBadgeText(c, live.spaces).join(", "),
      actionsThisWeek: c.actionsThisWeek,
      paused: c.state === "paused",
      readOnly: c.state === "read_only",
    }));
    const existingForAdd = groupConns.map((c) => ({
      id: c.id,
      label: c.label,
      summary: summarizeLiveGroups(c),
    }));
    return (
      <>
        <ConnectorMultiAccountView
          connector={multiConnector}
          title={connectorDisplayTitle(multiConnector)}
          categoryLabel={multiConnector === "gmail" || multiConnector === "outlook" || multiConnector === "imap" ? "Mail & chat" : "Apps"}
          accounts={accountCards}
          routing={routing}
          availableProjects={live.spaces.map((s) => s.name)}
          saving={savingRouting}
          onBack={() => setMultiConnector(null)}
          onOpenAccount={(id) => {
            setDetailParentConnector(multiConnector);
            setDetailId(id);
          }}
          onAddAccount={() => setAddAccountConnector(multiConnector)}
          onSaveRouting={(next) => {
            saveLiveRouting(multiConnector, next).catch(() => undefined);
          }}
        />
        <AddSecondAccountDialog
          open={Boolean(addAccountConnector)}
          connector={addAccountConnector ?? multiConnector}
          connectorTitle={connectorDisplayTitle(addAccountConnector ?? multiConnector)}
          existingAccounts={existingForAdd}
          spaces={live.spaces}
          projectSuggestions={live.spaces.map((s) => s.name)}
          onClose={() => setAddAccountConnector(null)}
          onAdded={() => {
            live.refresh().catch(() => undefined);
          }}
        />
      </>
    );
  }

  // Preview multi-account per-account drill-down (C2)
  const previewDrillAccount = !isLive && detailId ? previewMulti.accounts.find((a) => a.id === detailId) : undefined;
  if (previewDrillAccount) {
    return (
      <ConnectionDetail
        previewAccount={previewDrillAccount}
        parentConnector={{ connector: previewDrillAccount.connector, title: previewDrillAccount.connectorTitle }}
        onBack={() => {
          setDetailId(null);
          setMultiConnector(detailParentConnector ?? previewDrillAccount.connector);
          setDetailParentConnector(null);
        }}
        onBackToApps={() => {
          setDetailId(null);
          setDetailParentConnector(null);
          setMultiConnector(null);
        }}
        onSignIn={() => setDetailId(null)}
        onSettings={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: previewDrillAccount.connector })}
        onPreviewUpdate={(update) => updatePreviewAccount(previewDrillAccount.id, update)}
        onPreviewDisconnect={() => disconnectPreviewAccount(previewDrillAccount.id)}
      />
    );
  }

  // Preview multi-account connector view (C1)
  if (!isLive && multiConnector) {
    const groupAccounts = previewMulti.accounts.filter((a) => a.connector === multiConnector);
    const routing: ConnectorRoutingView = previewMulti.routingByConnector[multiConnector] ?? {
      connector: multiConnector,
      priorityOrder: groupAccounts.map((a) => a.id),
      replyUsesOriginal: true,
      projectDefaults: {},
      whenUnsure: "ask",
    };
    const accountCards: MultiAccountCardModel[] = groupAccounts.map((a) => ({
      id: a.id,
      label: a.label,
      detail: a.email,
      ...(a.tag ? { tag: a.tag } : {}),
      summary: a.summary,
      projectsLine: a.projects.join(", "),
      actionsThisWeek: a.actionsThisWeek,
      paused: a.paused,
      readOnly: a.readOnly,
    }));
    const existingForAdd = groupAccounts.map((a) => ({
      id: a.id,
      label: a.label,
      summary: a.summary,
    }));
    const projectPool = Array.from(new Set(previewMulti.spaces.flatMap((s) => s.projects)));
    return (
      <>
        <ConnectorMultiAccountView
          connector={multiConnector}
          title={connectorDisplayTitle(multiConnector)}
          categoryLabel={multiConnector === "gmail" ? "Mail & chat" : "Apps"}
          accounts={accountCards}
          routing={routing}
          availableProjects={projectPool}
          onBack={() => setMultiConnector(null)}
          onOpenAccount={(id) => {
            setDetailParentConnector(multiConnector);
            setDetailId(id);
          }}
          onAddAccount={() => setAddAccountConnector(multiConnector)}
          onSaveRouting={(next) => {
            const prevIds = routing.priorityOrder;
            if (prevIds.join("|") !== next.priorityOrder.join("|")) {
              reorderPreviewAccounts(multiConnector, next.priorityOrder);
            }
            updatePreviewRouting(multiConnector, {
              priorityOrder: next.priorityOrder,
              replyUsesOriginal: next.replyUsesOriginal,
              projectDefaults: next.projectDefaults,
              whenUnsure: next.whenUnsure,
            });
          }}
        />
        <AddSecondAccountDialog
          open={Boolean(addAccountConnector)}
          connector={addAccountConnector ?? multiConnector}
          connectorTitle={connectorDisplayTitle(addAccountConnector ?? multiConnector)}
          existingAccounts={existingForAdd}
          spaces={previewMulti.spaces}
          projectSuggestions={["Kitchen project", "Q1 plan", "Family", "Lisbon trip"]}
          onClose={() => setAddAccountConnector(null)}
        />
      </>
    );
  }

  const fallbackDetail = !isLive ? fallback.entries.find((e) => e.id === detailId && e.state !== "available") : undefined;
  if (fallbackDetail) {
    const { action } = fallbackDetail;
    const settings =
      action.kind === "ai"
        ? () => store.getState().navigate({ kind: "settings", pane: "account" })
        : action.kind === "plugin"
          ? () => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: action.pluginId })
          : undefined;
    return (
      <ConnectionDetail
        entry={fallbackDetail}
        onBack={() => setDetailId(null)}
        onSignIn={settings ?? (() => setConnecting(fallbackDetail))}
        {...(settings ? { onSettings: settings } : {})}
      />
    );
  }

  // ── Live Mode Rendering ────────────────────────────────────────────────────
  if (isLive) {
    const q = query.trim().toLowerCase();
    const matchesText = (text: string) => {
      if (!q) return true;
      const hay = text.toLowerCase();
      return q
        .split(/\s+/)
        .filter(Boolean)
        .every((w) => hay.includes(w));
    };

    const sortedConns = [...live.connections].sort((a, b) => {
      const rank = { needs_you: 0, connected: 1, read_only: 2, paused: 3, asleep: 4 } as Record<string, number>;
      return (rank[a.state] ?? 5) - (rank[b.state] ?? 5);
    });
    const appConns = sortedConns.filter((c) => c.kind !== "device");
    const deviceConns = sortedConns.filter((c) => c.kind === "device");
    const needsYouConns = sortedConns.filter((c) => c.state === "needs_you");
    const filteredAppConns = appConns.filter((c) => matchesText(`${c.label} ${c.connector} ${c.account ?? ""}`));
    const filteredDevices = deviceConns.filter((c) => matchesText(`${c.label} ${c.connector} ${c.account ?? ""}`));
    const unpairedChrome = live.discoveredChrome.filter(
      (p) => !p.paired && matchesText(`${p.name} ${p.browserLabel} ${p.gaiaEmail ?? ""}`),
    );
    const livePairedChrome = (Array.isArray(pairedChromeState) ? pairedChromeState : []).filter((p) =>
      matchesText(`${p.name} ${p.label} ${p.email ?? ""} ${p.machine ?? ""} chrome`),
    );
    const showLiveHands = Boolean(live.mac && matchesText("OpenSecond Hands mac desktop computer"));
    const liveMachines = live.machines.filter((m) => matchesText(`${m.name} ${m.id} ${m.host ?? ""} ${m.platform ?? ""}`));
    const machineKeys = new Set(live.machines.flatMap((m) => [m.id.toLowerCase(), m.name.toLowerCase()]));
    const extraRunners = live.runners.filter(
      (r) => !machineKeys.has(r.name.toLowerCase()) && matchesText(`${r.name} ${r.place ?? ""} ${r.platform ?? ""}`),
    );
    const firstTime = live.loaded && !q && sortedConns.every((c) => c.kind === "ai");

    const catalogEntries = live.catalog?.entries ?? [];
    const catalogCategories = live.catalog?.categories ?? [];
    const suggestedList = live.suggestions?.recommendedConnectors ?? [];
    const starterPrompts = live.suggestions?.starterPrompts ?? [];
    const addedMcpConns = live.connections.filter((c) => c.kind === "mcp");

    const inLivePick = (entry: CatalogEntry) => {
      if (pick === "all") return true;
      if (pick === "suggested") return suggestedList.some((s) => s.entry.id === entry.id);
      if (pick === "added") return entry.kind === "mcp" && entry.connected;
      return entry.category === pick;
    };

    const pickLabel =
      pick === "all"
        ? "All apps"
        : pick === "suggested"
          ? "Suggested for you"
          : pick === "requested"
            ? "Requested by you"
            : pick === "added"
              ? "MCP servers you added"
              : (catalogCategories.find((c) => c.id === pick)?.label ?? pick);

    const kpis = live.kpis;
    const isAiCategory = pick === "ai_models";

    return (
      <div data-testid="connections-page" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
        <header className="flex items-end justify-between gap-6 px-8 pt-7 pb-5">
          <div>
            <h1 className="text-screen-title font-semibold tracking-[-0.025em]">Apps</h1>
            <p className="mt-1 text-list text-[var(--eh-text-faint)]">
              {tab === "yours" && firstTime
                ? "Nothing connected yet"
                : "Everything in your life your assistant can reach, and what it may do there"}
            </p>
          </div>
          {tab === "browse" && !isAiCategory && (
            <Button variant="secondary" size="lg" data-testid="connections-add-mcp" onClick={() => setAddOpen(true)}>
              Add an MCP server
            </Button>
          )}
        </header>

        <div className="flex flex-wrap items-center gap-3 px-8 pb-4">
          <div role="tablist" aria-label="Apps" className="flex gap-1 rounded-full bg-[var(--eh-surface-raised)] p-[3px]">
            {(
              [
                ["yours", "Yours", sortedConns.length],
                ["browse", "Browse", catalogEntries.length],
              ] as const
            ).map(([id, label, n]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={tab === id}
                data-testid={`connections-tab-${id}`}
                onClick={() => {
                  setTab(id);
                  setPick("all");
                }}
                className={cn(
                  "inline-flex h-[30px] items-center gap-1.5 rounded-full px-3.5 text-list transition-colors",
                  tab === id
                    ? "bg-[var(--eh-bg)] font-semibold text-[var(--eh-text)]"
                    : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
              >
                {label}
                <span className="text-caption font-normal text-[var(--eh-text-faint)]">{n}</span>
              </button>
            ))}
          </div>

          <label className="flex h-[38px] min-w-[220px] flex-1 items-center gap-2.5 rounded-full border border-[var(--eh-border)] px-3.5 text-list text-[var(--eh-text-faint)] focus-within:border-[var(--eh-border-heavy)]">
            <Icon name="search" className="h-[15px] w-[15px]" />
            <input
              ref={searchRef}
              data-testid="connections-search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={
                tab === "yours"
                  ? "Search your connections and apps, or describe what you want done"
                  : `Search ${catalogEntries.length} apps, AI agents and MCP servers, or describe what you want done`
              }
              className="min-w-0 flex-1 bg-transparent text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
            />
            <kbd className="rounded-[5px] border border-[var(--eh-border)] px-1.5 py-0.5 font-sans text-caption">/</kbd>
          </label>
        </div>

        {live.spaces.length > 0 && (
          <SpaceChips
            className="px-8 pb-3"
            testId="connections-space-filter"
            chipTestIdPrefix="connections-space"
            spaces={live.spaces}
            selected={selectedSpaceId !== null ? [selectedSpaceId] : []}
            onToggle={setSelectedSpaceId}
            allSpaces={{
              active: selectedSpaceId === null,
              testId: "connections-space-all",
              onSelect: () => setSelectedSpaceId(null),
            }}
          />
        )}

        <div className="flex min-h-0 flex-1 border-t border-[var(--eh-border-subtle)]">
          {tab === "yours" && firstTime ? (
            <FirstTime
              orbit={["gmail", "google-calendar", "whatsapp", "google-drive"]
                .map((id) => catalogEntries.find((c) => c.id === id))
                .filter((e): e is CatalogEntry => Boolean(e))
                .map((e) => ({ id: e.id, mark: markForConnector(e.id, e.kind) }))}
              tiles={[
                { id: "gmail", name: "Email", detail: "Gmail, Outlook or IMAP · find bookings, draft replies" },
                { id: "google-calendar", name: "Calendar", detail: "Plan your week and find free time" },
                { id: "whatsapp", name: "WhatsApp", detail: "Get pinged when something needs you" },
              ]
                .map((t) => {
                  const e = catalogEntries.find((c) => c.id === t.id);
                  return e ? { ...t, mark: markForConnector(e.id, e.kind), onOpen: () => openCatalogEntry(e) } : null;
                })
                .filter((x): x is NonNullable<typeof x> => Boolean(x))}
              footnote={
                catalogEntries.length > 0
                  ? `${catalogEntries.length} apps and connectors, plus anything with an MCP server`
                  : "Plus anything with an MCP server"
              }
              onBrowse={() => setTab("browse")}
            />
          ) : tab === "yours" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-8 pt-[18px] pb-6">
              <div className="mt-1 mb-1.5 flex flex-wrap gap-7 text-list text-[var(--eh-text-muted)]">
                <span data-testid="connections-stat-connected">
                  <b className="mr-1 font-semibold text-[var(--eh-text)]">{kpis?.connected ?? "—"}</b>connected
                </span>
                <span data-testid="connections-stat-needs-you">
                  <b className="mr-1 font-semibold text-[var(--eh-text)]">{kpis?.needsYou ?? "—"}</b>
                  {kpis?.needsYou === 1 ? "needs you" : "need you"}
                </span>
                <span data-testid="connections-stat-actions">
                  <b className="mr-1 font-semibold text-[var(--eh-text)]">{kpis?.actionsThisWeek ?? "—"}</b>actions this week
                </span>
                <span data-testid="connections-stat-unapproved">
                  <b className="mr-1 font-semibold text-[var(--eh-text)]">{kpis?.sentWithoutOk ?? "—"}</b>sent without your OK
                </span>
              </div>

              {needsYouConns[0] && (
                <div
                  data-testid="connections-needs-banner"
                  className="mt-[18px] flex items-center gap-3.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] py-3 pr-3 pl-4 text-list"
                >
                  <b className="font-semibold">{needsYouConns[0].label}</b>
                  <span className="min-w-0 flex-1 truncate text-[var(--eh-text-muted)]">
                    {needsYouConns[0].alert?.title ?? needsYouConns[0].health?.lastError ?? "Needs attention"}
                  </span>
                  <Button variant="primary" size="lg" onClick={() => setDetailId(needsYouConns[0]!.id)}>
                    Fix
                  </Button>
                </div>
              )}

              <AppsViewSwitcher view={viewMode} onChange={setViewMode} onNewSpace={() => setCreateSpaceOpen(true)} />

              {viewMode === "space" ? (
                <AppsBySpaceView
                  cards={live.spaces.map((space): SpaceCardModel => {
                    const spaceConns = filteredAppConns.filter((c) => c.allSpaces || c.spaces.includes(space.id));
                    const spaceConnIds = new Set(spaceConns.map((c) => c.id));
                    const projectSet = new Set<string>();
                    for (const routing of Object.values(routingByConnector)) {
                      for (const [projectName, connId] of Object.entries(routing.projectDefaults ?? {})) {
                        if (spaceConnIds.has(connId)) projectSet.add(projectName);
                      }
                    }
                    return {
                      id: space.id,
                      name: space.name,
                      subtitle: `${space.personal ? "Default" : space.description || "Space"} · ${spaceConns.length} ${spaceConns.length === 1 ? "account" : "accounts"}`,
                      accounts: spaceConns.map((c) => ({
                        key: c.id,
                        connector: c.connector,
                        title: connectorDisplayTitle(c.connector, c.label),
                        detail: c.account || c.label,
                        account: c.account ?? null,
                        statusLabel:
                          c.state === "paused"
                            ? "Paused"
                            : c.state === "needs_you"
                              ? "Needs you"
                              : c.state === "read_only"
                                ? "Read only"
                                : "Connected",
                        onClick: () => {
                          const siblings = live.connections.filter((x) => x.connector === c.connector);
                          if (siblings.length > 1) setMultiConnector(c.connector);
                          else setDetailId(c.id);
                        },
                      })),
                      projects: Array.from(projectSet).sort((a, b) => a.localeCompare(b)),
                      onEdit: () => setEditingSpace(space),
                    };
                  })}
                />
              ) : viewMode === "app" ? (
                <AppsByAppView
                  groups={Array.from(
                    filteredAppConns.reduce((map, conn) => {
                      const list = map.get(conn.connector) ?? [];
                      list.push(conn);
                      map.set(conn.connector, list);
                      return map;
                    }, new Map<string, ConnectionView[]>()),
                  ).map(([connector, list]): AppGroupCardModel => {
                    const order = routingByConnector[connector]?.priorityOrder ?? [];
                    const sorted = [...list].sort((a, b) => {
                      const ia = order.indexOf(a.id);
                      const ib = order.indexOf(b.id);
                      return (ia === -1 ? 999 : ia) - (ib === -1 ? 999 : ib);
                    });
                    return {
                      connector,
                      title: connectorDisplayTitle(connector, sorted[0]?.label),
                      subtitle:
                        sorted.length > 1
                          ? `${sorted.length} connected accounts · click to manage rules`
                          : sorted[0]?.account || sorted[0]?.connector || "",
                      kind: sorted[0]?.kind,
                      canAddAccount: MULTI_ACCOUNT_CONNECTORS.has(connector),
                      onOpenGroup: () => {
                        if (sorted.length > 1) setMultiConnector(connector);
                        else if (sorted[0]) setDetailId(sorted[0].id);
                      },
                      onAddAccount: () => setAddAccountConnector(connector),
                      accounts: sorted.map((c, idx) => ({
                        id: c.id,
                        label: c.label,
                        detail: c.account || c.id,
                        isDefault: idx === 0 && sorted.length > 1,
                        spaceTags: spaceBadgeText(c, live.spaces),
                        statusLabel:
                          c.state === "paused"
                            ? "Paused"
                            : c.state === "needs_you"
                              ? "Needs you"
                              : c.state === "read_only"
                                ? "Read only"
                                : "Connected",
                        onOpen: () => {
                          if (sorted.length > 1) setDetailParentConnector(connector);
                          setDetailId(c.id);
                        },
                      })),
                    };
                  })}
                />
              ) : (
                <>
                  <SectionLabel label="Connected" />
                  <TileGrid>
                    {filteredAppConns.map((conn) => {
                      const badges = spaceBadgeText(conn, live.spaces);
                      const siblings = live.connections.filter((x) => x.connector === conn.connector);
                      return (
                        <ConnectionTile
                          key={conn.id}
                          entry={{
                            id: conn.id,
                            name: conn.label,
                            detail: conn.account || conn.health?.lastError || conn.connector,
                            state: liveStatusToEntryState(conn.state),
                            readOnly: conn.state === "read_only",
                            mark: markForConnector(conn.connector, conn.kind),
                          }}
                          meta={
                            <>
                              {badges.map((b) => (
                                <span
                                  key={b}
                                  className="rounded-full border border-[var(--eh-border-heavy)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)]"
                                >
                                  {b}
                                </span>
                              ))}
                              {siblings.length > 1 && (
                                <span className="text-micro text-[var(--eh-text-faint)]">{siblings.length} accounts</span>
                              )}
                              {conn.actionsThisWeek > 0 && (
                                <span className="text-micro text-[var(--eh-text-faint)] tabular-nums">{conn.actionsThisWeek}/wk</span>
                              )}
                            </>
                          }
                          onOpen={() => {
                            if (siblings.length > 1) setMultiConnector(conn.connector);
                            else setDetailId(conn.id);
                          }}
                        />
                      );
                    })}
                  </TileGrid>
                </>
              )}

              <SectionLabel label="Your computer" note="What your assistant can use on your own machines" />
              <div
                data-testid="connections-computer"
                className="overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
              >
                {filteredDevices.map((conn) => {
                  const badges = spaceBadgeText(conn, live.spaces);
                  const online = conn.state === "connected" || conn.state === "read_only";
                  return (
                    <button
                      key={conn.id}
                      type="button"
                      data-testid={`connection-device-${conn.id}`}
                      onClick={() => setDetailId(conn.id)}
                      className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left last:border-b-0"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center">
                        <EntryMark mark={markForConnector(conn.connector, conn.kind)} size="xs" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-body-lg text-[var(--eh-text)]">{conn.label}</span>
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">{conn.account || conn.connector}</span>
                      </span>
                      <span className="flex shrink-0 items-center gap-2.5 text-caption text-[var(--eh-text-faint)]">
                        {badges.map((b) => (
                          <span
                            key={b}
                            className="rounded-full border border-[var(--eh-border-heavy)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-text-muted)]"
                          >
                            {b}
                          </span>
                        ))}
                        <span className="flex items-center gap-1.5">
                          <span
                            className={cn(
                              "h-[7px] w-[7px] rounded-full",
                              online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]",
                            )}
                          />
                          {conn.state === "needs_you" ? "Needs you" : conn.state === "paused" ? "Paused" : online ? "Online" : "Asleep"}
                        </span>
                      </span>
                    </button>
                  );
                })}
                {livePairedChrome.map((p) => {
                  const detailParts = [
                    p.machine ? `On ${p.machine}` : null,
                    p.email || null,
                    p.paused ? "Paused" : null,
                    p.outdated ? "Update available" : null,
                  ].filter(Boolean);
                  return (
                    <button
                      key={`chrome-${p.id}`}
                      type="button"
                      data-testid={`live-chrome-profile-${p.id}`}
                      onClick={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}
                      className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center">
                        <img src={chromeLogo} alt="" className="h-[22px] w-[22px]" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-body-lg text-[var(--eh-text)]">Chrome · {p.label || p.name}</span>
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">
                          {detailParts.join(" · ") || "Paired Chrome profile"}
                        </span>
                      </span>
                      <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
                        <span
                          className={cn(
                            "h-[7px] w-[7px] rounded-full",
                            p.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]",
                          )}
                        />
                        {p.connected ? "Online" : "Asleep"}
                      </span>
                    </button>
                  );
                })}
                {unpairedChrome.map((p) => {
                  const key = `${p.browser}:${p.profileDir}`;
                  return (
                    <div
                      key={key}
                      data-testid={`discovered-chrome-profile-${p.browser}-${p.profileDir}`}
                      className="flex items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center">
                        <img src={chromeLogo} alt="" className="h-[22px] w-[22px]" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-body-lg text-[var(--eh-text)]">
                          {p.browserLabel} · {p.name}
                        </span>
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">
                          {[p.gaiaEmail, p.machine].filter(Boolean).join(" · ") || "Detected on this computer"}
                        </span>
                      </span>
                      <Button
                        variant="secondary"
                        size="sm"
                        loading={pairingProfile === key}
                        onClick={() => {
                          pairDiscoveredChrome(p).catch(() => undefined);
                        }}
                      >
                        Pair
                      </Button>
                    </div>
                  );
                })}
                {showLiveHands && live.mac && (
                  <button
                    type="button"
                    data-testid="live-hands-row"
                    onClick={() => store.getState().navigate({ kind: "settings", pane: "devices" })}
                    className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left"
                  >
                    <span className="grid h-7 w-7 shrink-0 place-items-center text-[var(--eh-text-muted)]">
                      <Icon name="laptop" className="h-[20px] w-[20px]" />
                    </span>
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="truncate text-body-lg text-[var(--eh-text)]">OpenSecond Hands</span>
                      <span className="truncate text-caption text-[var(--eh-text-faint)]">
                        {!live.mac.online
                          ? "Offline"
                          : live.mac.locked
                            ? "Locked"
                            : typeof live.mac.idle === "number"
                              ? `Idle ${live.mac.idle}s`
                              : "Desktop control active"}
                      </span>
                    </span>
                    <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
                      <span
                        className={cn(
                          "h-[7px] w-[7px] rounded-full",
                          live.mac.online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]",
                        )}
                      />
                      {live.mac.online ? "Online" : "Asleep"}
                    </span>
                  </button>
                )}
                {liveMachines.map((m) => {
                  const online = m.state !== "offline" && m.state !== "stale";
                  const label =
                    m.state === "warn"
                      ? "Warn"
                      : m.state === "low"
                        ? "Low"
                        : m.state === "offline" || m.state === "stale"
                          ? "Asleep"
                          : "Online";
                  const summary = [
                    m.platform || null,
                    typeof m.cpu?.usage === "number" ? `CPU ${Math.round(m.cpu.usage)}%` : null,
                    m.sessions?.length ? `${m.sessions.length} ${m.sessions.length === 1 ? "session" : "sessions"}` : null,
                    m.warnings?.[0]?.text || null,
                  ]
                    .filter(Boolean)
                    .join(" · ");
                  return (
                    <button
                      key={`machine-${m.id}`}
                      type="button"
                      data-testid={`live-machine-row-${m.id}`}
                      onClick={() => store.getState().navigate({ kind: "machines" })}
                      className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center text-[var(--eh-text-muted)]">
                        <Icon name="server" className="h-[20px] w-[20px]" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-body-lg text-[var(--eh-text)]">{m.name}</span>
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">{summary || m.status}</span>
                      </span>
                      <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
                        <span
                          className={cn("h-[7px] w-[7px] rounded-full", online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]")}
                        />
                        {label}
                      </span>
                    </button>
                  );
                })}
                {extraRunners.map((r) => {
                  const summary = [r.platform || null, r.version || null, r.engines?.length ? `${r.engines.length} engines` : null]
                    .filter(Boolean)
                    .join(" · ");
                  return (
                    <button
                      key={`runner-${r.name}`}
                      type="button"
                      data-testid={`live-runner-row-${r.name}`}
                      onClick={() => store.getState().navigate({ kind: "machines" })}
                      className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center text-[var(--eh-text-muted)]">
                        <Icon name="terminal" className="h-[20px] w-[20px]" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-body-lg text-[var(--eh-text)]">{r.place || r.name}</span>
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">{summary || "Paired runner"}</span>
                      </span>
                      <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
                        <span
                          className={cn(
                            "h-[7px] w-[7px] rounded-full",
                            r.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]",
                          )}
                        />
                        {r.connected ? "Online" : "Asleep"}
                      </span>
                    </button>
                  );
                })}
                <div className="flex flex-wrap items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5">
                  <span className="grid h-7 w-7 shrink-0 place-items-center text-[var(--eh-text-faint)]">
                    <Icon name="plus" className="h-4 w-4" />
                  </span>
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="text-body-lg">Add a browser or computer</span>
                    <span className="text-caption text-[var(--eh-text-faint)]">
                      Install the OpenSecond extension in another Chrome profile, or pair another computer
                    </span>
                  </span>
                  <Button variant="secondary" size="lg" onClick={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}>
                    Add
                  </Button>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
                  <span className="text-caption text-[var(--eh-text-faint)]">Move this server or set up a self-hosted cloud host</span>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      variant="secondary"
                      size="sm"
                      data-testid="connections-provision-cloud-btn"
                      iconLeft={<Icon name="cloud" className="h-3.5 w-3.5" />}
                      onClick={() => setProvisionOpen(true)}
                    >
                      Set up cloud server
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      data-testid="connections-move-server-btn"
                      iconLeft={<Icon name="arrow-left-right" className="h-3.5 w-3.5" />}
                      onClick={() => setMoveOpen(true)}
                    >
                      Move server
                    </Button>
                  </div>
                </div>
              </div>

              <SectionLabel
                label="Suggested for you"
                note={
                  <button type="button" className="hover:text-[var(--eh-text)]" onClick={() => setTab("browse")}>
                    Ranked from your activity · Browse all {catalogEntries.length}
                  </button>
                }
              />
              <TileGrid>
                {suggestedList.slice(0, 3).map((sug) => (
                  <ConnectionTile
                    key={sug.entry.id}
                    entry={{
                      id: sug.entry.id,
                      name: sug.entry.title,
                      detail: sug.reason || sug.entry.description,
                      state: "available",
                      mark: markForConnector(sug.entry.id, sug.entry.kind),
                    }}
                    onOpen={() => openCatalogEntry(sug.entry)}
                  />
                ))}
                <ConnectionTile entry={{ ...ANYTHING_ELSE, mark: { icon: "plus" } }} onOpen={() => setAddOpen(true)} />
              </TileGrid>

              {starterPrompts.length > 0 && (
                <>
                  <SectionLabel label="Try asking" />
                  <div data-testid="connections-starter-prompts" className="mt-2 flex flex-wrap gap-2">
                    {starterPrompts.slice(0, 6).map((sp) => (
                      <button
                        key={`${sp.connectionId}-${sp.prompt}`}
                        type="button"
                        onClick={() => prefillStarterPrompt(sp.prompt)}
                        className="rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-3.5 py-1.5 text-caption text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)]"
                      >
                        “{sp.prompt}”
                      </button>
                    ))}
                  </div>
                </>
              )}
            </div>
          ) : (
            <>
              <nav
                aria-label="Categories"
                className="w-[232px] shrink-0 overflow-y-auto border-r border-[var(--eh-border-subtle)] px-3 py-4"
              >
                <RailItem on={pick === "all"} label="All" n={catalogEntries.length} onClick={() => setPick("all")} />
                <RailItem
                  testId="connections-cat-suggested"
                  on={pick === "suggested"}
                  label="Suggested for you"
                  n={suggestedList.length}
                  onClick={() => setPick("suggested")}
                />
                <p className="mx-2.5 mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
                  Categories
                </p>
                {catalogCategories.map((c) => (
                  <RailItem
                    key={c.id}
                    testId={`connections-cat-${c.id}`}
                    on={pick === c.id}
                    label={c.label}
                    n={c.count}
                    onClick={() => setPick(c.id)}
                  />
                ))}
                <p className="mx-2.5 mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Other</p>
                <RailItem on={pick === "added"} label="MCP servers you added" n={addedMcpConns.length} onClick={() => setPick("added")} />
                <RailItem
                  testId="connections-cat-requested"
                  on={pick === "requested"}
                  label="Requested by you"
                  n={live.requests.length}
                  onClick={() => setPick("requested")}
                />
              </nav>

              {pick === "requested" ? (
                <div data-testid="connections-requests" className="min-h-0 flex-1 overflow-y-auto px-10 py-6">
                  <div className="max-w-[720px]">
                    <h2 className="text-card-title font-semibold tracking-[-0.01em]">Requested by you</h2>
                    <p className="mt-1 text-list text-[var(--eh-text-muted)]">
                      Ask for an app or MCP server that is not in the catalog yet.
                    </p>
                    <form
                      data-testid="connector-request-form"
                      onSubmit={(e) => {
                        e.preventDefault();
                        submitRequest().catch(() => undefined);
                      }}
                      className="mt-5 flex flex-col gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-4"
                    >
                      <Input
                        label="App or server name"
                        data-testid="connector-request-name"
                        value={reqName}
                        onChange={(e) => setReqName(e.target.value)}
                        placeholder="e.g. Linear Enterprise"
                      />
                      <Input
                        label="URL (optional)"
                        data-testid="connector-request-url"
                        value={reqUrl}
                        onChange={(e) => setReqUrl(e.target.value)}
                        placeholder="https://..."
                      />
                      <Input
                        label="Notes (optional)"
                        value={reqNotes}
                        onChange={(e) => setReqNotes(e.target.value)}
                        placeholder="What you want to do with it"
                      />
                      <div className="flex justify-end">
                        <Button
                          type="submit"
                          variant="primary"
                          size="md"
                          data-testid="connector-request-submit"
                          disabled={!reqName.trim() || reqSaving}
                          loading={reqSaving}
                        >
                          Request connector
                        </Button>
                      </div>
                    </form>

                    <SectionLabel label="Your requests" note={live.requests.length} />
                    {live.requests.length === 0 ? (
                      <p className="border-t border-[var(--eh-border-subtle)] py-4 text-caption text-[var(--eh-text-faint)]">
                        No requests yet.
                      </p>
                    ) : (
                      live.requests.map((req) => (
                        <div
                          key={req.id}
                          data-testid={`connector-request-row-${req.id}`}
                          className="flex items-center gap-3 border-t border-[var(--eh-border-subtle)] py-3.5"
                        >
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-2">
                              <span className="text-body-lg font-medium">{req.name}</span>
                              <Badge tone="neutral">{req.status}</Badge>
                            </div>
                            {(req.url || req.notes) && (
                              <div className="truncate text-caption text-[var(--eh-text-faint)]">
                                {[req.url, req.notes].filter(Boolean).join(" · ")}
                              </div>
                            )}
                          </div>
                          <Button
                            variant="ghost"
                            size="sm"
                            data-testid={`connector-request-withdraw-${req.id}`}
                            onClick={() => {
                              withdrawRequest(req.id).catch(() => undefined);
                            }}
                          >
                            Withdraw
                          </Button>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              ) : isAiCategory ? (
                <AiCategory
                  items={catalogEntries
                    .filter((e) => e.category === "ai_models")
                    .map((e) => ({
                      id: e.id,
                      title: e.title,
                      detail: e.description,
                      connected: e.connected,
                      mark: markForConnector(e.id, e.kind),
                      onOpen: () => openCatalogEntry(e),
                    }))}
                  activeInboundCount={activeInboundCount}
                  memoryConfig={live.memoryConfig}
                  onUseElsewhere={() => setInboundOpen(true)}
                />
              ) : (
                <div className="min-h-0 flex-1 overflow-y-auto px-8 pb-6">
                  {pick === "all" && catalogEntries.some((e) => e.category === "ai_models") && (
                    <>
                      <SectionLabel label="AI assistants & agents" note="Hand work to them, or let them reach your assistant" />
                      <TileGrid>
                        {catalogEntries
                          .filter((e) => e.category === "ai_models")
                          .sort((a, b) => Number(b.connected) - Number(a.connected))
                          .slice(0, 4)
                          .map((cat) => (
                            <ConnectionTile
                              key={cat.id}
                              entry={{
                                id: cat.id,
                                name: cat.title,
                                detail: cat.description,
                                state: cat.connected ? "connected" : "available",
                                mark: markForConnector(cat.id, cat.kind),
                              }}
                              onOpen={() => openCatalogEntry(cat)}
                            />
                          ))}
                      </TileGrid>
                    </>
                  )}
                  <SectionLabel
                    label={pickLabel}
                    note={`${catalogEntries.filter((e) => e.category !== "ai_models" && inLivePick(e)).length}`}
                  />
                  <div className="grid grid-cols-1 gap-x-7 md:grid-cols-2 lg:grid-cols-3">
                    {catalogEntries
                      .filter((e) => e.category !== "ai_models" && inLivePick(e))
                      .map((cat) => (
                        <AppRow
                          key={cat.id}
                          entry={{
                            id: cat.id,
                            name: cat.title,
                            detail: cat.description,
                            state: cat.connected ? "connected" : "available",
                            mark: markForConnector(cat.id, cat.kind),
                          }}
                          onOpen={() => openCatalogEntry(cat)}
                        />
                      ))}
                    <AppRow
                      entry={{
                        id: "add-mcp",
                        name: "Can't find it?",
                        detail: "Add any MCP server by URL",
                        state: "available",
                        mark: { icon: "plus" },
                      }}
                      onOpen={() => setAddOpen(true)}
                    />
                  </div>
                </div>
              )}
            </>
          )}
        </div>

        <AddMcpServerDialog
          open={addOpen}
          onOpenChange={setAddOpen}
          spaces={live.spaces}
          defaultSpaceId={selectedSpaceId ?? 1}
          onAdded={() => {
            live.refresh().catch(() => undefined);
          }}
        />
        <ConnectFlowDialog
          entry={null}
          catalogEntry={connectingCatalog}
          spaces={live.spaces}
          defaultSpaceId={selectedSpaceId ?? 1}
          onConnected={() => {
            live.refresh().catch(() => undefined);
          }}
          onClose={() => setConnectingCatalog(null)}
        />
        {inboundOpen && (
          <Suspense fallback={null}>
            <LazyInboundMcpDialog
              open={inboundOpen}
              onOpenChange={setInboundOpen}
              spaces={live.spaces}
              onChanged={() => {
                live.refresh().catch(() => undefined);
              }}
            />
          </Suspense>
        )}
        {moveOpen && (
          <Suspense fallback={null}>
            <LazyMoveServerDialog
              open={moveOpen}
              onOpenChange={setMoveOpen}
              onCompleted={() => {
                live.refresh().catch(() => undefined);
                store
                  .getState()
                  .refreshRoomState()
                  .catch(() => undefined);
              }}
            />
          </Suspense>
        )}
        {provisionOpen && (
          <Suspense fallback={null}>
            <LazyCloudProvisionerDialog
              open={provisionOpen}
              onOpenChange={setProvisionOpen}
              onProvisioned={() => {
                live.refresh().catch(() => undefined);
              }}
            />
          </Suspense>
        )}
        {createSpaceOpen && (
          <Suspense fallback={null}>
            <LazyCreateSpaceDialog
              open={createSpaceOpen}
              onOpenChange={setCreateSpaceOpen}
              onCreated={() => {
                live.refresh().catch(() => undefined);
              }}
            />
          </Suspense>
        )}
        <EditSpaceDialog
          space={editingSpace}
          onClose={() => setEditingSpace(null)}
          onSaved={() => {
            live.refresh().catch(() => undefined);
          }}
        />
        <AddSecondAccountDialog
          open={Boolean(addAccountConnector)}
          connector={addAccountConnector ?? "gmail"}
          connectorTitle={connectorDisplayTitle(addAccountConnector ?? "gmail")}
          existingAccounts={live.connections
            .filter((c) => c.connector === (addAccountConnector ?? "gmail"))
            .map((c) => ({ id: c.id, label: c.label, summary: summarizeLiveGroups(c) }))}
          spaces={live.spaces}
          projectSuggestions={live.spaces.map((s) => s.name)}
          onClose={() => setAddAccountConnector(null)}
          onAdded={() => {
            live.refresh().catch(() => undefined);
          }}
        />
      </div>
    );
  }

  // ── Preview / Offline Fallback Rendering ───────────────────────────────────
  const inPick = (e: DirectoryEntry) =>
    pick === "all" ? true : pick === "suggested" ? !!e.suggested : pick === "requested" ? !!e.requested : e.category === pick;
  const pickLabel =
    pick === "all"
      ? "All apps"
      : pick === "suggested"
        ? "Suggested for you"
        : pick === "requested"
          ? "Requested by you"
          : (CATEGORIES.find((c) => c.id === pick)?.label ?? "");
  const stats = weeklyStats(isPreview);

  const yours = yoursOf(fallback.entries);
  const shown = fallback.entries.filter((e) => matchesEntry(e, query));
  const needsYou = yours.filter((e) => e.state === "attention");
  const apps = yours.filter((e) => !COMPUTER.has(e.id));
  const firstTime = fallback.loaded && !query && apps.every((e) => e.category === "ai");
  const counts = new Map<CategoryId, number>();
  for (const e of fallback.entries) counts.set(e.category, (counts.get(e.category) ?? 0) + 1);

  const placeholder =
    tab === "yours"
      ? `Search your connections and ${fallback.entries.length - yours.length} more, or describe what you want done`
      : pick === "all"
        ? `Search ${fallback.entries.length} apps, AI agents and MCP servers, or describe what you want done`
        : `Search ${pickLabel.replace("&", "and")}`;

  return (
    <div data-testid="connections-page" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <header className="flex items-end justify-between gap-6 px-8 pt-7 pb-5">
        <div>
          <h1 className="text-screen-title font-semibold tracking-[-0.025em]">Apps</h1>
          <p className="mt-1 text-list text-[var(--eh-text-faint)]">
            {tab === "yours" && firstTime
              ? "Nothing connected yet"
              : "Everything in your life your assistant can reach, and what it may do there"}
          </p>
        </div>
        {tab === "browse" && pick !== "ai" && (
          <Button variant="secondary" size="lg" data-testid="connections-add-mcp" onClick={() => setAddOpen(true)}>
            Add an MCP server
          </Button>
        )}
      </header>

      <div className="flex items-center gap-3 px-8 pb-4">
        <div role="tablist" aria-label="Apps" className="flex gap-1 rounded-full bg-[var(--eh-surface-raised)] p-[3px]">
          {(
            [
              ["yours", "Yours", yours.length],
              ["browse", "Browse", fallback.entries.length],
            ] as const
          ).map(([id, label, n]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              data-testid={`connections-tab-${id}`}
              onClick={() => {
                setTab(id);
                setPick("all");
              }}
              className={cn(
                "inline-flex h-[30px] items-center gap-1.5 rounded-full px-3.5 text-list transition-colors",
                tab === id
                  ? "bg-[var(--eh-bg)] font-semibold text-[var(--eh-text)]"
                  : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
              )}
            >
              {label}
              <span className="text-caption font-normal text-[var(--eh-text-faint)]">{n}</span>
            </button>
          ))}
        </div>
        <label className="flex h-[38px] flex-1 items-center gap-2.5 rounded-full border border-[var(--eh-border)] px-3.5 text-list text-[var(--eh-text-faint)] focus-within:border-[var(--eh-border-heavy)]">
          <Icon name="search" className="h-[15px] w-[15px]" />
          <input
            ref={searchRef}
            data-testid="connections-search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={placeholder}
            className="min-w-0 flex-1 bg-transparent text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
          />
          <kbd className="rounded-[5px] border border-[var(--eh-border)] px-1.5 py-0.5 font-sans text-caption">/</kbd>
        </label>
      </div>

      <div className="flex min-h-0 flex-1 border-t border-[var(--eh-border-subtle)]">
        {tab === "yours" && firstTime ? (
          <FirstTime
            orbit={["gmail", "calendar", "whatsapp", "googledrive"]
              .map((id) => fallback.entries.find((e) => e.id === id))
              .filter((e): e is DirectoryEntry => Boolean(e))
              .map((e) => ({ id: e.id, mark: e.mark }))}
            tiles={[
              { id: "gmail", name: "Email", detail: "Gmail, Outlook or iCloud · find bookings, draft replies" },
              { id: "calendar", name: "Calendar", detail: "Plan your week and find free time" },
              { id: "whatsapp", name: "WhatsApp", detail: "Get pinged when something needs you" },
            ]
              .map((t) => {
                const e = fallback.entries.find((x) => x.id === t.id);
                return e ? { ...t, mark: e.mark, onOpen: () => openFallback(e) } : null;
              })
              .filter((x): x is NonNullable<typeof x> => Boolean(x))}
            footnote={`Over ${Math.floor(fallback.entries.length / 10) * 10} apps, plus anything with an MCP server`}
            onBrowse={() => setTab("browse")}
          />
        ) : tab === "yours" ? (
          <div className="min-h-0 flex-1 overflow-y-auto px-8 pt-[18px] pb-6">
            <div className="mt-1 mb-1.5 flex gap-7 text-list text-[var(--eh-text-muted)]">
              <span>
                <b className="mr-1 font-semibold text-[var(--eh-text)]">{apps.filter((e) => e.state === "connected").length}</b>connected
              </span>
              <span>
                <b className="mr-1 font-semibold text-[var(--eh-text)]">{needsYou.length}</b>
                {needsYou.length === 1 ? "needs you" : "need you"}
              </span>
              <span data-testid="connections-stat-actions">
                <b className="mr-1 font-semibold text-[var(--eh-text)]">{stats?.actions ?? "—"}</b>actions this week
              </span>
              <span data-testid="connections-stat-unapproved">
                <b className="mr-1 font-semibold text-[var(--eh-text)]">{stats?.sentWithoutOk ?? "—"}</b>sent without your OK
              </span>
            </div>
            {needsYou[0] && (
              <div
                data-testid="connections-needs-banner"
                className="mt-[18px] flex items-center gap-3.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] py-3 pr-3 pl-4 text-list"
              >
                <b className="font-semibold">{needsYou[0].name}</b>
                <span className="min-w-0 flex-1 truncate text-[var(--eh-text-muted)]">{needsYou[0].problem}</span>
                <Button variant="primary" size="lg" onClick={() => openFallback(needsYou[0]!)}>
                  Fix
                </Button>
              </div>
            )}
            <AppsViewSwitcher view={viewMode} onChange={setViewMode} onNewSpace={() => setCreateSpaceOpen(true)} />
            {viewMode === "space" ? (
              <AppsBySpaceView
                cards={previewMulti.spaces.map((space): SpaceCardModel => {
                  const spaceAccounts = previewMulti.spaceAccounts.filter((sa) => sa.spaceId === space.id);
                  return {
                    id: space.id,
                    name: space.name,
                    subtitle: `${space.personal ? "Default" : space.description || "Job"} · ${space.projects.length} ${space.projects.length === 1 ? "project" : "projects"}`,
                    accounts: spaceAccounts.map((sa) => ({
                      key: sa.id,
                      connector: sa.connector,
                      title: sa.appTitle,
                      detail: sa.detail,
                      statusLabel: sa.statusLabel,
                      onClick: () => {
                        if (sa.connector === "gmail") setMultiConnector("gmail");
                        else if (sa.connectionId) setDetailId(sa.connectionId);
                      },
                    })),
                    projects: space.projects,
                    onEdit: () => setEditingSpace(space),
                  };
                })}
              />
            ) : viewMode === "app" ? (
              <AppsByAppView
                groups={[
                  {
                    connector: "gmail",
                    title: "Gmail",
                    subtitle: `${previewMulti.accounts.filter((a) => a.connector === "gmail").length} accounts · One connection, one set of rules for each account`,
                    kind: "app",
                    canAddAccount: true,
                    onOpenGroup: () => setMultiConnector("gmail"),
                    onAddAccount: () => setAddAccountConnector("gmail"),
                    accounts: (() => {
                      const gmailAccounts = previewMulti.accounts.filter((a) => a.connector === "gmail");
                      const order = previewMulti.routingByConnector.gmail?.priorityOrder ?? [];
                      return [...gmailAccounts]
                        .sort((a, b) => {
                          const ia = order.indexOf(a.id);
                          const ib = order.indexOf(b.id);
                          return (ia === -1 ? 999 : ia) - (ib === -1 ? 999 : ib);
                        })
                        .map((a, idx) => ({
                          id: a.id,
                          label: a.label,
                          detail: a.email,
                          isDefault: idx === 0,
                          spaceTags: a.projects,
                          statusLabel: a.paused ? "Paused" : a.readOnly ? "Read only" : "Connected",
                          onOpen: () => {
                            setDetailParentConnector("gmail");
                            setDetailId(a.id);
                          },
                        }));
                    })(),
                  },
                  ...apps
                    .filter((e) => e.id !== "gmail" && matchesEntry(e, query))
                    .map((e): AppGroupCardModel => ({
                      connector: e.id,
                      title: e.name,
                      subtitle: e.detail,
                      canAddAccount: MULTI_ACCOUNT_CONNECTORS.has(e.id),
                      onOpenGroup: () => openFallback(e),
                      onAddAccount: () => setAddAccountConnector(e.id),
                      accounts: [
                        {
                          id: e.id,
                          label: e.name,
                          detail: e.detail,
                          statusLabel: statusOf(e) || "Connected",
                          onOpen: () => openFallback(e),
                        },
                      ],
                    })),
                ]}
              />
            ) : (
              <>
                <SectionLabel label="Connected" />
                <TileGrid>
                  {apps
                    .filter((e) => matchesEntry(e, query))
                    .map((e) => {
                      const gmailCount = e.id === "gmail" ? previewMulti.accounts.filter((a) => a.connector === "gmail").length : 0;
                      const isMultiGmail = e.id === "gmail" && gmailCount > 1;
                      return (
                        <ConnectionTile
                          key={e.id}
                          entry={
                            isMultiGmail
                              ? {
                                  ...e,
                                  detail: `${gmailCount} accounts · ${previewMulti.accounts
                                    .filter((a) => a.connector === "gmail")
                                    .map((a) => a.label)
                                    .join(", ")}`,
                                }
                              : e
                          }
                          meta={
                            isMultiGmail ? <span className="text-micro text-[var(--eh-text-faint)]">{gmailCount} accounts</span> : undefined
                          }
                          onOpen={() => {
                            if (isMultiGmail) setMultiConnector("gmail");
                            else openFallback(e);
                          }}
                        />
                      );
                    })}
                </TileGrid>
              </>
            )}
            <YourComputer
              chrome={fallback.chrome}
              devices={yours.filter((e) => COMPUTER.has(e.id) && e.id !== "chrome" && matchesEntry(e, query))}
              showChrome={!query || matchesEntry(fallback.entries.find((e) => e.id === "chrome") ?? apps[0]!, query)}
              preview={isPreview}
              onOpen={openFallback}
              onOpenChrome={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "chrome" })}
              onAdd={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}
            />
            <SectionLabel
              label="Suggested for you"
              note={
                <button type="button" className="hover:text-[var(--eh-text)]" onClick={() => setTab("browse")}>
                  Based on what you ask for most · Browse all {fallback.entries.length}
                </button>
              }
            />
            <TileGrid>
              {shown
                .filter((e) => e.state === "available" && e.category !== "ai" && (query ? true : e.suggested))
                .slice(0, query ? undefined : 3)
                .map((e) => (
                  <ConnectionTile key={e.id} entry={e} onOpen={() => openFallback(e)} />
                ))}
              <ConnectionTile entry={{ ...ANYTHING_ELSE, mark: { icon: "plus" } }} onOpen={() => setAddOpen(true)} />
            </TileGrid>
          </div>
        ) : (
          <>
            <nav aria-label="Categories" className="w-[232px] shrink-0 overflow-y-auto border-r border-[var(--eh-border-subtle)] px-3 py-4">
              <RailItem on={pick === "all"} label="All" n={fallback.entries.length} onClick={() => setPick("all")} />
              <RailItem
                testId="connections-cat-suggested"
                on={pick === "suggested"}
                label="Suggested for you"
                n={fallback.entries.filter((e) => e.suggested).length}
                onClick={() => setPick("suggested")}
              />
              <p className="mx-2.5 mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
                Categories
              </p>
              {CATEGORIES.filter((c) => c.id !== "added" && counts.get(c.id)).map((c) => (
                <RailItem
                  key={c.id}
                  testId={`connections-cat-${c.id}`}
                  on={pick === c.id}
                  label={c.label}
                  n={counts.get(c.id)!}
                  onClick={() => setPick(c.id)}
                />
              ))}
              <p className="mx-2.5 mt-4 mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Other</p>
              <RailItem on={pick === "added"} label="MCP servers you added" n={counts.get("added") ?? 0} onClick={() => setPick("added")} />
              <RailItem
                on={pick === "requested"}
                label="Requested by you"
                n={fallback.entries.filter((e) => e.requested).length}
                onClick={() => setPick("requested")}
              />
            </nav>
            {pick === "ai" ? (
              <AiCategory
                items={shown
                  .filter((e) => e.category === "ai")
                  .map((e) => ({
                    id: e.id,
                    title: e.name,
                    detail: e.plan
                      ? `${e.detail
                          .split(" · ")
                          .slice(1)
                          .join(" · ")
                          .replace(/^./, (c) => c.toUpperCase())}. Uses your ${e.name} ${e.plan} plan.`
                      : `${e.detail}.`,
                    connected: e.state === "connected",
                    mark: e.mark,
                    onOpen: () => openFallback(e),
                  }))}
                onUseElsewhere={() => setInboundOpen(true)}
              />
            ) : (
              <div className="min-h-0 flex-1 overflow-y-auto px-8 pb-6">
                {pick === "all" && (
                  <>
                    <SectionLabel label="AI assistants & agents" note="Hand work to them, or let them reach your assistant" />
                    <TileGrid>
                      {shown
                        .filter((e) => e.category === "ai")
                        .sort((a, b) => Number(b.state === "connected") - Number(a.state === "connected"))
                        .slice(0, 4)
                        .map((e) => (
                          <ConnectionTile key={e.id} entry={e} onOpen={() => openFallback(e)} />
                        ))}
                    </TileGrid>
                  </>
                )}
                <SectionLabel label={pickLabel} note={`A to Z · ${shown.filter((e) => e.category !== "ai" && inPick(e)).length}`} />
                <div className="grid grid-cols-3 gap-x-7">
                  {shown
                    .filter((e) => e.category !== "ai" && inPick(e))
                    .sort((a, b) => a.name.localeCompare(b.name))
                    .map((e) => (
                      <AppRow key={e.id} entry={e} onOpen={() => openFallback(e)} />
                    ))}
                  <AppRow
                    entry={{
                      id: "add-mcp",
                      name: "Can't find it?",
                      detail: "Add any MCP server by URL",
                      state: "available",
                      mark: { icon: "plus" },
                    }}
                    onOpen={() => setAddOpen(true)}
                  />
                </div>
              </div>
            )}
          </>
        )}
      </div>

      <AddMcpServerDialog open={addOpen} onOpenChange={setAddOpen} />
      <ConnectFlowDialog entry={connecting} onClose={() => setConnecting(null)} />
      {inboundOpen && (
        <Suspense fallback={null}>
          <LazyInboundMcpDialog open={inboundOpen} onOpenChange={setInboundOpen} />
        </Suspense>
      )}
      {createSpaceOpen && (
        <Suspense fallback={null}>
          <LazyCreateSpaceDialog open={createSpaceOpen} onOpenChange={setCreateSpaceOpen} />
        </Suspense>
      )}
      <EditSpaceDialog space={editingSpace} onClose={() => setEditingSpace(null)} />
      <AddSecondAccountDialog
        open={Boolean(addAccountConnector)}
        connector={addAccountConnector ?? "gmail"}
        connectorTitle={connectorDisplayTitle(addAccountConnector ?? "gmail")}
        existingAccounts={previewMulti.accounts
          .filter((a) => a.connector === (addAccountConnector ?? "gmail"))
          .map((a) => ({ id: a.id, label: a.label, summary: a.summary }))}
        spaces={previewMulti.spaces}
        projectSuggestions={["Kitchen project", "Q1 plan", "Family", "Lisbon trip"]}
        onClose={() => setAddAccountConnector(null)}
      />
    </div>
  );
}

function TileGrid({ children }: { children: ReactNode }) {
  return <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">{children}</div>;
}

function RailItem({ on, label, n, onClick, testId }: { on: boolean; label: string; n: number; onClick: () => void; testId?: string }) {
  return (
    <button
      type="button"
      data-testid={testId}
      aria-current={on ? "page" : undefined}
      onClick={onClick}
      className={cn(
        "flex h-8 w-full items-center justify-between rounded-[var(--eh-radius-sm)] px-2.5 text-left text-list transition-colors",
        on
          ? "bg-[var(--eh-surface-raised)] font-semibold text-[var(--eh-text)]"
          : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
      )}
    >
      {label}
      <span className="text-caption font-normal text-[var(--eh-text-faint)]">{n}</span>
    </button>
  );
}

function UseElsewhereCard({
  activeCount,
  memoryConfig,
  onUseElsewhere,
}: {
  activeCount?: number;
  memoryConfig?: InboundMemoryConfig;
  onUseElsewhere: () => void;
}) {
  const memorySummary = memoryConfig?.externalMemoryEnabled
    ? `Memory sharing: ${memoryConfig.allowedSpaces.length} ${memoryConfig.allowedSpaces.length === 1 ? "Space" : "Spaces"}`
    : "Memory sharing off";
  return (
    <div
      data-testid="connections-use-elsewhere"
      className="mt-7 flex items-center gap-4 rounded-[var(--eh-radius-lg)] border border-dashed border-[var(--eh-border)] px-5 py-[18px]"
    >
      <span className="flex">
        {[claudeLogo, openaiLogo, cursorLogo].map((logo, i) => (
          <span
            key={logo}
            className={cn(
              "grid h-[30px] w-[30px] place-items-center rounded-full border-2 border-[var(--eh-bg)] bg-[var(--eh-surface-raised)]",
              i > 0 && "-ml-2",
            )}
          >
            {i === 0 ? (
              <img src={logo} alt="" className="h-[15px] w-[15px]" />
            ) : (
              <span className="h-[15px] w-[15px] bg-[var(--eh-text)]" style={{ mask: `url("${logo}") center / contain no-repeat` }} />
            )}
          </span>
        ))}
      </span>
      <span className="flex-1">
        <b className="text-body-lg font-semibold">Use your assistant from inside other AI apps</b>
        <p className="mt-[3px] text-caption text-[var(--eh-text-faint)]">
          Ask Claude, ChatGPT or Cursor about your tasks and notes, with the same rules and approvals.
          {activeCount ? ` · ${activeCount} active` : ""}
          {` · ${memorySummary}`}
        </p>
      </span>
      <Button variant="secondary" size="lg" data-testid="connections-use-elsewhere-btn" onClick={onUseElsewhere}>
        {activeCount ? "Manage" : "Set up"}
      </Button>
    </div>
  );
}

interface AiItem {
  id: string;
  title: string;
  detail: string;
  connected: boolean;
  mark: Mark;
  onOpen: () => void;
}

function AiCategory({
  items,
  activeInboundCount,
  memoryConfig,
  onUseElsewhere,
}: {
  items: readonly AiItem[];
  activeInboundCount?: number;
  memoryConfig?: InboundMemoryConfig;
  onUseElsewhere: () => void;
}) {
  const connected = items.filter((e) => e.connected);
  const rest = items.filter((e) => !e.connected);
  return (
    <div data-testid="connections-ai" className="min-h-0 flex-1 overflow-y-auto">
      <div className="max-w-[960px] px-10 py-6">
        <h2 className="text-card-title font-semibold tracking-[-0.01em]">AI assistants &amp; agents</h2>
        <p className="mt-1 text-list leading-[1.55] text-[var(--eh-text-muted)]">
          Your assistant can pass jobs to other AIs you already pay for, like long coding work or deep research. You see every hand-off in
          the task.
        </p>
        {connected.length > 0 && (
          <>
            <SectionLabel label="Connected" note={connected.length} />
            {connected.map((e) => (
              <ItemRow
                key={e.id}
                testId={`connection-ai-${e.id}`}
                icon={<EntryMark mark={e.mark} size="row" />}
                title={e.title}
                detail={e.detail}
                action={
                  <>
                    <span className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                      <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
                      Connected
                    </span>
                    <Button variant="ghost" size="lg" onClick={e.onOpen}>
                      Manage
                    </Button>
                  </>
                }
              />
            ))}
          </>
        )}
        <SectionLabel label="Add another" note={`${rest.length} more`} />
        {rest.map((e) => (
          <ItemRow
            key={e.id}
            testId={`connection-ai-${e.id}`}
            icon={<EntryMark mark={e.mark} size="row" />}
            title={e.title}
            detail={e.detail}
            action={
              <Button variant="secondary" size="lg" onClick={e.onOpen}>
                Connect
              </Button>
            }
          />
        ))}
        <UseElsewhereCard activeCount={activeInboundCount} memoryConfig={memoryConfig} onUseElsewhere={onUseElsewhere} />
      </div>
    </div>
  );
}

/** D1 · nothing connected yet (shared by live and preview/offline modes). */
function FirstTime({
  orbit,
  tiles,
  footnote,
  onBrowse,
}: {
  orbit: readonly { id: string; mark: Mark }[];
  tiles: readonly { id: string; name: string; detail: string; mark: Mark; onOpen: () => void }[];
  footnote: string;
  onBrowse: () => void;
}) {
  return (
    <div data-testid="connections-first-time" className="flex min-h-0 flex-1 flex-col items-center overflow-y-auto px-8 pt-10 pb-6">
      <div className="flex items-center gap-2.5">
        {orbit.slice(0, 2).map((e) => (
          <LogoTile key={e.id} src={e.mark.logo} mono={e.mark.mono} size="row" className="rounded-full border border-[var(--eh-border)]" />
        ))}
        <span className="grid h-16 w-16 place-items-center rounded-full bg-[var(--eh-text)] text-[var(--eh-bg)]">
          <OsMark size={30} />
        </span>
        {orbit.slice(2).map((e) => (
          <LogoTile key={e.id} src={e.mark.logo} mono={e.mark.mono} size="row" className="rounded-full border border-[var(--eh-border)]" />
        ))}
      </div>
      <h2 className="mt-[26px] text-center text-screen-title font-semibold tracking-[-0.02em]">Connect the things you use every day</h2>
      <p className="mt-2.5 max-w-[560px] text-center text-body leading-[1.6] text-[var(--eh-text-muted)]">
        Your assistant gets more useful with every app it can reach. You choose what it may do in each one, and anything risky always asks
        you first.
      </p>
      <div className="mt-[34px] grid w-full max-w-[960px] grid-cols-3 gap-3">
        {tiles.map((t) => (
          <ConnectionTile
            key={t.id}
            entry={{ id: t.id, name: t.name, detail: t.detail, state: "available", mark: t.mark }}
            onOpen={t.onOpen}
          />
        ))}
      </div>
      <div className="mt-[22px]">
        <Button variant="primary" size="lg" data-testid="connections-browse-all" onClick={onBrowse}>
          Browse all apps
        </Button>
      </div>
      <p className="mt-[22px] text-caption text-[var(--eh-text-faint)]">{footnote}</p>
    </div>
  );
}

/** J1 · Yours › Your computer (preview / offline). */
function YourComputer({
  chrome,
  devices,
  showChrome,
  preview,
  onOpen,
  onOpenChrome,
  onAdd,
}: {
  chrome: readonly ChromeProfile[];
  devices: readonly DirectoryEntry[];
  showChrome: boolean;
  preview: boolean;
  onOpen: (e: DirectoryEntry) => void;
  onOpenChrome: () => void;
  onAdd: () => void;
}) {
  const Live = ({ on, label }: { on: boolean; label: string }) => (
    <span className="flex items-center gap-1.5">
      <span className={cn("h-[7px] w-[7px] rounded-full", on ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]")} />
      {label}
    </span>
  );
  const Space = ({ name }: { name: string | null }) =>
    name ? (
      <span className="rounded-full border border-[var(--eh-border-heavy)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-text-muted)]">
        {name}
      </span>
    ) : null;
  const Row = ({
    icon,
    title,
    detail,
    end,
    onClick,
  }: {
    icon: ReactNode;
    title: string;
    detail: string;
    end: ReactNode;
    onClick: () => void;
  }) => (
    <button
      type="button"
      onClick={onClick}
      className="flex w-full items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3.5 text-left last:border-b-0"
    >
      <span className="grid h-7 w-7 shrink-0 place-items-center">{icon}</span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-body-lg text-[var(--eh-text)]">{title}</span>
        <span className="truncate text-caption text-[var(--eh-text-faint)]">{detail}</span>
      </span>
      <span className="flex shrink-0 items-center gap-2.5 text-caption text-[var(--eh-text-faint)]">{end}</span>
    </button>
  );
  return (
    <>
      <SectionLabel label="Your computer" note="What your assistant can use on your own machines" />
      <div
        data-testid="connections-computer"
        className="overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
      >
        {showChrome &&
          chrome.map((p) => (
            <Row
              key={p.id}
              icon={<img src={chromeLogo} alt="" className="h-[22px] w-[22px]" />}
              title={`Chrome · ${p.label ?? p.name} profile`}
              detail={`On ${p.machine} · works in its own OpenSecond tab group`}
              end={
                <>
                  <Space name={spaceOf(preview, p.label)} />
                  <Live on={p.connected} label={p.connected ? "Online" : "Asleep"} />
                </>
              }
              onClick={onOpenChrome}
            />
          ))}
        {devices.map((e) => (
          <Row
            key={e.id}
            icon={<Icon name={e.mark.icon ?? "laptop"} className="h-[22px] w-[22px]" />}
            title={e.id === "mac" ? "OpenSecond Hands · your Mac" : e.name}
            detail={e.detail}
            end={
              <>
                <Space name={e.id === "mac" ? spaceOf(preview, "All spaces") : null} />
                <Live on={e.state === "connected"} label={e.state === "connected" ? "On" : "Off"} />
              </>
            }
            onClick={() => onOpen(e)}
          />
        ))}
        <div className="flex items-center gap-3 px-4 py-3.5">
          <span className="grid h-7 w-7 shrink-0 place-items-center text-[var(--eh-text-faint)]">
            <Icon name="plus" className="h-4 w-4" />
          </span>
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-body-lg">Add a browser or computer</span>
            <span className="text-caption text-[var(--eh-text-faint)]">
              Install the OpenSecond extension in another Chrome profile, or Hands on another Mac
            </span>
          </span>
          <Button variant="secondary" size="lg" onClick={onAdd}>
            Add
          </Button>
        </div>
      </div>
      {preview && (
        <p className="mt-3.5 text-caption leading-[1.5] text-[var(--eh-text-faint)]">
          Each Chrome profile belongs to one space, like an account. When your assistant works for a space, it uses that space&apos;s
          profile and its logins, never another one.
        </p>
      )}
    </>
  );
}
