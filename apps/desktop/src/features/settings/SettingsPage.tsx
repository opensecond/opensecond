import { Suspense, lazy, useEffect, useMemo, useState, type ReactNode } from "react";
import type { SettingsPane } from "@/app/routes.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { Icon, IconButton, IconScope, Input, cn } from "@/design-system/index.ts";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { SettingsProvidersPane } from "@/features/providers/SettingsProvidersPane.tsx";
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
  id: SettingsPane;
  group: "General" | "Runtime" | "Safety & Memory" | "System";
  label: string;
  keywords: string;
  icon: ReactNode;
}

const SETTINGS_NAV: readonly NavMeta[] = [
  {
    id: "ember",
    group: "General",
    label: "Ember & Chat",
    keywords: "name busy queue interrupt sidebar goals projects weekly report review progress rings",
    icon: <Icon name="sliders" className="h-4 w-4" />,
  },
  {
    id: "appearance",
    group: "General",
    label: "Appearance & Theme",
    keywords: "paper blue dark light system ember tint custom accent contrast reduced motion",
    icon: <Icon name="palette" className="h-4 w-4" />,
  },
  {
    id: "account",
    group: "Runtime",
    label: "Providers",
    keywords: "providers pools failover history quotas claude codex opencode acp billing account sign in",
    icon: <Icon name="cpu" className="h-4 w-4" />,
  },
  {
    id: "devices",
    group: "Runtime",
    label: "Devices",
    keywords: "device home remote companion worker pairing qr code failover primary fallback sidecar keep running logs",
    icon: <Icon name="laptop" className="h-4 w-4" />,
  },
  {
    id: "connections",
    group: "Runtime",
    label: "Connections",
    keywords:
      "plugins connections hub slack gmail whatsapp calendar chrome mac hands runners environments data sources mcp tools skills github linear notion filesystem postgres brave search bunyan memory qr reconnect",
    icon: <Icon name="plug" className="h-4 w-4" />,
  },
  {
    id: "activity",
    group: "Runtime",
    label: "Activity & Scheduled",
    keywords: "activity jobs background workers sessions services systemd running scheduled check-ins watches routines recurring",
    icon: <Icon name="activity" className="h-4 w-4" />,
  },
  {
    id: "chrome",
    group: "Runtime",
    label: "Chrome Profiles",
    keywords: "extension browser tabs takeover handback",
    icon: <Icon name="globe" className="h-4 w-4" />,
  },
  {
    id: "credentials",
    group: "Runtime",
    label: "Model & Credentials",
    keywords: "claude subscription cli oauth api key anthropic openai deepseek openrouter ollama endpoint",
    icon: <Icon name="key" className="h-4 w-4" />,
  },
  {
    id: "agents",
    group: "Safety & Memory",
    label: "Agents & Approvals",
    keywords: "policies locked approvers trusted requesters persona",
    icon: <Icon name="bot" className="h-4 w-4" />,
  },
  {
    id: "aboutYou",
    group: "Safety & Memory",
    label: "About You & Memory",
    keywords: "facts lessons trial rules forget export zip nightly",
    icon: <Icon name="heart-handshake" className="h-4 w-4" />,
  },
  {
    id: "privacy",
    group: "Safety & Memory",
    label: "Privacy & Notifications",
    keywords:
      "built-in ai focus ember lite perceive privacy memory guided setup agent permissions bypass websearch webfetch strict tools quiet hours alerts test archived notifications rooms mute sound preview badge icon custom title",
    icon: <Icon name="shield" className="h-4 w-4" />,
  },
  {
    id: "sharing",
    group: "Safety & Memory",
    label: "Sharing",
    keywords: "collaboration waitlist multi-hut",
    icon: <Icon name="share" className="h-4 w-4" />,
  },
  {
    id: "advanced",
    group: "System",
    label: "Shortcuts & Diagnostics",
    keywords: "keyboard shortcuts hotkeys loop lag workplace",
    icon: <Icon name="keyboard" className="h-4 w-4" />,
  },
  {
    id: "updates",
    group: "System",
    label: "Updates",
    keywords: "alpha beta stable version check release channel",
    icon: <Icon name="download" className="h-4 w-4" />,
  },
];

const GROUPS: readonly NavMeta["group"][] = ["General", "Runtime", "Safety & Memory", "System"];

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

/** Settings, drawn inside the full-window overlay: one 256px rail beside one floating content island (768px column, 1024px for wide panes). */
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
  const [pane, setPane] = useState<SettingsPane>(initialPluginId ? "connections" : (initialPane ?? "ember"));
  const [search, setSearch] = useState("");

  useEffect(() => {
    if (initialPluginId) {
      setPane("connections");
    } else if (initialPane) {
      setPane(initialPane);
    }
  }, [initialPane, initialPluginId]);

  const filteredNav = useMemo(() => {
    const q = search.trim().toLowerCase();
    return q ? SETTINGS_NAV.filter((n) => n.label.toLowerCase().includes(q) || n.keywords.toLowerCase().includes(q)) : SETTINGS_NAV;
  }, [search]);

  const selectPane = (next: SettingsPane) => {
    setPane(next);
    store.getState().navigate({ kind: "settings", pane: next });
  };

  const active = SETTINGS_NAV.find((n) => n.id === pane) ?? SETTINGS_NAV[0]!;
  const wide = pane === "connections" || pane === "agents" || pane === "activity" || pane === "account";
  const close = () => store.getState().closeSettings();

  return (
    <div data-testid="settings-page" className="flex min-h-0 flex-1 overflow-hidden">
      {/* The one Settings rail (256px) on the window frame. */}
      <aside data-testid="settings-rail" className="flex w-[256px] shrink-0 flex-col">
        {/* On the Mac, Back sits level with the window buttons. */}
        <div
          className="eh-drag-region flex h-[60px] shrink-0 items-end gap-1 px-3 pb-1.5"
          style={isMac ? { height: 42, alignItems: "center", paddingBottom: 0 } : undefined}
        >
          {isMac && <div className="w-[64px] shrink-0 self-stretch" aria-hidden="true" />}
          <button
            type="button"
            data-testid="settings-back"
            onClick={close}
            className="eh-no-drag flex h-[36px] items-center gap-2 rounded-[var(--eh-radius-row)] px-2.5 text-list font-medium text-[var(--eh-text-secondary)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            <Icon name="arrow-left" className="h-4 w-4" aria-hidden="true" />
            <span>Back to app</span>
          </button>
        </div>
        <div className="px-3 pt-2 pb-3">
          <Input
            leading={<Icon name="search" className="h-3.5 w-3.5" />}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search settings..."
            aria-label="Search settings"
            inputSize="sm"
          />
        </div>

        <nav aria-label="Settings sections" className="flex flex-1 flex-col gap-4 overflow-y-auto px-3 pb-4">
          {GROUPS.map((group) => {
            const items = filteredNav.filter((n) => n.group === group);
            if (items.length === 0) return null;
            return (
              <div key={group} className="flex flex-col gap-px">
                <div className="px-2.5 pb-1 text-micro font-medium tracking-[0.06em] text-[var(--eh-text-tertiary)] uppercase">{group}</div>
                {items.map((item) => {
                  const isActive = pane === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      data-testid={`settings-nav-${item.id}`}
                      aria-current={isActive ? "page" : undefined}
                      onClick={() => selectPane(item.id)}
                      className={cn(
                        "relative flex h-[32px] items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2.5 text-left text-list transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                        isActive
                          ? "eh-nav-active font-semibold text-[var(--eh-text)]"
                          : "text-[var(--eh-text-secondary)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
                      )}
                    >
                      <span className={isActive ? "eh-nav-icon" : "text-[var(--eh-text-muted)]"}>
                        <IconScope weight={isActive ? "duotone" : "regular"}>{item.icon}</IconScope>
                      </span>
                      <span className="truncate">{item.label}</span>
                    </button>
                  );
                })}
              </div>
            );
          })}
        </nav>
      </aside>

      {/* One floating content island. */}
      <div className="flex min-w-0 flex-1 flex-col py-3 pr-3">
        <section
          data-testid="settings-island"
          aria-label={active.label}
          className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-[16px] border border-[var(--eh-border-light)] bg-[var(--eh-surface)] shadow-xl"
        >
          <header className="eh-drag-region flex h-[52px] shrink-0 items-center justify-between gap-3 border-b border-[var(--eh-border-light)] px-6">
            <h1 className="truncate text-body font-bold tracking-[-0.02em] text-[var(--eh-text)]">{active.label}</h1>
            <IconButton
              className="eh-no-drag"
              variant="ghost"
              aria-label="Close settings"
              tooltip="Close settings"
              shortcut="Esc"
              onClick={close}
              icon={<Icon name="x" className="h-4 w-4" />}
            />
          </header>
          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-6">
            <div className={cn("mx-auto w-full pb-10", wide ? "max-w-[1024px]" : "max-w-column")}>
              {pane === "ember" && <SettingsEmberPane />}
              {pane === "appearance" && <SettingsAppearancePane onSyncServerTheme={onSyncServerTheme} />}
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
    </div>
  );
}
