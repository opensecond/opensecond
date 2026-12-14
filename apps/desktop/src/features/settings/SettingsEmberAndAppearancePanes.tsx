import { Suspense, lazy, useEffect, useState } from "react";
import type {
  Appearance,
  ChatStyle,
  ContrastMode,
  Density,
  FontFamily,
  Radius,
  ThemeChange,
  ThemePage,
  ThemePreset,
} from "@/design-system/theme/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Input,
  LivingEmberMark,
  SegmentedControl,
  Switch,
  cn,
  contrastRatio,
  normalizeHex,
  readableOn,
  useTheme,
  useToast,
  Icon,
  QUIET_PALETTES,
  QUIET_THEME_OPTIONS,
  type QuietThemeOption,
} from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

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
      pushToast({ title: on ? "Ember back on duty (preview)" : "Ember paused (preview)", tone: "info" });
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
        <h2 className="text-chat font-semibold text-[var(--eh-text)]">Ember &amp; Chat Behavior</h2>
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
                hint="Shown in notifications, room headers, and agent introductions."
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
              label="Ember on duty"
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
                Choose whether pressing Enter while Ember is mid-turn queues behind the turn or interrupts immediately.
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
              description="Show a compact context window ring in the room composer. Syncs across devices."
            />
          </div>
        </CardBody>
      </Card>

      {/* Weekly review: the report and goals live here and in Spotlight, not in the daily sidebar. */}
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
              onClick={() => store.getState().navigate({ kind: "report" })}
            >
              Weekly Report
            </Button>
            <Button
              size="sm"
              variant="secondary"
              data-testid="settings-open-goals"
              iconLeft={<Icon name="target" className="h-3.5 w-3.5" />}
              onClick={() => store.getState().navigate({ kind: "goals" })}
            >
              Goals{(state?.goals?.length ?? 0) > 0 ? ` · ${state?.goals?.length}` : ""}
            </Button>
          </div>
        </CardBody>
      </Card>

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
              description="Name the main chat after its room and list your projects and plugin panels directly in the sidebar."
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

interface PresetPreviewCardProps {
  preset: ThemePreset;
  active: boolean;
  scheme: "light" | "dark";
  onSelect: () => void;
}

function PresetPreviewCard({ preset, active, scheme, onSelect }: PresetPreviewCardProps) {
  const preview = scheme === "dark" ? preset.dark : preset.light;
  const alt = scheme === "dark" ? preset.light : preset.dark;
  return (
    <button
      type="button"
      data-testid={`preset-card-${preset.id}`}
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "flex flex-col gap-2.5 rounded-[var(--eh-radius-lg)] border p-3 text-left transition-colors",
        active
          ? "border-[var(--eh-selected-border)] bg-[var(--eh-selected-bg)]"
          : "border-[var(--eh-border)] bg-[var(--eh-surface)] hover:bg-[var(--eh-hover)]",
      )}
    >
      {/* Miniature desktop frame rendered in the preset's own light/dark tokens */}
      <div
        aria-hidden="true"
        className="flex h-[58px] w-full overflow-hidden rounded-[var(--eh-radius-md)] border"
        style={{ backgroundColor: preview.background, borderColor: preview.border }}
      >
        <div
          className="flex w-[28%] flex-col justify-between border-r p-1.5"
          style={{ backgroundColor: preview.background, borderColor: preview.border }}
        >
          <div className="flex items-center gap-1">
            <span className="h-1.5 w-1.5 rounded-full opacity-70" style={{ backgroundColor: preview.faint }} />
            <span className="h-1.5 w-1.5 rounded-full opacity-55" style={{ backgroundColor: preview.faint }} />
            <span className="h-1.5 w-1.5 rounded-full opacity-40" style={{ backgroundColor: preview.faint }} />
          </div>
          <div className="flex flex-col gap-1">
            <span className="h-1.5 w-full rounded-sm" style={{ backgroundColor: preview.accentSoft }} />
            <span className="h-1 w-3/4 rounded-sm opacity-65" style={{ backgroundColor: preview.muted }} />
          </div>
        </div>
        <div className="flex flex-1 flex-col justify-between p-1.5">
          <div
            className="flex flex-1 flex-col justify-between rounded-[var(--eh-radius-sm)] border p-1.5"
            style={{ backgroundColor: preview.surface, borderColor: preview.border }}
          >
            <div className="flex items-center justify-between gap-1">
              <span className="h-1.5 w-10 rounded-sm" style={{ backgroundColor: preview.text }} />
              <span
                className="flex h-2.5 w-2.5 items-center justify-center rounded-full border"
                style={{ backgroundColor: alt.background, borderColor: alt.border }}
                title="Opposite appearance accent"
              >
                <span className="h-1 w-1 rounded-full" style={{ backgroundColor: alt.accent }} />
              </span>
            </div>
            <div className="flex items-center justify-between gap-1.5">
              <span className="h-1 w-12 rounded-sm opacity-75" style={{ backgroundColor: preview.muted }} />
              <span className="h-2.5 w-6 rounded-sm" style={{ backgroundColor: preview.accent }} />
            </div>
          </div>
        </div>
      </div>

      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">{preset.name}</div>
          {preset.tagline && <div className="truncate text-caption text-[var(--eh-text-muted)]">{preset.tagline}</div>}
        </div>
        {active && (
          <Badge tone="accent" variant="solid" className="shrink-0">
            <Icon name="check" weight="bold" className="h-3 w-3" /> Active
          </Badge>
        )}
      </div>
    </button>
  );
}

interface QuietThemeTileProps {
  option: QuietThemeOption;
  active: boolean;
  onSelect: () => void;
}

/** One of the four themes: a miniature window drawn in the theme's own ladder and ink. */
function QuietThemeTile({ option, active, onSelect }: QuietThemeTileProps) {
  const p = QUIET_PALETTES[option.id];
  const glass = option.id === "liquid-glass";
  return (
    <button
      type="button"
      data-testid={`theme-option-${option.id}`}
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "group flex flex-col gap-2 rounded-[var(--eh-radius-card)] border p-2 text-left transition-colors",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active
          ? "border-[var(--eh-selected-border)] bg-[var(--eh-selected-bg)]"
          : "border-[var(--eh-border-default)] hover:bg-[var(--eh-nav-hover)]",
      )}
    >
      <div
        aria-hidden="true"
        className={cn("relative flex h-[76px] overflow-hidden rounded-[var(--eh-radius-field)]", glass && "eh-theme-tile-glass")}
        style={{ background: glass ? undefined : p.desktopChrome, border: `1px solid ${p.borderDefault}` }}
      >
        <div className="flex w-[30%] flex-col gap-1 p-1.5" style={{ background: p.desktopSidebar }}>
          <div className="h-1.5 w-3/4 rounded-full" style={{ background: p.textTertiary, opacity: 0.5 }} />
          <div className="h-2.5 rounded-[4px]" style={{ background: p.brandAccentBg }} />
          <div className="h-1.5 w-2/3 rounded-full" style={{ background: p.textTertiary, opacity: 0.35 }} />
        </div>
        <div
          className="m-1 ml-0 flex flex-1 flex-col justify-between rounded-[var(--eh-radius-sm)] p-1.5"
          style={{ background: p.desktopContent }}
        >
          <div className="ml-auto h-2.5 w-1/2 rounded-full" style={{ background: p.surfaceL3 }} />
          <div className="h-1.5 w-3/4 rounded-full" style={{ background: p.textSecondary, opacity: 0.6 }} />
          <div
            className="flex items-center justify-between rounded-full px-1 py-0.5"
            style={{ background: p.surfaceL2, border: `1px solid ${p.borderDefault}` }}
          >
            <div className="h-1 w-1/3 rounded-full" style={{ background: p.textTertiary, opacity: 0.5 }} />
            <div className="h-2.5 w-2.5 rounded-full" style={{ background: p.brand }} />
          </div>
        </div>
      </div>
      <div className="flex items-center justify-between gap-2 px-0.5">
        <div className="min-w-0">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">{option.name}</div>
          <div className="truncate text-micro text-[var(--eh-text-muted)]">{option.tagline}</div>
        </div>
        {active && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </div>
    </button>
  );
}

/** Settings pane: Visual Appearance Studio with preset cards, live layout/typography options, Ember tint, custom accent, and contrast preview. */
export function SettingsAppearancePane({ onSyncServerTheme }: { onSyncServerTheme: (page: ThemePage) => void }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const {
    page,
    choice,
    tokens,
    scheme,
    quietTheme,
    presets,
    tints,
    density,
    radius,
    font,
    contrast,
    chatStyle,
    reducedMotion,
    setPreset,
    setAppearance,
    setEmberTint,
    setCustomAccent,
    setDensity,
    setRadius,
    setFont,
    setContrast,
    setChatStyle,
    setReducedMotion,
  } = useTheme();

  const [hexDraft, setHexDraft] = useState(choice.accent ? choice.accent.replace(/^#/, "") : "");
  const [saving, setSaving] = useState(false);

  const normalizedDraft = hexDraft.trim() ? normalizeHex(`#${hexDraft.trim().replace(/^#/, "")}`) : null;
  const draftContrastBg = normalizedDraft ? contrastRatio(normalizedDraft, tokens.background) : null;
  const draftContrastSurface = normalizedDraft ? contrastRatio(normalizedDraft, tokens.surface) : null;

  const persistTheme = async (patch: ThemeChange) => {
    setSaving(true);
    try {
      const serverPage = await store.getState().syncThemeToServer(patch);
      if (serverPage) onSyncServerTheme(serverPage);
    } finally {
      setSaving(false);
    }
  };

  const modernPresets = presets.filter((p) => p.group === "modern");
  const classicPresets = presets.filter((p) => p.group !== "modern" && p.group !== "quiet");
  const followsSystem = choice.appearance === "system";
  const activeContrast = scheme === "dark" ? page.contrast.dark : page.contrast.light;

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-appearance">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h2 className="text-chat font-semibold text-[var(--eh-text)]">Appearance Studio</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Synced across desktop, mobile, and `/api/theme`, with APCA-tuned contrast.
          </p>
        </div>
        {saving && <Badge tone="neutral">Syncing…</Badge>}
      </div>

      {/* Theme: the four quiet monochrome themes */}
      <Card data-testid="theme-picker">
        <CardBody className="flex flex-col gap-3 py-[var(--eh-card-pad)]">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="text-body font-semibold text-[var(--eh-text)]">Theme</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                Calm surfaces with one focal accent; status colours keep their meaning.
              </div>
            </div>
            <Switch
              label="Match system"
              checked={followsSystem}
              onCheckedChange={(on) => {
                const next: Appearance = on ? "system" : scheme;
                setAppearance(next);
                persistTheme({ appearance: next }).catch(() => undefined);
              }}
            />
          </div>
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            {QUIET_THEME_OPTIONS.map((option) => (
              <QuietThemeTile
                key={option.id}
                option={option}
                active={quietTheme === option.id}
                onSelect={() => {
                  setPreset(option.preset);
                  setAppearance(option.appearance);
                  persistTheme({ preset: option.preset, appearance: option.appearance }).catch(() => undefined);
                }}
              />
            ))}
          </div>
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-light)] pt-3">
            <div className="text-caption text-[var(--eh-text-muted)]">Appearance</div>
            <SegmentedControl<Appearance>
              aria-label="Color appearance"
              size="sm"
              value={choice.appearance}
              onChange={(val) => {
                setAppearance(val);
                persistTheme({ appearance: val }).catch(() => undefined);
              }}
              options={[
                { value: "system", label: "System" },
                { value: "light", label: "Light" },
                { value: "dark", label: "Dark" },
              ]}
            />
          </div>
        </CardBody>
      </Card>

      {/* Earlier accent palettes stay selectable so a saved choice keeps working */}
      <details className="group flex flex-col gap-2.5" open={quietTheme === null}>
        <summary className="cursor-pointer select-none text-micro font-medium uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">
          Earlier accent palettes
        </summary>
        {modernPresets.length > 0 && (
          <div className="mt-2.5 flex flex-col gap-2.5">
            <div className="text-micro font-medium uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">Modern</div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {modernPresets.map((preset) => (
                <PresetPreviewCard
                  key={preset.id}
                  preset={preset}
                  active={choice.preset === preset.id}
                  scheme={scheme}
                  onSelect={() => {
                    setPreset(preset.id);
                    persistTheme({ preset: preset.id }).catch(() => undefined);
                  }}
                />
              ))}
            </div>
          </div>
        )}

        {classicPresets.length > 0 && (
          <div className="mt-2.5 flex flex-col gap-2.5">
            {modernPresets.length > 0 && (
              <div className="text-micro font-medium uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">Classic</div>
            )}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {classicPresets.map((preset) => (
                <PresetPreviewCard
                  key={preset.id}
                  preset={preset}
                  active={choice.preset === preset.id}
                  scheme={scheme}
                  onSelect={() => {
                    setPreset(preset.id);
                    persistTheme({ preset: preset.id }).catch(() => undefined);
                  }}
                />
              ))}
            </div>
          </div>
        )}
      </details>

      {/* Interface & Typography Controls */}
      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div>
            <div className="text-list font-semibold text-[var(--eh-text)]">Interface &amp; Typography</div>
            <div className="text-caption text-[var(--eh-text-muted)]">
              Live spacing, corner radius, typography, contrast, and chat framing synced across devices.
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Density</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Control height, text scale, and card padding.</div>
            </div>
            <SegmentedControl<Density>
              aria-label="Density"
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
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Corner radius</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Adjust crispness across cards, inputs, and buttons.</div>
            </div>
            <SegmentedControl<Radius>
              aria-label="Corner radius"
              value={radius}
              onChange={(val) => {
                setRadius(val);
                persistTheme({ radius: val }).catch(() => undefined);
              }}
              options={[
                { value: "sharp", label: "Sharp" },
                { value: "balanced", label: "Balanced" },
                { value: "rounded", label: "Rounded" },
              ]}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Font family</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Primary interface typeface across workspace views.</div>
            </div>
            <SegmentedControl<FontFamily>
              aria-label="Font family"
              value={font}
              onChange={(val) => {
                setFont(val);
                persistTheme({ font: val }).catch(() => undefined);
              }}
              options={[
                { value: "sans", label: "Sans" },
                { value: "geometric", label: "Geometric" },
                { value: "editorial", label: "Editorial" },
                { value: "mono", label: "Mono" },
              ]}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Contrast</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Boost borders, dividers, and secondary text legibility.</div>
            </div>
            <SegmentedControl<ContrastMode>
              aria-label="Contrast"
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
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div>
              <div className="text-list font-medium text-[var(--eh-text)]">Chat style</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Open editorial flow or contained assistant bubbles.</div>
            </div>
            <SegmentedControl<ChatStyle>
              aria-label="Chat style"
              value={chatStyle}
              onChange={(val) => {
                setChatStyle(val);
                persistTheme({ chatStyle: val }).catch(() => undefined);
              }}
              options={[
                { value: "open", label: "Open" },
                { value: "bubbles", label: "Bubbles" },
              ]}
            />
          </div>
        </CardBody>
      </Card>

      {/* Ember tint + Custom Accent */}
      <Card>
        <CardBody className="flex flex-col gap-4 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">Living Ember mark tint</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Subtle personality tint across header and active indicators.</div>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {tints.map((t) => {
                const selected = (choice.emberTint ?? "ember") === t.id;
                return (
                  <Button
                    key={t.id}
                    size="sm"
                    variant={selected ? "primary" : "secondary"}
                    onClick={() => {
                      setEmberTint(t.id);
                      persistTheme({ emberTint: t.id }).catch(() => undefined);
                    }}
                  >
                    {t.name}
                  </Button>
                );
              })}
            </div>
          </div>

          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <div className="flex flex-wrap items-end gap-2.5">
              <div className="min-w-[200px] flex-1">
                <Input
                  label="Custom accent hex"
                  monospace
                  value={hexDraft}
                  onChange={(e) => setHexDraft(e.target.value)}
                  placeholder="e.g. D97757"
                  hint="Overrides preset accent; automatically lifted/darkened if contrast is below 4.5:1."
                />
              </div>
              <Button
                size="md"
                variant="secondary"
                disabled={!normalizedDraft}
                iconLeft={<Icon name="palette" className="h-3.5 w-3.5" />}
                onClick={() => {
                  if (!normalizedDraft) return;
                  setCustomAccent(normalizedDraft);
                  persistTheme({ accent: normalizedDraft }).catch(() => undefined);
                  pushToast({ title: "Applied custom accent", tone: "success" });
                }}
              >
                Apply
              </Button>
              <Button
                size="md"
                variant="ghost"
                disabled={!choice.accent && !hexDraft}
                onClick={() => {
                  setHexDraft("");
                  setCustomAccent(null);
                  persistTheme({ accent: null }).catch(() => undefined);
                }}
              >
                Reset
              </Button>
            </div>

            {normalizedDraft && draftContrastBg !== null && draftContrastSurface !== null && (
              <div className="mt-2.5 flex flex-wrap items-center gap-2 text-caption">
                <span
                  className="inline-flex items-center rounded px-2 py-0.5 text-caption font-medium"
                  style={{ backgroundColor: normalizedDraft, color: readableOn(normalizedDraft) }}
                >
                  Sample button
                </span>
                <Badge tone={draftContrastBg >= 4.5 ? "success" : "warn"}>vs Ground {draftContrastBg.toFixed(2)}:1</Badge>
                <Badge tone={draftContrastSurface >= 4.5 ? "success" : "warn"}>vs Surface {draftContrastSurface.toFixed(2)}:1</Badge>
              </div>
            )}
          </div>

          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <Switch
              checked={reducedMotion}
              onCheckedChange={(checked) => setReducedMotion(checked)}
              label="Reduced motion"
              description="Minimize spring and shimmer transitions throughout the desktop app."
            />
          </div>
        </CardBody>
      </Card>

      {/* Live Studio Preview */}
      <Card className="border-[var(--eh-border)] bg-[var(--eh-surface-raised)]" data-testid="appearance-live-preview">
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-3">
              <LivingEmberMark size={26} state="idle" />
              <div>
                <div className="text-list font-semibold text-[var(--eh-text)]">Live Studio Preview</div>
                <div className="text-caption text-[var(--eh-text-muted)]">
                  Contrast AA: {page.contrast.aa ? "Verified" : "Auto-adjusted"} · Surface contrast{" "}
                  {activeContrast.accentOnSurface.toFixed(1)}:1 · {density} · {radius} · {font} · {chatStyle}
                </div>
              </div>
            </div>
            <Button size="sm" variant="primary">
              Primary Action
            </Button>
          </div>

          <div className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] p-3">
            <div className="flex justify-end">
              <div
                className="max-w-[78%] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3 py-1.5 text-caption text-[var(--eh-on-bubble-mine)]"
                style={{ borderRadius: "var(--eh-radius-bubble)", borderBottomRightRadius: "var(--eh-radius-sm)" }}
              >
                Show today&apos;s workspace summary
              </div>
            </div>
            <div className="flex flex-col items-start gap-1">
              <div className="flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text)]">
                <LivingEmberMark size={13} state="idle" />
                <span>Ember</span>
                <span className="font-normal text-[var(--eh-text-faint)]">now</span>
              </div>
              <div
                className={cn(
                  "text-caption text-[var(--eh-text)]",
                  chatStyle === "bubbles" &&
                    "border border-[var(--eh-bubble-theirs-edge)] bg-[var(--eh-bubble-theirs)] px-3 py-1.5 shadow-[var(--eh-shadow-xs)]",
                )}
                style={chatStyle === "bubbles" ? { borderRadius: "var(--eh-radius-bubble)" } : undefined}
              >
                All checks passed and your tokens are synced cleanly.
              </div>
            </div>
          </div>
        </CardBody>
      </Card>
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
