import { Suspense, lazy, useEffect, useState, type ReactNode } from "react";
import type { ChatStyle, ContrastMode, Density, Radius, ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import { Button, Card, CardBody, Input, SegmentedControl, Switch, useTheme, useToast, Icon } from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import { THEME_OPTIONS, ThemeTile } from "./ThemeTile.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { isTasksPluginEnabled, navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";

const EmberModelCard = lazy(() => import("./EmberModelCard.tsx"));

/** Settings pane: Ember identity, its model, BusySendMode Queue/Interrupt, and sidebar visibility. */
export function SettingsEmberPane() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const busySendMode = useWorkspace((s) => s.busySendMode);
  const showContextIndicator = useWorkspace((s) => s.showContextIndicator);
  const showAllSidebarSections = useWorkspace((s) => s.showAllSidebarSections);

  const [emberName, setEmberName] = useState(state?.emberName?.name ?? "Ember");
  const [savingName, setSavingName] = useState(false);
  const [busyToggle, setBusyToggle] = useState(false);

  useEffect(() => {
    setEmberName(state?.emberName?.name ?? "Ember");
  }, [state?.emberName?.name]);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return undefined;
    const ctrl = new AbortController();
    client
      .getEmberName(ctrl.signal)
      .then((nameRes) => {
        setEmberName(nameRes.name);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, store]);

  const handleSaveName = async () => {
    const trimmed = emberName.trim();
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({ title: trimmed ? `Renamed assistant to ${trimmed}` : "Reset assistant name (preview)", tone: "success" });
      return;
    }
    setSavingName(true);
    try {
      const reply = await client.renameEmber(trimmed || null);
      setEmberName(reply.name);
      await store.getState().refreshRoomState();
      pushToast({ title: `Updated name to ${reply.name}`, tone: "success" });
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Could not rename assistant", tone: "danger" });
    } finally {
      setSavingName(false);
    }
  };

  const handleToggleOnDuty = async (on: boolean) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({ title: on ? "Assistant back on duty (preview)" : "Assistant paused (preview)", tone: "info" });
      return;
    }
    setBusyToggle(true);
    try {
      await client.applySettings({ on });
      await store.getState().refreshRoomState();
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Failed to update status", tone: "danger" });
    } finally {
      setBusyToggle(false);
    }
  };

  const hideGoals = Boolean(state?.ui?.hideGoals);
  const hideProjects = Boolean(state?.ui?.hideProjects);

  const toggleSidebarVisibility = async (patch: { hideGoals?: boolean; hideProjects?: boolean }) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({ title: "Updated sidebar visibility (preview)", tone: "info" });
      return;
    }
    await client.applySettings({ ui: { hideGoals: patch.hideGoals ?? hideGoals, hideProjects: patch.hideProjects ?? hideProjects } });
    await store.getState().refreshRoomState();
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-ember">
      <div>
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Assistant &amp; Chat Behavior</h2>
        <p className="text-caption text-[var(--eh-text-muted)]">
          Assistant identity, its model, busy turn handling, and sidebar structure.
        </p>
      </div>

      {/* Assistant Identity */}
      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className="flex flex-wrap items-end gap-2.5">
            <div className="min-w-[220px] flex-1">
              <Input
                label="Assistant name"
                value={emberName}
                onChange={(e) => setEmberName(e.target.value)}
                placeholder="Ember"
                hint="Shown in notifications, channel headers, and agent introductions."
              />
            </div>
            <Button
              size="md"
              variant="secondary"
              loading={savingName}
              onClick={() => {
                handleSaveName().catch(() => undefined);
              }}
            >
              Save name
            </Button>
          </div>

          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <Switch
              checked={state?.on ?? true}
              disabled={busyToggle}
              onCheckedChange={(checked) => {
                handleToggleOnDuty(checked).catch(() => undefined);
              }}
              label="Assistant on duty"
              description="Pause scheduled check-ins and proactive wakes without shutting down the host service."
            />
          </div>
        </CardBody>
      </Card>

      <Suspense fallback={null}>
        <EmberModelCard />
      </Suspense>

      {/* Sending While Busy */}
      <Card>
        <CardBody className="flex flex-col gap-2.5 py-3.5">
          <div className="flex items-center justify-between gap-3">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">Sending while working</div>
              <p className="text-caption text-[var(--eh-text-muted)]">
                Choose whether pressing Enter while your assistant is mid-turn queues behind the turn or interrupts immediately.
              </p>
            </div>
            <SegmentedControl
              aria-label="Sending while working mode"
              value={busySendMode}
              onChange={(val) => {
                store
                  .getState()
                  .setBusySendMode(val)
                  .catch(() => undefined);
              }}
              options={[
                { value: "queue", label: "Queue after turn" },
                { value: "interrupt", label: "Interrupt now" },
              ]}
            />
          </div>
          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <Switch
              checked={showContextIndicator}
              onCheckedChange={(checked) => {
                store
                  .getState()
                  .setShowContextIndicator(checked)
                  .catch((err) => {
                    pushToast({
                      title: err instanceof Error ? err.message : "Failed to update context indicator preference",
                      tone: "danger",
                    });
                  });
              }}
              label="Context usage indicator"
              description="Show a compact context window ring in the channel composer. Syncs across devices."
            />
          </div>
        </CardBody>
      </Card>

      {/* Weekly review: only shown when the Tasks & Goals extension is enabled. */}
      {isTasksPluginEnabled() && (
        <Card data-testid="settings-weekly-review">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                <Icon name="compass" weight="duotone" className="h-4 w-4 text-[var(--eh-text-muted)]" />
                <span>Weekly Review &amp; Goals</span>
              </div>
              <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                What you finished this week, the 8-week trend, and your ranked goals with their weekly rings.
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                data-testid="settings-open-weekly-report"
                iconLeft={<Icon name="compass" className="h-3.5 w-3.5" />}
                onClick={() => navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.weekly)}
              >
                Weekly Report
              </Button>
              <Button
                size="sm"
                variant="secondary"
                data-testid="settings-open-goals"
                iconLeft={<Icon name="target" className="h-3.5 w-3.5" />}
                onClick={() => navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.goals)}
              >
                Goals{(state?.goals?.length ?? 0) > 0 ? ` · ${state?.goals?.length}` : ""}
              </Button>
            </div>
          </CardBody>
        </Card>
      )}

      {/* Sidebar visibility */}
      <Card>
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
            <Icon name="sliders" weight="duotone" className="h-4 w-4 text-[var(--eh-text-muted)]" />
            <span>Sidebar Sections</span>
          </div>
          <div data-testid="settings-show-all-sidebar-sections">
            <Switch
              checked={showAllSidebarSections}
              onCheckedChange={(checked) => {
                store.getState().setShowAllSidebarSections(checked);
              }}
              label="Show all sidebar sections"
              description="Name the main chat after its channel and list your projects and plugin panels directly in the sidebar."
            />
          </div>
          <Switch
            checked={!hideProjects}
            onCheckedChange={(checked) => {
              toggleSidebarVisibility({ hideProjects: !checked }).catch(() => undefined);
            }}
            label="Show Projects in sidebar"
            description="Pin active projects for quick navigation from the left rail."
          />
          <Switch
            checked={!hideGoals}
            onCheckedChange={(checked) => {
              toggleSidebarVisibility({ hideGoals: !checked }).catch(() => undefined);
            }}
            label="Show Goals links"
            description="A Goals button in Projects and the Weekly Report, one click from your ranked goals and weekly rings."
          />
        </CardBody>
      </Card>
    </div>
  );
}

/** One row of the Appearance pane: title, a line of explanation, and the control on the right. */
function AppearanceRow({ title, detail, children }: { title: string; detail?: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] py-3">
      <div>
        <div className="text-list font-medium text-[var(--eh-text)]">{title}</div>
        {detail && <div className="text-caption text-[var(--eh-text-muted)]">{detail}</div>}
      </div>
      {children}
    </div>
  );
}

function AppearanceSection({ label, detail, children }: { label: string; detail?: string; children: ReactNode }) {
  return (
    <section className="flex flex-col">
      <div className="mb-2 text-micro font-semibold uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">{label}</div>
      {detail && <p className="-mt-1 mb-3 text-caption text-[var(--eh-text-muted)]">{detail}</p>}
      {children}
    </section>
  );
}

/** Settings pane: Light or dark, how dense, and how it moves. */
export function SettingsAppearancePane({
  onSyncServerTheme,
  showLook = true,
}: {
  onSyncServerTheme: (page: ThemePage) => void;
  /** Off where the W1 Look page already draws the three looks above it. */
  showLook?: boolean;
}) {
  const store = useWorkspaceStoreApi();
  const {
    choice,
    density,
    radius,
    contrast,
    chatStyle,
    reducedMotion,
    setAppearance,
    setDensity,
    setRadius,
    setContrast,
    setChatStyle,
    setReducedMotion,
  } = useTheme();

  const persistTheme = async (patch: ThemeChange) => {
    const serverPage = await store.getState().syncThemeToServer(patch);
    if (serverPage) onSyncServerTheme(serverPage);
  };

  return (
    <div className="flex flex-col gap-7" data-testid="settings-pane-appearance">
      {showLook && (
        <AppearanceSection label="Look" detail="Morning is bright and airy. Evening is a warm charcoal that’s easy on the eyes.">
          <div className="grid grid-cols-3 gap-3" data-testid="theme-picker">
            {THEME_OPTIONS.map((option) => (
              <ThemeTile
                key={option.appearance}
                appearance={option.appearance}
                name={option.name}
                active={choice.appearance === option.appearance}
                onSelect={() => {
                  setAppearance(option.appearance);
                  persistTheme({ appearance: option.appearance }).catch(() => undefined);
                }}
              />
            ))}
          </div>
        </AppearanceSection>
      )}

      <AppearanceSection label="Layout">
        <AppearanceRow title="Density" detail="Compact fits more rows in lists and chat">
          <SegmentedControl<Density>
            aria-label="Density"
            size="sm"
            value={density}
            onChange={(val) => {
              setDensity(val);
              persistTheme({ density: val }).catch(() => undefined);
            }}
            options={[
              { value: "compact", label: "Compact" },
              { value: "comfortable", label: "Comfortable" },
              { value: "spacious", label: "Spacious" },
            ]}
          />
        </AppearanceRow>
        <AppearanceRow title="Corners">
          <SegmentedControl<Radius>
            aria-label="Corners"
            size="sm"
            value={radius}
            onChange={(val) => {
              setRadius(val);
              persistTheme({ radius: val }).catch(() => undefined);
            }}
            options={[
              { value: "sharp", label: "Sharp" },
              { value: "balanced", label: "Rounded" },
              { value: "rounded", label: "Round" },
            ]}
          />
        </AppearanceRow>
        <AppearanceRow title="Chat style" detail="Bubbles, or a plain transcript">
          <SegmentedControl<ChatStyle>
            aria-label="Chat style"
            size="sm"
            value={chatStyle}
            onChange={(val) => {
              setChatStyle(val);
              persistTheme({ chatStyle: val }).catch(() => undefined);
            }}
            options={[
              { value: "open", label: "Transcript" },
              { value: "bubbles", label: "Bubbles" },
            ]}
          />
        </AppearanceRow>
      </AppearanceSection>

      <AppearanceSection label="Accessibility">
        <AppearanceRow title="Contrast" detail="Higher contrast makes faint text and lines stronger">
          <SegmentedControl<ContrastMode>
            aria-label="Contrast"
            size="sm"
            value={contrast}
            onChange={(val) => {
              setContrast(val);
              persistTheme({ contrast: val }).catch(() => undefined);
            }}
            options={[
              { value: "standard", label: "Standard" },
              { value: "high", label: "High" },
            ]}
          />
        </AppearanceRow>
        <AppearanceRow title="Reduce motion" detail="Fewer transitions across the app">
          <Switch aria-label="Reduce motion" checked={reducedMotion} onCheckedChange={(checked) => setReducedMotion(checked)} />
        </AppearanceRow>
      </AppearanceSection>
    </div>
  );
}

/** Settings pane: Ember account sign-in and linked homes. */
export function SettingsAccountPane() {
  const store = useWorkspaceStoreApi();
  const activeUrl = useWorkspace((s) => s.activeUrl);

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-account">
      <AccountSignInPanel variant="settings" activeServerUrl={activeUrl} getClient={() => store.getState().getClient()} />
    </div>
  );
}
