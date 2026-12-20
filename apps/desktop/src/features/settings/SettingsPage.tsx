import { Suspense, lazy, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { SettingsPane } from "@/app/routes.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { Icon, Input, cn } from "@/design-system/index.ts";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { SettingsProvidersPane } from "@/features/providers/SettingsProvidersPane.tsx";
import { LookOverview } from "./LookOverview.tsx";
import { SettingsConnectionsPane, SettingsChromePane } from "./SettingsConnectionsAndChromePanes.tsx";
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

const WorkingPage = lazy(() => import("@/features/working/WorkingPage.tsx").then((m) => ({ default: m.WorkingPage })));

interface NavMeta {
  /** Its own key: two entries may open the same pane (Notifications opens Privacy at its notifications). */
  key: string;
  id: SettingsPane;
  /** The eight W1 sections first, everything else under them. */
  group: "main" | "more";
  label: string;
  keywords: string;
  icon: ReactNode;
  /** Scrolls the pane to this element once it opens. */
  anchor?: string;
}

const ICON = "h-[17px] w-[17px]";

const SETTINGS_NAV: readonly NavMeta[] = [
  {
    key: "appearance",
    id: "appearance",
    group: "main",
    label: "Look",
    keywords:
      "appearance theme morning evening follow the sun dark light system tint custom accent contrast reduced motion privacy wall where it lives",
    icon: <Icon name="sun" className={ICON} />,
  },
  {
    key: "privacy",
    id: "privacy",
    group: "main",
    label: "Privacy",
    keywords:
      "built-in ai focus lite perceive privacy memory guided setup agent permissions bypass websearch webfetch strict tools local only wall guard",
    icon: <Icon name="shield" className={ICON} />,
  },
  {
    key: "devices",
    id: "devices",
    group: "main",
    label: "Where it lives",
    keywords: "device home remote companion worker pairing qr code failover primary fallback sidecar keep running logs cloud mac",
    icon: <Icon name="laptop" className={ICON} />,
  },
  {
    key: "agents",
    id: "agents",
    group: "main",
    label: "Teammates",
    keywords: "agents teammates approvals policies locked approvers trusted requesters persona",
    icon: <Icon name="users" className={ICON} />,
  },
  {
    key: "aboutYou",
    id: "aboutYou",
    group: "main",
    label: "Memory",
    keywords: "about you facts lessons trial rules forget export zip nightly",
    icon: <Icon name="heart-handshake" className={ICON} />,
  },
  {
    key: "account",
    id: "account",
    group: "main",
    label: "AI plan",
    keywords: "models providers pools failover history quotas claude codex opencode acp billing account sign in plan",
    icon: <Icon name="cpu" className={ICON} />,
  },
  {
    key: "notifications",
    id: "privacy",
    group: "main",
    label: "Notifications",
    keywords: "quiet hours alerts test archived notifications rooms mute sound preview badge icon custom title",
    icon: <Icon name="bell" className={ICON} />,
    anchor: "settings-notifications",
  },
  {
    key: "updates",
    id: "updates",
    group: "main",
    label: "Updates",
    keywords: "alpha beta stable version check release channel",
    icon: <Icon name="refresh" className={ICON} />,
  },
  {
    key: "ember",
    id: "ember",
    group: "more",
    label: "Assistant & chat",
    keywords: "name busy queue interrupt sidebar goals projects weekly report review progress rings",
    icon: <Icon name="sliders" className={ICON} />,
  },
  {
    key: "connections",
    id: "connections",
    group: "more",
    label: "Apps & connections",
    keywords:
      "plugins connections hub slack gmail whatsapp calendar chrome mac hands runners environments data sources mcp tools skills github linear notion filesystem postgres brave search bunyan memory qr reconnect",
    icon: <Icon name="plug" className={ICON} />,
  },
  {
    key: "activity",
    id: "activity",
    group: "more",
    label: "Activity & scheduled",
    keywords: "activity jobs background workers sessions services systemd running scheduled check-ins watches routines recurring",
    icon: <Icon name="activity" className={ICON} />,
  },
  {
    key: "chrome",
    id: "chrome",
    group: "more",
    label: "Chrome profiles",
    keywords: "extension browser tabs takeover handback",
    icon: <Icon name="globe" className={ICON} />,
  },
  {
    key: "credentials",
    id: "credentials",
    group: "more",
    label: "Sign-ins & keys",
    keywords: "credentials claude subscription cli oauth api key anthropic openai deepseek openrouter ollama endpoint",
    icon: <Icon name="key" className={ICON} />,
  },
  {
    key: "sharing",
    id: "sharing",
    group: "more",
    label: "Sharing",
    keywords: "collaboration waitlist multi-hut",
    icon: <Icon name="share" className={ICON} />,
  },
  {
    key: "advanced",
    id: "advanced",
    group: "more",
    label: "Shortcuts & diagnostics",
    keywords: "keyboard shortcuts hotkeys loop lag workplace",
    icon: <Icon name="keyboard" className={ICON} />,
  },
];

export interface SettingsPageProps {
  initialPane?: SettingsPane;
  initialPluginId?: string;
  /** The agent the Agents pane opens on. */
  initialAgentId?: string;
  isMac: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSyncServerTheme: (page: ThemePage) => void;
}

/**
 * Settings beside the workspace sidebar (W1.7): a 204px column of sections (Look, Privacy, Where it lives, Teammates,
 * Memory, AI plan, Notifications, Updates, then the rest under a search) and the open section beside it.
 */
export function SettingsPage({
  initialPane,
  initialPluginId,
  initialAgentId,
  isMac,
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
  onSyncServerTheme,
}: SettingsPageProps) {
  const store = useWorkspaceStoreApi();
  const [pane, setPane] = useState<SettingsPane>(initialPluginId ? "connections" : (initialPane ?? "appearance"));
  const [navKey, setNavKey] = useState<string>(initialPluginId ? "connections" : (initialPane ?? "appearance"));
  const [search, setSearch] = useState("");
  const [anchor, setAnchor] = useState<string | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (initialPluginId) {
      setPane("connections");
      setNavKey("connections");
    } else if (initialPane) {
      setPane(initialPane);
      setNavKey((key) => (SETTINGS_NAV.find((n) => n.key === key)?.id === initialPane ? key : initialPane));
    }
  }, [initialPane, initialPluginId]);

  useEffect(() => {
    const el = contentRef.current;
    if (!el) return;
    const target = anchor ? el.querySelector<HTMLElement>(`#${anchor}`) : null;
    if (target?.scrollIntoView) target.scrollIntoView({ block: "start" });
    else el.scrollTop = 0;
  }, [anchor, pane]);

  const filteredNav = useMemo(() => {
    const q = search.trim().toLowerCase();
    return q ? SETTINGS_NAV.filter((n) => n.label.toLowerCase().includes(q) || n.keywords.toLowerCase().includes(q)) : SETTINGS_NAV;
  }, [search]);

  const select = (item: NavMeta) => {
    setPane(item.id);
    setNavKey(item.key);
    setAnchor(item.anchor ?? null);
    store.getState().navigate({ kind: "settings", pane: item.id });
  };

  const active = SETTINGS_NAV.find((n) => n.key === navKey) ?? SETTINGS_NAV.find((n) => n.id === pane) ?? SETTINGS_NAV[0]!;
  const wide = pane === "connections" || pane === "agents" || pane === "activity" || pane === "account" || pane === "appearance";

  const navButton = (item: NavMeta) => {
    const isActive = active.key === item.key;
    return (
      <button
        key={item.key}
        type="button"
        data-testid={`settings-nav-${item.key}`}
        aria-current={isActive ? "page" : undefined}
        onClick={() => select(item)}
        className={cn(
          "flex h-9 shrink-0 items-center gap-[11px] rounded-[10px] px-3 text-left text-body font-medium transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
          isActive
            ? "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
            : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
        )}
      >
        <span className="shrink-0">{item.icon}</span>
        <span className="truncate">{item.label}</span>
      </button>
    );
  };

  const main = filteredNav.filter((n) => n.group === "main");
  const more = filteredNav.filter((n) => n.group === "more");

  return (
    <div data-testid="settings-page" className="flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-bg)]">
      <nav
        data-testid="settings-rail"
        aria-label="Settings sections"
        className="flex w-[204px] shrink-0 flex-col gap-0.5 overflow-y-auto border-r border-[var(--eh-border-subtle)] px-3 py-[22px]"
      >
        {main.map(navButton)}
        <div className="mx-1 my-3 border-t border-[var(--eh-border-subtle)]" />
        <div className="px-0.5 pb-2">
          <Input
            leading={<Icon name="search" className="h-3.5 w-3.5" />}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search settings"
            aria-label="Search settings"
            inputSize="sm"
          />
        </div>
        {more.map(navButton)}
      </nav>

      <section data-testid="settings-island" aria-label={active.label} className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        <div ref={contentRef} className="min-h-0 flex-1 overflow-y-auto px-11 pt-6">
          <div className={cn("w-full pb-10", wide ? "max-w-[1024px]" : "max-w-column")}>
            {pane === "ember" && <SettingsEmberPane />}
            {pane === "appearance" && (
              <div className="flex flex-col gap-[26px]">
                <LookOverview onSyncServerTheme={onSyncServerTheme} />
                <SettingsAppearancePane onSyncServerTheme={onSyncServerTheme} showLook={false} />
              </div>
            )}
            {pane === "account" && (
              <div className="flex flex-col gap-8">
                <SettingsProvidersPane />
                <SettingsAccountPane />
              </div>
            )}
            {pane === "devices" && (
              <SettingsDevicesPane onStartHut={onStartHut} onStopHut={onStopHut} onMintLocalPairCode={onMintLocalPairCode} />
            )}
            {pane === "connections" && <SettingsConnectionsPane initialPluginId={initialPluginId} />}
            {pane === "activity" && (
              <Suspense fallback={null}>
                <WorkingPage embedded />
              </Suspense>
            )}
            {pane === "chrome" && <SettingsChromePane />}
            {pane === "credentials" && <SettingsCredentialsPane />}
            {pane === "agents" && <SettingsAgentsPane initialAgentId={initialAgentId} />}
            {pane === "aboutYou" && <SettingsAboutYouPane />}
            {pane === "privacy" && <SettingsPrivacyPane />}
            {pane === "sharing" && <SettingsSharingPane />}
            {pane === "advanced" && <SettingsAdvancedPane isMac={isMac} />}
            {pane === "updates" && <SettingsUpdatesPane />}
          </div>
        </div>
      </section>
    </div>
  );
}
