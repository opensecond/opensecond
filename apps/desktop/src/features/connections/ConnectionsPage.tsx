import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { ChromeProfile, EnvironmentsPage, MacStatus, RunnerRow, SetupPage, SwitchPage, WhatsAppState } from "@/api/types.ts";
import { Button, Icon, ItemRow, LogoTile, OsMark, cn, useToast } from "@/design-system/index.ts";
import chromeLogo from "@/design-system/logos/chrome.svg";
import claudeLogo from "@/design-system/logos/claude.svg";
import cursorLogo from "@/design-system/logos/cursor.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import {
  PREVIEW_ENVIRONMENTS,
  PREVIEW_RUNNERS,
  PREVIEW_SETUP,
  PREVIEW_SWITCHES,
  PREVIEW_WHATSAPP,
  PREVIEW_CHROME,
} from "@/features/phase4PreviewData.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { buildConnectionsHubItems } from "@/features/settings/connectionsCatalog.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddMcpServerDialog } from "./AddMcpServerDialog.tsx";
import { ConnectFlowDialog } from "./ConnectFlowDialog.tsx";
import { ConnectionDetail } from "./ConnectionDetail.tsx";
import { spaceOf, weeklyStats, withStubs } from "./serverStubs.ts";
import { CATEGORIES, buildDirectory, matchesEntry, yoursOf, type CategoryId, type DirectoryEntry, type Mark } from "./directory.ts";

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

/** The live directory: the hub's built-ins and MCP servers, plus the AI providers, refetched on focus. */
function useDirectory(): { entries: DirectoryEntry[]; chrome: readonly ChromeProfile[]; loaded: boolean } {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const [hub, setHub] = useState<HubData>(isPreview ? PREVIEW_HUB : EMPTY_HUB);
  const [loaded, setLoaded] = useState(isPreview);
  const providers = useProviders({ client, preview: isPreview });

  const load = useCallback(async () => {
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
  }, [client, isPreview, store]);

  useEffect(() => {
    load().catch(() => undefined);
    const onFocus = () => {
      load().catch(() => undefined);
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [load]);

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

/** Canvas Connection Tile: one service in the grid; the whole tile opens it. */
function ConnectionTile({
  entry,
  onOpen,
}: {
  entry: Pick<DirectoryEntry, "id" | "name" | "detail" | "state" | "mark" | "readOnly">;
  onOpen: () => void;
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
      <span className="mb-3 flex items-center justify-between">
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
type RailPick = "all" | "suggested" | "requested" | CategoryId;

export function ConnectionsPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const { entries, chrome, loaded } = useDirectory();
  const [tab, setTab] = useState<Tab>("yours");
  const [connecting, setConnecting] = useState<DirectoryEntry | null>(null);
  const [detailId, setDetailId] = useState<string | null>(null);
  const [pick, setPick] = useState<RailPick>("all");
  const [query, setQuery] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const searchRef = useRef<HTMLInputElement | null>(null);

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

  const open = (entry: DirectoryEntry) => {
    const { action } = entry;
    if (entry.state !== "available") return setDetailId(entry.id);
    if (action.kind === "ai") store.getState().navigate({ kind: "settings", pane: "account" });
    else if (action.kind === "plugin") store.getState().navigate({ kind: "settings", pane: "connections", pluginId: action.pluginId });
    else setConnecting(entry);
  };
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

  const yours = useMemo(() => yoursOf(entries), [entries]);
  const shown = useMemo(() => entries.filter((e) => matchesEntry(e, query)), [entries, query]);
  const needsYou = yours.filter((e) => e.state === "attention");
  const apps = yours.filter((e) => !COMPUTER.has(e.id));
  const firstTime = loaded && !query && apps.every((e) => e.category === "ai");
  const counts = useMemo(() => {
    const m = new Map<CategoryId, number>();
    for (const e of entries) m.set(e.category, (m.get(e.category) ?? 0) + 1);
    return m;
  }, [entries]);

  const placeholder =
    tab === "yours"
      ? `Search your connections and ${entries.length - yours.length} more, or describe what you want done`
      : pick === "all"
        ? `Search ${entries.length} apps, AI agents and MCP servers, or describe what you want done`
        : `Search ${pickLabel.replace("&", "and")}`;

  const detail = entries.find((e) => e.id === detailId && e.state !== "available");
  if (detail) {
    const { action } = detail;
    const settings =
      action.kind === "ai"
        ? () => store.getState().navigate({ kind: "settings", pane: "account" })
        : action.kind === "plugin"
          ? () => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: action.pluginId })
          : undefined;
    return (
      <ConnectionDetail
        entry={detail}
        onBack={() => setDetailId(null)}
        onSignIn={settings ?? (() => setConnecting(detail))}
        {...(settings ? { onSettings: settings } : {})}
      />
    );
  }

  return (
    <div data-testid="connections-page" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <header className="flex items-end justify-between gap-6 px-8 pt-7 pb-5">
        <div>
          <h1 className="text-screen-title font-semibold tracking-[-0.025em]">Connections</h1>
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
        <div role="tablist" aria-label="Connections" className="flex gap-1 rounded-full bg-[var(--eh-surface-raised)] p-[3px]">
          {(
            [
              ["yours", "Yours", yours.length],
              ["browse", "Browse", entries.length],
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
            entries={entries}
            onOpen={(id) => {
              const e = entries.find((x) => x.id === id);
              if (e) open(e);
            }}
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
                <Button variant="primary" size="lg" onClick={() => open(needsYou[0]!)}>
                  Fix
                </Button>
              </div>
            )}
            <SectionLabel label="Connected" />
            <TileGrid>
              {apps
                .filter((e) => matchesEntry(e, query))
                .map((e) => (
                  <ConnectionTile key={e.id} entry={e} onOpen={() => open(e)} />
                ))}
            </TileGrid>
            <YourComputer
              chrome={chrome}
              devices={yours.filter((e) => COMPUTER.has(e.id) && e.id !== "chrome" && matchesEntry(e, query))}
              showChrome={!query || matchesEntry(entries.find((e) => e.id === "chrome") ?? apps[0]!, query)}
              preview={isPreview}
              onOpen={open}
              onOpenChrome={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "chrome" })}
              onAdd={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}
            />
            <SectionLabel
              label="Suggested for you"
              note={
                <button type="button" className="hover:text-[var(--eh-text)]" onClick={() => setTab("browse")}>
                  Based on what you ask for most · Browse all {entries.length}
                </button>
              }
            />
            <TileGrid>
              {shown
                .filter((e) => e.state === "available" && e.category !== "ai" && (query ? true : e.suggested))
                .slice(0, query ? undefined : 3)
                .map((e) => (
                  <ConnectionTile key={e.id} entry={e} onOpen={() => open(e)} />
                ))}
              <ConnectionTile entry={{ ...ANYTHING_ELSE, mark: { icon: "plus" } }} onOpen={() => setAddOpen(true)} />
            </TileGrid>
          </div>
        ) : (
          <>
            <nav aria-label="Categories" className="w-[232px] shrink-0 overflow-y-auto border-r border-[var(--eh-border-subtle)] px-3 py-4">
              <RailItem on={pick === "all"} label="All" n={entries.length} onClick={() => setPick("all")} />
              <RailItem
                testId="connections-cat-suggested"
                on={pick === "suggested"}
                label="Suggested for you"
                n={entries.filter((e) => e.suggested).length}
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
                n={entries.filter((e) => e.requested).length}
                onClick={() => setPick("requested")}
              />
            </nav>
            {pick === "ai" ? (
              <AiCategory
                entries={shown.filter((e) => e.category === "ai")}
                onOpen={open}
                onUseElsewhere={() =>
                  pushToast({
                    title: "Not available yet",
                    description: "Using your assistant from other AI apps needs a server update. It's on the build list.",
                  })
                }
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
                          <ConnectionTile key={e.id} entry={e} onOpen={() => open(e)} />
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
                      <AppRow key={e.id} entry={e} onOpen={() => open(e)} />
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

/** A3: the AIs your assistant can hand work to, connected first. */
function AiCategory({
  entries,
  onOpen,
  onUseElsewhere,
}: {
  entries: readonly DirectoryEntry[];
  onOpen: (e: DirectoryEntry) => void;
  onUseElsewhere: () => void;
}) {
  const sentence = (e: DirectoryEntry) =>
    e.plan
      ? `${e.detail
          .split(" · ")
          .slice(1)
          .join(" · ")
          .replace(/^./, (c) => c.toUpperCase())}. Uses your ${e.name} ${e.plan} plan.`
      : `${e.detail}.`;
  const connected = entries.filter((e) => e.state === "connected");
  const rest = entries.filter((e) => e.state !== "connected");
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
                title={e.name}
                detail={sentence(e)}
                action={
                  <>
                    <span className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                      <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
                      Connected
                    </span>
                    <Button variant="ghost" size="lg" onClick={() => onOpen(e)}>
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
            title={e.name}
            detail={sentence(e)}
            action={
              <Button variant="secondary" size="lg" onClick={() => onOpen(e)}>
                Connect
              </Button>
            }
          />
        ))}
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
            </p>
          </span>
          <Button variant="secondary" size="lg" onClick={onUseElsewhere}>
            Set up
          </Button>
        </div>
      </div>
    </div>
  );
}

/** D1 · nothing connected yet: the three everyday apps, then Browse. */
function FirstTime({
  entries,
  onOpen,
  onBrowse,
}: {
  entries: readonly DirectoryEntry[];
  onOpen: (id: string) => void;
  onBrowse: () => void;
}) {
  const pick = (id: string) => entries.find((e) => e.id === id);
  const orbit = ["gmail", "calendar", "whatsapp", "googledrive"].map(pick).filter((e): e is DirectoryEntry => !!e);
  const tiles = [
    { id: "gmail", name: "Email", detail: "Gmail, Outlook or iCloud · find bookings, draft replies" },
    { id: "calendar", name: "Calendar", detail: "Plan your week and find free time" },
    { id: "whatsapp", name: "WhatsApp", detail: "Get pinged when something needs you" },
  ];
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
        {tiles.map((t) => {
          const e = pick(t.id);
          return e ? (
            <ConnectionTile key={t.id} entry={{ ...e, name: t.name, detail: t.detail, state: "available" }} onOpen={() => onOpen(t.id)} />
          ) : null;
        })}
      </div>
      <div className="mt-[22px]">
        <Button variant="primary" size="lg" data-testid="connections-browse-all" onClick={onBrowse}>
          Browse all connections
        </Button>
      </div>
      <p className="mt-[22px] text-caption text-[var(--eh-text-faint)]">
        Over {Math.floor(entries.length / 10) * 10} apps, plus anything with an MCP server
      </p>
    </div>
  );
}

/** J1 · Yours › Your computer: Chrome profiles and Hands, and the other computers that take on work. */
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
          Each Chrome profile belongs to one space, like an account. When your assistant works for a space, it uses that space's profile and
          its logins, never another one.
        </p>
      )}
    </>
  );
}
