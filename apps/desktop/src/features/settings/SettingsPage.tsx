import { Fragment, Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";
import type { SettingsPane } from "@/app/routes.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { Icon, cn, type IconName } from "@/design-system/index.ts";
import { WarmPage } from "@/design-system/warm/Warm.tsx";
import { SettingsProvidersPane } from "@/features/providers/SettingsProvidersPane.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { LookOverview } from "./LookOverview.tsx";
import { SettingsConnectionsPane, SettingsChromePane } from "./SettingsConnectionsAndChromePanes.tsx";
import { SettingsExtensionsPane } from "./SettingsExtensionsPane.tsx";
import { SettingsAgentsPane, SettingsCredentialsPane } from "./SettingsCredentialsAndAgentsPanes.tsx";
import { SettingsDevicesPane } from "./SettingsDevicesAndHutPanes.tsx";
import { SettingsAccountPane, SettingsAppearancePane, SettingsEmberPane } from "./SettingsEmberAndAppearancePanes.tsx";
import {
  SettingsAboutYouPane,
  SettingsAdvancedPane,
  SettingsPrivacyPane,
  SettingsSharingPane,
  SettingsUpdatesPane,
} from "./SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { W6ActivityView, useLiveActivity, type ActivityPill } from "./w6/W6Activity.tsx";
import { W6AssistantLook } from "./w6/W6AssistantLook.tsx";
import { W6DevicesView, useLiveDevices } from "./w6/W6Devices.tsx";
import { W6ModelsChromeView, chromeFromServer } from "./w6/W6ModelsChrome.tsx";
import { W6More } from "./w6/W6Parts.tsx";
import { W6_DEMO_ACTIVITY, W6_DEMO_DEVICES, W6_DEMO_MODELS } from "./w6/w6Demo.ts";
import type { W6ModelsChrome } from "./w6/w6Model.ts";
const EmailAccountsPane = lazy(() => import("./EmailAccountsPane.tsx"));
import { WhereItLivesPane } from "./where/WhereItLivesPane.tsx";
import { useAgentsPluginEnabled, useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { isTasksPluginEnabled, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";

const LazyPluginRouteView = lazy(() => import("@/plugins/PluginRouteView.tsx").then((m) => ({ default: m.PluginRouteView })));
const LazyScheduledPage = lazy(() => import("@/features/scheduled/ScheduledPage.tsx").then((m) => ({ default: m.ScheduledPage })));
const HutsPage = lazy(() => import("@/features/huts/HutsPage.tsx").then((m) => ({ default: m.HutsPage })));

type NavGroup = "General" | "Runtime" | "System" | "More";

/** Sections drawn on one page share it: both entries light up and the trail names the page. */
type PageKey = "look" | "modelsChrome" | "teamPrivacy";
const PAGE_TITLE: Record<PageKey, string> = {
  look: "Assistant & look",
  modelsChrome: "Models & Chrome profiles",
  teamPrivacy: "Teammates, privacy & notifications",
};

interface NavMeta {
  key: string;
  id: SettingsPane;
  /** Other panes this entry stands for (Look folded into Assistant & look). */
  also?: readonly SettingsPane[];
  group: NavGroup;
  label: string;
  keywords: string;
  icon: IconName;
  page?: PageKey;
  /** Scrolls the pane to this element once it opens. */
  anchor?: string;
}

const SETTINGS_NAV: readonly NavMeta[] = [
  {
    key: "ember",
    id: "ember",
    also: ["appearance"],
    group: "General",
    label: "Assistant & look",
    page: "look",
    keywords:
      "assistant name on duty busy queue interrupt sidebar goals projects weekly report review progress rings appearance theme morning evening follow the sun dark light system density tint custom accent contrast reduced motion",
    icon: "palette",
  },
  {
    key: "agents",
    id: "agents",
    group: "General",
    label: "Teammates & approvals",
    page: "teamPrivacy",
    keywords: "agents teammates approvals policies locked approvers trusted requesters persona decide ask allow never",
    icon: "users",
  },
  {
    key: "privacy",
    id: "privacy",
    group: "General",
    label: "Privacy & notifications",
    page: "teamPrivacy",
    keywords:
      "built-in ai focus lite perceive privacy memory guided setup agent permissions bypass websearch webfetch strict tools local only wall guard lock touch id quiet hours alerts test archived notifications rooms mute sound preview badge",
    icon: "bell",
    anchor: "w6-privacy",
  },
  {
    key: "account",
    id: "account",
    group: "Runtime",
    label: "Models",
    page: "modelsChrome",
    keywords: "models providers pools failover history quotas claude codex opencode acp billing account sign in plan ai",
    icon: "cpu",
  },
  {
    key: "email",
    id: "email",
    group: "Runtime",
    label: "Email accounts",
    keywords: "mail inbox gmail google outlook microsoft imap mailbox connect sign in",
    icon: "mail",
  },
  {
    key: "chrome",
    id: "chrome",
    group: "Runtime",
    label: "Chrome profiles",
    page: "modelsChrome",
    keywords: "extension browser tabs takeover handback sites",
    icon: "globe",
    anchor: "w6-chrome",
  },
  {
    key: "devices",
    id: "devices",
    group: "Runtime",
    label: "Devices & servers",
    keywords: "device home remote companion worker pairing qr code failover primary fallback sidecar keep running logs mac phone telemetry",
    icon: "monitor",
  },
  {
    key: "extensions",
    id: "extensions",
    group: "Runtime",
    label: "Extensions",
    keywords:
      "extensions plugins modules enable disable toggle tasks issues projects goals calendar diary notes briefings routines browser hands screen cloud vm voice calls messaging health focus memory perceive wake beliefs compact ops lab",
    icon: "layers",
  },
  {
    key: "activity",
    id: "activity",
    group: "Runtime",
    label: "Activity & scheduled",
    keywords: "activity jobs background workers sessions services systemd running scheduled check-ins watches routines recurring",
    icon: "activity",
  },
  {
    key: "where",
    id: "where",
    group: "System",
    label: "Where it lives",
    keywords: "where it lives this computer cloud server rent move home",
    icon: "building",
  },
  {
    key: "aboutYou",
    id: "aboutYou",
    group: "System",
    label: "Memory",
    keywords: "about you facts lessons trial rules forget export zip nightly",
    icon: "heart-handshake",
  },
  {
    key: "updates",
    id: "updates",
    group: "System",
    label: "Updates",
    keywords: "alpha beta stable version check release channel",
    icon: "refresh",
  },
  {
    key: "connections",
    id: "connections",
    group: "More",
    label: "Apps & connections",
    keywords:
      "plugins connections hub slack gmail whatsapp calendar chrome mac hands runners environments data sources mcp tools skills github linear notion filesystem postgres brave search memory qr reconnect",
    icon: "plug",
  },
  {
    key: "credentials",
    id: "credentials",
    group: "More",
    label: "Sign-ins & keys",
    keywords: "credentials claude subscription cli oauth api key anthropic openai deepseek openrouter ollama endpoint",
    icon: "key",
  },
  {
    key: "sharing",
    id: "sharing",
    group: "More",
    label: "Sharing",
    keywords: "collaboration waitlist",
    icon: "share",
  },
  {
    key: "advanced",
    id: "advanced",
    group: "More",
    label: "Shortcuts & diagnostics",
    keywords: "keyboard shortcuts hotkeys loop lag workplace",
    icon: "keyboard",
  },
];

const GROUPS: readonly NavGroup[] = ["General", "Runtime", "System", "More"];

function entryFor(pane: SettingsPane): NavMeta {
  return SETTINGS_NAV.find((n) => n.id === pane || n.also?.includes(pane)) ?? SETTINGS_NAV[0]!;
}

export interface SettingsPageProps {
  initialPane?: SettingsPane;
  initialPluginId?: string;
  /** The agent the Agents pane opens on. */
  initialAgentId?: string;
  /** Which Activity list opens first (the Scheduled route opens on its schedule). */
  initialActivityTab?: "running" | "scheduled";
  isMac: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSyncServerTheme: (page: ThemePage) => void;
}

/**
 * Settings (W6): its own header with the trail "Settings › <section>", a 220px column of sections in four groups
 * (General, Runtime, System, More) with search, and the open section beside it.
 */
export function SettingsPage({
  initialPane,
  initialPluginId,
  initialAgentId,
  initialActivityTab,
  isMac,
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
  onSyncServerTheme,
}: SettingsPageProps) {
  const store = useWorkspaceStoreApi();
  const demo = useWarmDemo();
  const agentsEnabled = useAgentsPluginEnabled();
  const [pane, setPane] = useState<SettingsPane>(initialPluginId ? "connections" : (initialPane ?? "ember"));
  const [search, setSearch] = useState("");
  const [anchor, setAnchor] = useState<string | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (initialPluginId) setPane("connections");
    else if (initialPane) setPane(initialPane);
  }, [initialPane, initialPluginId]);

  useEffect(() => {
    if (!agentsEnabled && pane === "agents") {
      setPane("privacy");
    }
  }, [agentsEnabled, pane]);

  useEffect(() => {
    const el = contentRef.current;
    if (!el) return;
    const target = anchor ? el.querySelector<HTMLElement>(`#${anchor}`) : null;
    if (target?.scrollIntoView) target.scrollIntoView({ block: "start" });
    else el.scrollTop = 0;
  }, [anchor, pane]);

  const visibleNav = useMemo(() => (agentsEnabled ? SETTINGS_NAV : SETTINGS_NAV.filter((n) => n.id !== "agents")), [agentsEnabled]);

  const filteredNav = useMemo(() => {
    const q = search.trim().toLowerCase();
    return q ? visibleNav.filter((n) => n.label.toLowerCase().includes(q) || n.keywords.toLowerCase().includes(q)) : visibleNav;
  }, [search, visibleNav]);

  const select = (item: NavMeta) => {
    setPane(item.id);
    setAnchor(item.anchor ?? null);
    store.getState().navigate({ kind: "settings", pane: item.id });
  };

  const active = entryFor(pane === "agents" && !agentsEnabled ? "privacy" : pane);
  const title =
    active.page === "teamPrivacy" && !agentsEnabled ? "Privacy & notifications" : active.page ? PAGE_TITLE[active.page] : active.label;

  return (
    <WarmPage testId="settings-page" look="settings">
      <WarmPageHeader
        testId="settings-header"
        crumbs={[
          { label: "Settings", onClick: () => select(SETTINGS_NAV[0]!), testId: "settings-crumb-root" },
          { label: title, testId: "settings-crumb-section" },
        ]}
      />
      <div className="flex min-h-0 flex-1">
        <nav data-testid="settings-rail" aria-label="Settings sections" className="wk-sn w6-sn overflow-y-auto">
          {GROUPS.map((group) => {
            const items = filteredNav.filter((n) => n.group === group);
            if (items.length === 0) return null;
            return (
              <Fragment key={group}>
                <div className="wk-sn-g" aria-hidden="true">
                  {group}
                </div>
                {items.map((item) => {
                  const on = item.key === active.key || (!!item.page && item.page === active.page);
                  return (
                    <button
                      key={item.key}
                      type="button"
                      data-testid={`settings-nav-${item.key}`}
                      aria-current={on ? "page" : undefined}
                      onClick={() => select(item)}
                    >
                      <Icon name={item.icon} className="h-4 w-4 shrink-0" />
                      <span className="truncate">{item.label}</span>
                    </button>
                  );
                })}
              </Fragment>
            );
          })}
          <label className="wk-inp mt-auto shrink-0">
            <Icon name="search" className="h-3.5 w-3.5 shrink-0" />
            <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Search settings" aria-label="Search settings" />
          </label>
        </nav>

        <section data-testid="settings-island" aria-label={title} className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          <div ref={contentRef} className="wk-scroll">
            {pane === "where" ? (
              <WhereItLivesPane />
            ) : pane === "email" ? (
              <Suspense fallback={<p className="p-6">Loading email accounts…</p>}>
                <EmailAccountsPane />
              </Suspense>
            ) : (
              <div className="wk-spg">
                <div
                  className={cn(
                    "w-full",
                    active.page || pane === "devices" || pane === "activity"
                      ? "max-w-[1120px]"
                      : pane === "connections" || pane === "extensions"
                        ? "max-w-[1024px]"
                        : "max-w-column",
                  )}
                >
                  {active.page === "look" && <AssistantLookPane demo={demo} onSyncServerTheme={onSyncServerTheme} />}
                  {active.page === "modelsChrome" && <ModelsChromePane demo={demo} />}
                  {active.page === "teamPrivacy" && <TeamPrivacyPane demo={demo} initialAgentId={initialAgentId} opened={pane} />}
                  {pane === "devices" && (
                    <DevicesPane demo={demo} onStartHut={onStartHut} onStopHut={onStopHut} onMintLocalPairCode={onMintLocalPairCode} />
                  )}
                  {pane === "activity" && <ActivityPane demo={demo} initialTab={initialActivityTab ?? "running"} />}
                  {pane === "extensions" && <SettingsExtensionsPane />}
                  {pane === "connections" && <SettingsConnectionsPane initialPluginId={initialPluginId} />}
                  {pane === "credentials" && <SettingsCredentialsPane />}
                  {pane === "aboutYou" && <SettingsAboutYouPane />}
                  {pane === "sharing" && <SettingsSharingPane />}
                  {pane === "advanced" && <SettingsAdvancedPane isMac={isMac} />}
                  {pane === "updates" && <SettingsUpdatesPane />}
                </div>
              </div>
            )}
          </div>
        </section>
      </div>
    </WarmPage>
  );
}

/** W6.3: the assistant and the look; the rest of chat and appearance folds under it. */
function AssistantLookPane({ demo, onSyncServerTheme }: { demo: boolean; onSyncServerTheme: (page: ThemePage) => void }) {
  return (
    <>
      <W6AssistantLook demo={demo} onSyncServerTheme={onSyncServerTheme} />
      {!demo && (
        <W6More label="More chat and appearance settings" testId="w6-more-look">
          <div className="flex flex-col gap-[26px]">
            <SettingsEmberPane />
            <LookOverview onSyncServerTheme={onSyncServerTheme} />
            <SettingsAppearancePane onSyncServerTheme={onSyncServerTheme} showLook={false} />
          </div>
        </W6More>
      )}
    </>
  );
}

const NO_MODELS: W6ModelsChrome = { models: [], spaces: [], profiles: [], sitesFor: "", sites: [] };

/** W6.4: models beside Chrome profiles. Live, the AI accounts stand in for the per-job models the server lacks. */
function ModelsChromePane({ demo }: { demo: boolean }) {
  const chrome = useWorkspace((s) => s.state?.chrome);
  const model = useMemo<W6ModelsChrome>(
    () => (demo ? W6_DEMO_MODELS : { ...NO_MODELS, ...chromeFromServer(chrome ?? []) }),
    [chrome, demo],
  );
  if (demo) return <W6ModelsChromeView model={model} />;
  return (
    <W6ModelsChromeView
      model={model}
      stacked
      modelsFallback={
        <div className="flex flex-col gap-8">
          <SettingsProvidersPane />
          <SettingsAccountPane />
        </div>
      }
      chromeMore={
        <W6More label="Extension, tabs and hand-back" testId="w6-more-chrome">
          <SettingsChromePane />
        </W6More>
      }
    />
  );
}

/** W6.5: privacy & notifications (and teammates rules when the optional `agents` extension is enabled). */
function TeamPrivacyPane({ demo, initialAgentId, opened }: { demo: boolean; initialAgentId?: string; opened: SettingsPane }) {
  const agentsEnabled = useAgentsPluginEnabled();
  const agentsRuntime = useAgentsRuntime();

  if (!agentsEnabled) {
    return <SettingsPrivacyPane />;
  }

  return (
    <>
      {agentsRuntime ? <agentsRuntime.W6TeammatesPrivacy demo={demo} initialAgentId={initialAgentId} opened={opened} /> : null}
      {!demo && (
        <>
          <W6More label="Every teammate's rules and approvers" testId="w6-more-agents" open={opened === "agents" && !!initialAgentId}>
            <SettingsAgentsPane initialAgentId={initialAgentId} />
          </W6More>
          <W6More label="More privacy and notification settings" testId="w6-more-privacy">
            <SettingsPrivacyPane />
          </W6More>
        </>
      )}
    </>
  );
}

function DevicesPane({
  demo,
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
}: {
  demo: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
}) {
  if (demo) return <W6DevicesView model={W6_DEMO_DEVICES} />;
  return <LiveDevicesPane onStartHut={onStartHut} onStopHut={onStopHut} onMintLocalPairCode={onMintLocalPairCode} />;
}

/** W6.2 live: the devices the server knows, then the server itself, its logs and each device's telemetry. */
function LiveDevicesPane({
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
}: {
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
}) {
  const { model, reload } = useLiveDevices();
  return (
    <>
      <W6DevicesView model={model} onMintPairCode={onMintLocalPairCode} onChanged={reload} />
      <W6More label="This computer's server, pairing and logs" testId="w6-more-devices">
        <SettingsDevicesPane onStartHut={onStartHut} onStopHut={onStopHut} onMintLocalPairCode={onMintLocalPairCode} />
      </W6More>
      <W6More label="Each device's load and sessions" testId="w6-more-telemetry">
        <Suspense fallback={null}>
          <HutsPage embedded />
        </Suspense>
      </W6More>
    </>
  );
}

function ActivityPane({ demo, initialTab }: { demo: boolean; initialTab: "running" | "scheduled" }) {
  if (demo) return <DemoActivityPane initialTab={initialTab} />;
  return <LiveActivityPane initialTab={initialTab} />;
}

/** The preview's schedules switch on and off in place; nothing is saved. */
function DemoActivityPane({ initialTab }: { initialTab: ActivityPill }) {
  const [model, setModel] = useState(W6_DEMO_ACTIVITY);
  const toggle = (id: string, on: boolean) =>
    setModel((m) => ({ ...m, scheduled: m.scheduled.map((r) => (r.id === id ? { ...r, on } : r)) }));
  return <W6ActivityView model={model} onStop={() => undefined} onToggleScheduled={toggle} initialPill={initialTab} />;
}

/** W6.1 live: jobs and schedules from the server, then every session, service and job in full. */
function LiveActivityPane({ initialTab }: { initialTab: "running" | "scheduled" }) {
  const { model, stop } = useLiveActivity();
  const tasksEnabled = isTasksPluginEnabled();
  return (
    <>
      <W6ActivityView model={model} onStop={stop} initialPill={initialTab} />
      <W6More label="Sessions, services and every job" testId="w6-more-activity" open={initialTab === "scheduled"}>
        <Suspense fallback={null}>
          {tasksEnabled ? (
            <LazyPluginRouteView routeId={TASKS_ROUTE_IDS.working} params={{ tab: initialTab, embedded: "true" }} />
          ) : (
            <LazyScheduledPage embedded />
          )}
        </Suspense>
      </W6More>
    </>
  );
}
