import type { HealthPluginSummaryResponse } from "@opensecond/api-types";
import { createClientKernel, type ClientKernel, type ClientPlugin, type HostHttpClient } from "@opensecond/client-kernel";
import type { DeclarativeViewProvider, ExtensionViewActionEvent, ExtensionViewDocument } from "@opensecond/client-kernel/ui";
import { HEALTH_PLUGIN_ID, createHealthDeclarativeViewProvider, createHealthSummaryStore } from "@opensecond/ext-health";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLogSink, type LogSink } from "@/log";

type MockProps = {
  children?: ReactNode;
  testID?: string;
  accessibilityRole?: string;
  accessibilityLabel?: string;
  accessibilityState?: Record<string, unknown>;
  disabled?: boolean;
  editable?: boolean;
  value?: unknown;
  placeholder?: string;
  onPress?: () => void;
  onValueChange?: (next: boolean) => void;
  onChangeText?: (next: string) => void;
} & Record<string, unknown>;

const hookCtx = vi.hoisted(() => ({
  effects: [] as (() => void | (() => void))[],
  stateSlots: [] as unknown[],
  stateIdx: 0,
  capturedSubscribes: [] as (() => void)[],
  pressHandlers: new Map<string, () => void>(),
  switchHandlers: new Map<string, (next: boolean) => void>(),
  textHandlers: new Map<string, (next: string) => void>(),
  pressByLabel: new Map<string, () => void>(),
  switchByLabel: new Map<string, (next: boolean) => void>(),
  textByLabel: new Map<string, (next: string) => void>(),
}));

vi.mock("react", async (orig) => {
  const mod = await orig<typeof import("react")>();
  return {
    ...mod,
    useEffect: (fn: () => void | (() => void)) => {
      hookCtx.effects.push(fn);
    },
    useState: <T,>(initial: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] => {
      const idx = hookCtx.stateIdx++;
      if (!(idx in hookCtx.stateSlots)) {
        hookCtx.stateSlots[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      }
      const setState = (next: T | ((prev: T) => T)) => {
        const prev = hookCtx.stateSlots[idx] as T;
        hookCtx.stateSlots[idx] = typeof next === "function" ? (next as (prev: T) => T)(prev) : next;
      };
      return [hookCtx.stateSlots[idx] as T, setState];
    },
    useSyncExternalStore: <T,>(subscribe: (onChange: () => void) => () => void, getSnapshot: () => T, getServerSnapshot?: () => T): T => {
      hookCtx.capturedSubscribes.push(() => {
        subscribe(() => undefined);
      });
      return (getServerSnapshot ?? getSnapshot)();
    },
  };
});

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(styles: T) => styles, hairlineWidth: 1 },
  ActivityIndicator: () => <span data-spinner="true" />,
  View: ({ children, testID, accessibilityRole, accessibilityLabel }: MockProps) => (
    <div data-testid={testID} role={accessibilityRole} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  Text: ({ children, testID }: MockProps) => <span data-testid={testID}>{children}</span>,
  Pressable: ({ children, testID, accessibilityRole, accessibilityLabel, accessibilityState, disabled, onPress }: MockProps) => {
    if (testID && onPress) hookCtx.pressHandlers.set(testID, onPress);
    if (accessibilityLabel && onPress) hookCtx.pressByLabel.set(accessibilityLabel, onPress);
    return (
      <button
        type="button"
        data-testid={testID}
        role={accessibilityRole}
        aria-label={accessibilityLabel}
        aria-expanded={typeof accessibilityState?.expanded === "boolean" ? accessibilityState.expanded : undefined}
        aria-selected={typeof accessibilityState?.selected === "boolean" ? accessibilityState.selected : undefined}
        disabled={Boolean(disabled)}
      >
        {children}
      </button>
    );
  },
  Switch: ({ testID, accessibilityLabel, value, disabled, onValueChange }: MockProps) => {
    if (testID && onValueChange) hookCtx.switchHandlers.set(testID, onValueChange);
    if (accessibilityLabel && onValueChange) hookCtx.switchByLabel.set(accessibilityLabel, onValueChange);
    return (
      <input
        type="checkbox"
        data-testid={testID}
        aria-label={accessibilityLabel}
        defaultChecked={Boolean(value)}
        disabled={Boolean(disabled)}
      />
    );
  },
  TextInput: ({ testID, accessibilityLabel, value, placeholder, editable, onChangeText }: MockProps) => {
    if (testID && onChangeText) hookCtx.textHandlers.set(testID, onChangeText);
    if (accessibilityLabel && onChangeText) hookCtx.textByLabel.set(accessibilityLabel, onChangeText);
    return (
      <input
        type="text"
        data-testid={testID}
        aria-label={accessibilityLabel}
        defaultValue={String(value ?? "")}
        placeholder={placeholder}
        readOnly={editable === false}
      />
    );
  },
}));

vi.mock("@/ui/Icon", () => ({
  ICON_MAP: {
    "flash-outline": {},
    "chevron-up": {},
    "chevron-down": {},
    "chevron-forward": {},
    "warning-outline": {},
    "alert-circle-outline": {},
    "checkmark-circle-outline": {},
    "information-circle-outline": {},
  },
  Icon: ({ name, accessibilityLabel }: { name: string; accessibilityLabel?: string }) => (
    <i data-icon={name} aria-label={accessibilityLabel} />
  ),
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "light",
    contrast: "normal",
    borderWidth: 1,
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 20 },
    radius: { sm: 6, md: 10, lg: 14, pill: 999 },
    type: {
      body: { fontSize: 16 },
      headline: { fontSize: 16, fontWeight: "600" },
      callout: { fontSize: 15 },
      footnote: { fontSize: 13 },
      caption: { fontSize: 12 },
      title: { fontSize: 22, fontWeight: "700" },
    },
    warm: { sun: "#FFB800", sunPressed: "#E5A500", sunInk: "#111111" },
    colors: {
      surface: "#FFFFFF",
      surfaceRaised: "#F5F5F5",
      surfaceL4: "#EAEAEA",
      controlFill: "#F0F0F0",
      border: "#DDDDDD",
      borderDefault: "#DDDDDD",
      borderHeavy: "#888888",
      text: "#111111",
      textSecondary: "#555555",
      textTertiary: "#777777",
      accent: "#FF6A00",
      onAccent: "#FFFFFF",
      brand: "#FF6A00",
      brandPressed: "#E05D00",
      onBrand: "#FFFFFF",
      onPrimary: "#FFFFFF",
      onStatus: "#FFFFFF",
      toggleOn: "#FF6A00",
      switchThumb: "#FFFFFF",
      needsYou: "#FF6A00",
      working: "#007AFF",
      running: "#FF9500",
      done: "#16A34A",
      warning: "#CA8A04",
      danger: "#DC2626",
      statusSuccess: "#16A34A",
      statusWarning: "#CA8A04",
      statusError: "#DC2626",
      statusInfo: "#007AFF",
      statusSuccessBg: "#ECFDF3",
      statusWarningBg: "#FEFCE8",
      statusErrorBg: "#FEF2F2",
      statusInfoBg: "#EFF6FF",
      statusSuccessText: "#166534",
      statusWarningText: "#854D0E",
      statusErrorText: "#991B1B",
      statusInfoText: "#1D4ED8",
    },
  }),
}));

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const { DeclarativeExtensionView } = await import("./DeclarativeExtensionView");
const { PluginSlot } = await import("./PluginSlot");
const { PluginRouteScreen } = await import("./PluginRouteScreen");

function resetRenderSession(): void {
  hookCtx.effects.length = 0;
  hookCtx.stateSlots.length = 0;
  hookCtx.stateIdx = 0;
  hookCtx.capturedSubscribes.length = 0;
  hookCtx.pressHandlers.clear();
  hookCtx.switchHandlers.clear();
  hookCtx.textHandlers.clear();
  hookCtx.pressByLabel.clear();
  hookCtx.switchByLabel.clear();
  hookCtx.textByLabel.clear();
}

function render(element: ReactElement, keepState = false): string {
  hookCtx.effects.length = 0;
  hookCtx.stateIdx = 0;
  if (!keepState) hookCtx.stateSlots.length = 0;
  hookCtx.capturedSubscribes.length = 0;
  hookCtx.pressHandlers.clear();
  hookCtx.switchHandlers.clear();
  hookCtx.textHandlers.clear();
  hookCtx.pressByLabel.clear();
  hookCtx.switchByLabel.clear();
  hookCtx.textByLabel.clear();
  return renderToStaticMarkup(element);
}

let prevLogSink: LogSink | null = null;
beforeEach(() => {
  resetRenderSession();
  prevLogSink = setLogSink(() => undefined);
});

afterEach(() => {
  if (prevLogSink) {
    setLogSink(prevLogSink);
    prevLogSink = null;
  }
});

describe("DeclarativeExtensionView", () => {
  it("renders all 8 node kinds, honors icon fallback, and dispatches interactive events while guarding disabled/loading", () => {
    const events: ExtensionViewActionEvent[] = [];
    const doc: ExtensionViewDocument = {
      id: "full-doc",
      title: "Focus Summary",
      nodes: [
        {
          kind: "section",
          id: "overview",
          title: "Overview",
          subtitle: "Current block",
          badge: "Live",
          action: { id: "refresh", label: "Refresh", variant: "ghost" },
          children: [
            {
              kind: "kpi_grid",
              id: "kpis",
              items: [
                { id: "streak", label: "Streak", value: "5d", detail: "+1 today", tone: "success" },
                { id: "mins", label: "Minutes", value: "120" },
              ],
            },
            { kind: "metric_row", id: "remaining", label: "Remaining", value: "25m", detail: "Deep work", tone: "warn" },
            {
              kind: "toggle_row",
              id: "dnd",
              label: "Mute alerts",
              description: "Pause pings",
              checked: true,
              actionId: "toggle_dnd",
            },
            {
              kind: "toggle_row",
              id: "locked",
              label: "Locked toggle",
              checked: false,
              disabled: true,
              actionId: "toggle_locked",
            },
            {
              kind: "list_row",
              id: "task-1",
              title: "Ship renderer",
              subtitle: "Wave 2C",
              badge: "P1",
              tone: "danger",
              icon: "bolt",
              actionId: "open_task",
            },
            {
              kind: "list_row",
              id: "task-2",
              title: "Unknown icon row",
              icon: "not-a-real-icon",
            },
            {
              kind: "action_row",
              id: "controls",
              actions: [
                { id: "start", label: "Start", variant: "primary" },
                { id: "pause", label: "Pause", variant: "secondary", disabled: true },
                { id: "sync", label: "Syncing", variant: "secondary", loading: true },
              ],
            },
            {
              kind: "notice",
              id: "offline",
              tone: "warn",
              title: "Offline mode",
              body: "Queued locally.",
              action: { id: "retry", label: "Retry", variant: "primary" },
            },
            {
              kind: "field",
              id: "label",
              label: "Session label",
              fieldKind: "text",
              value: "Writing",
              placeholder: "Describe block",
              actionId: "set_label",
            },
            {
              kind: "field",
              id: "minutes",
              label: "Duration",
              fieldKind: "number",
              value: 25,
              actionId: "set_minutes",
            },
            {
              kind: "field",
              id: "mode",
              label: "Mode",
              fieldKind: "select",
              value: "strict",
              options: [
                { value: "strict", label: "Strict" },
                { value: "flexible", label: "Flexible" },
              ],
              actionId: "set_mode",
            },
          ],
        },
      ],
    };

    const html = render(
      <DeclarativeExtensionView
        document={doc}
        onAction={(e) => {
          events.push(e);
        }}
      />,
    );
    expect(html).toContain("Focus Summary");
    expect(html).toContain("Overview");
    expect(html).toContain("Streak");
    expect(html).toContain("5d");
    expect(html).toContain("Remaining");
    expect(html).toContain("25m");
    expect(html).toContain("Mute alerts");
    expect(html).toContain("Ship renderer");
    expect(html).toContain('data-icon="flash-outline"');
    expect(html).toContain("Unknown icon row");
    expect(html).toContain("Offline mode");
    expect(html).toContain("Session label");
    expect(html).toContain("Flexible");

    hookCtx.pressByLabel.get("Refresh")?.();
    hookCtx.pressByLabel.get("Start")?.();
    hookCtx.pressByLabel.get("Pause")?.();
    hookCtx.pressByLabel.get("Syncing")?.();
    hookCtx.pressByLabel.get("Retry")?.();
    hookCtx.switchByLabel.get("Mute alerts")?.(false);
    hookCtx.switchByLabel.get("Locked toggle")?.(true);
    hookCtx.textByLabel.get("Session label")?.("Design review");
    hookCtx.textByLabel.get("Duration")?.("45");
    hookCtx.textByLabel.get("Duration")?.("");
    hookCtx.pressHandlers.get("declarative-field-mode-option-flexible")?.();

    expect(events).toEqual([
      { actionId: "refresh" },
      { actionId: "start" },
      { actionId: "retry" },
      { actionId: "toggle_dnd", value: false },
      { actionId: "set_label", value: "Design review" },
      { actionId: "set_minutes", value: 45 },
      { actionId: "set_minutes", value: "" },
      { actionId: "set_mode", value: "flexible" },
    ]);
  });

  it("honors collapsible defaultExpanded=false and toggles expanded state", () => {
    const doc: ExtensionViewDocument = {
      id: "collapsible-doc",
      nodes: [
        {
          kind: "section",
          id: "details",
          title: "Details",
          collapsible: true,
          defaultExpanded: false,
          children: [{ kind: "metric_row", id: "hidden-metric", label: "Hidden metric", value: "99" }],
        },
      ],
    };

    const collapsedHtml = render(<DeclarativeExtensionView document={doc} />);
    expect(collapsedHtml).toContain("Details");
    expect(collapsedHtml).not.toContain("Hidden metric");
    expect(collapsedHtml).toContain('aria-expanded="false"');

    hookCtx.pressHandlers.get("declarative-section-toggle-details")?.();
    const expandedHtml = render(<DeclarativeExtensionView document={doc} />, true);
    expect(expandedHtml).toContain("Hidden metric");
    expect(expandedHtml).toContain('aria-expanded="true"');
  });

  it("renders emptyText when nodes array is empty", () => {
    const html = render(<DeclarativeExtensionView document={{ id: "empty-doc", nodes: [], emptyText: "Nothing to display yet." }} />);
    expect(html).toContain('data-testid="declarative-empty-empty-doc"');
    expect(html).toContain("Nothing to display yet.");
  });

  it("subscribes to DeclarativeViewProvider via useSyncExternalStore and reflects live updates", async () => {
    let count = 1;
    const listeners = new Set<() => void>();
    const provider: DeclarativeViewProvider = {
      subscribe(listener) {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      // Returns a fresh object literal on every read to verify version-based snapshot safety.
      getDocument() {
        return {
          id: "live-doc",
          nodes: [
            { kind: "metric_row", id: "count", label: "Count", value: String(count) },
            { kind: "action_row", id: "actions", actions: [{ id: "inc", label: "Increment", variant: "primary" }] },
          ],
        };
      },
      onAction(event) {
        if (event.actionId === "inc") {
          count += 1;
          for (const listener of listeners) listener();
        }
      },
    };

    const html1 = render(<DeclarativeExtensionView provider={provider} />);
    expect(html1).toContain(">1<");
    expect(hookCtx.capturedSubscribes.length).toBeGreaterThan(0);
    hookCtx.capturedSubscribes.forEach((attach) => attach());
    expect(listeners.size).toBeGreaterThan(0);

    hookCtx.pressByLabel.get("Increment")?.();
    const html2 = render(<DeclarativeExtensionView provider={provider} />, true);
    expect(html2).toContain(">2<");
  });

  it("renders real @opensecond/ext-health declarative view provider end-to-end and dispatches toggle and refresh actions", async () => {
    const summary: HealthPluginSummaryResponse = {
      pluginId: HEALTH_PLUGIN_ID,
      config: { turnContextEnabled: true, autoCloseWalkTasks: true, stepsTarget: 8000, minWalkMinutes: 20 },
      today: { date: "2026-12-28", steps: 6420, exerciseMin: 28, moveMin: 24, stepsTarget: 8000, openWalkTasks: 1 },
      sync: { healthAt: "2026-12-28T12:00:00Z", screentimeAt: null, timeZone: "UTC", notSentWhy: null, notSentAt: null, loggedWalkDays: 1 },
      counts: { syncEventsCount: 2, walkClosuresCount: 1, contextFramesServed: 3, taskEventsObserved: 4 },
      recentSyncEvents: [],
      recentWalkClosures: [],
    };
    const http: HostHttpClient = {
      get: vi.fn(async () => summary) as HostHttpClient["get"],
      post: vi.fn() as HostHttpClient["post"],
      put: vi.fn() as HostHttpClient["put"],
      patch: vi.fn() as HostHttpClient["patch"],
      delete: vi.fn() as HostHttpClient["delete"],
    };
    const store = createHealthSummaryStore(() => http);
    await store.refresh();

    const onUpdateConfig = vi.fn(async (patch) => ({ ...summary.config, ...patch }));
    const onRefresh = vi.fn();
    const provider = createHealthDeclarativeViewProvider({ store, surface: "settings", onUpdateConfig, onRefresh });

    const html = render(<DeclarativeExtensionView provider={provider} />);
    expect(html).toContain("6420 / 8000");
    expect(html).toContain("28 min");

    hookCtx.switchByLabel.get("Turn-context injection")?.(false);
    hookCtx.pressByLabel.get("Refresh")?.();
    expect(onUpdateConfig).toHaveBeenCalledWith({ turnContextEnabled: false });
    expect(onRefresh).toHaveBeenCalledTimes(1);
  });
});

describe("PluginSlot and PluginRouteScreen lazy activationEvents", () => {
  it("triggers kernel.activateForEvent('onSlot:*') and tolerates mock kernels without activateForEvent", async () => {
    const activated = vi.fn();
    const kernel = createClientKernel({ platform: "mobile" });
    const manifest: ClientPlugin["manifest"] = {
      id: "lazy-slot",
      name: "Lazy Slot",
      version: "0.1.0",
      description: "Activates on slot",
      platforms: ["mobile"],
      capabilities: ["ui_slots"],
      activationEvents: ["onSlot:right_rail"],
      uiSlots: [{ slot: "right_rail", slotId: "lazy-rail", title: "Lazy Rail", priority: 10 }],
    };
    kernel.registerLazyPlugin(manifest, async () => {
      activated("lazy-slot");
      return {
        manifest,
        setup(ctx) {
          ctx.registerSlot("lazy-rail", async () => ({ default: () => null }));
        },
      };
    });
    const spy = vi.spyOn(kernel, "activateForEvent");

    render(<PluginSlot slot="right_rail" kernel={kernel} />);
    for (const effect of hookCtx.effects) effect();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(spy).toHaveBeenCalledWith("onSlot:right_rail");
    expect(activated).toHaveBeenCalledWith("lazy-slot");

    // Lightweight mock kernel without activateForEvent must not throw.
    const mockKernel = {
      subscribe: () => () => undefined,
      getVersion: () => 0,
      resolveSlots: () => [],
    } as unknown as ClientKernel;
    expect(() => {
      render(<PluginSlot slot="right_rail" kernel={mockKernel} />);
      for (const effect of hookCtx.effects) effect();
    }).not.toThrow();
  });

  it("triggers kernel.activateForEvent('onRoute:*') and tolerates mock kernels without activateForEvent", async () => {
    const activated = vi.fn();
    const kernel = createClientKernel({ platform: "mobile" });
    const manifest: ClientPlugin["manifest"] = {
      id: "lazy-route",
      name: "Lazy Route",
      version: "0.1.0",
      description: "Activates on route",
      platforms: ["mobile"],
      capabilities: ["routes"],
      activationEvents: ["onRoute:LazyDemo"],
      routes: [{ routeId: "LazyDemo", title: "Lazy Demo", presentation: "screen" }],
    };
    kernel.registerLazyPlugin(manifest, async () => {
      activated("lazy-route");
      return {
        manifest,
        setup(ctx) {
          ctx.registerRoute("LazyDemo", async () => ({ default: () => null }));
        },
      };
    });
    const spy = vi.spyOn(kernel, "activateForEvent");

    render(<PluginRouteScreen routeId="LazyDemo" kernel={kernel} />);
    for (const effect of hookCtx.effects) effect();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(spy).toHaveBeenCalledWith("onRoute:LazyDemo");
    expect(activated).toHaveBeenCalledWith("lazy-route");

    const mockKernel = {
      subscribe: () => () => undefined,
      getVersion: () => 0,
      resolveRoute: () => undefined,
    } as unknown as ClientKernel;
    expect(() => {
      render(<PluginRouteScreen routeId="LazyDemo" kernel={mockKernel} />);
      for (const effect of hookCtx.effects) effect();
    }).not.toThrow();
  });

  it("ignores Object.prototype icon names like toString and constructor safely", () => {
    const provider: DeclarativeViewProvider = {
      subscribe: () => () => undefined,
      getDocument: () => ({
        id: "proto-icon-doc",
        title: "Proto Test",
        nodes: [
          { kind: "list_row", id: "r1", title: "Row 1", icon: "toString" },
          { kind: "list_row", id: "r2", title: "Row 2", icon: "constructor" },
          { kind: "list_row", id: "r3", title: "Row 3", icon: "__proto__" },
        ],
      }),
    };
    const html = render(<DeclarativeExtensionView provider={provider} />);
    expect(html).toContain("Row 1");
    expect(html).toContain("Row 2");
    expect(html).toContain("Row 3");
    expect(html).not.toContain('data-icon="toString"');
    expect(html).not.toContain('data-icon="constructor"');
  });
});
