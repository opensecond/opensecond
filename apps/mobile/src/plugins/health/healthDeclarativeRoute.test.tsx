import type { HealthPluginSummaryResponse } from "@opensecond/api-types";
import { HOST_HTTP_TOKEN, createClientKernel, type HostHttpClient } from "@opensecond/client-kernel";
import { HEALTH_PLUGIN_ID } from "@opensecond/ext-health";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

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
  memoSlots: [] as unknown[],
  memoIdx: 0,
  stateSlots: [] as unknown[],
  stateIdx: 0,
  capturedSubscribes: [] as (() => void)[],
  pressByLabel: new Map<string, () => void>(),
  switchByLabel: new Map<string, (next: boolean) => void>(),
}));

vi.mock("react", async (orig) => {
  const mod = await orig<typeof import("react")>();
  return {
    ...mod,
    useEffect: (fn: () => void | (() => void)) => {
      hookCtx.effects.push(fn);
    },
    useMemo: <T,>(factory: () => T, deps?: readonly unknown[]): T => {
      const idx = hookCtx.memoIdx++;
      const prev = hookCtx.memoSlots[idx] as { value: T; deps?: readonly unknown[] } | undefined;
      const sameDeps =
        prev !== undefined &&
        deps !== undefined &&
        prev.deps !== undefined &&
        prev.deps.length === deps.length &&
        deps.every((d, i) => Object.is(d, prev.deps![i]));
      if (prev && sameDeps) {
        return prev.value;
      }
      const value = factory();
      hookCtx.memoSlots[idx] = { value, deps };
      return value;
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
  ScrollView: ({ children, testID }: MockProps) => <div data-testid={testID}>{children}</div>,
  View: ({ children, testID, accessibilityRole, accessibilityLabel }: MockProps) => (
    <div data-testid={testID} role={accessibilityRole} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  Text: ({ children, testID }: MockProps) => <span data-testid={testID}>{children}</span>,
  Pressable: ({ children, testID, accessibilityRole, accessibilityLabel, disabled, onPress }: MockProps) => {
    if (accessibilityLabel && onPress) hookCtx.pressByLabel.set(accessibilityLabel, onPress);
    return (
      <button type="button" data-testid={testID} role={accessibilityRole} aria-label={accessibilityLabel} disabled={Boolean(disabled)}>
        {children}
      </button>
    );
  },
  Switch: ({ testID, accessibilityLabel, value, disabled, onValueChange }: MockProps) => {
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
  TextInput: ({ testID, accessibilityLabel, value, placeholder, editable }: MockProps) => (
    <input
      type="text"
      data-testid={testID}
      aria-label={accessibilityLabel}
      defaultValue={String(value ?? "")}
      placeholder={placeholder}
      readOnly={editable === false}
    />
  ),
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
      textDisabled: "#999999",
      accent: "#0066CC",
      onAccent: "#FFFFFF",
      accentPress: "#0055AA",
      danger: "#CC0000",
      statusSuccess: "#1F883D",
      statusSuccessBg: "#E6F4EA",
      statusSuccessText: "#137333",
      statusWarning: "#B06000",
      statusWarningBg: "#FEF7E0",
      statusWarningText: "#7C4A00",
      statusError: "#CC0000",
      statusErrorBg: "#FCE8E6",
      statusErrorText: "#A50E0E",
    },
  }),
}));

const req = createRequire(import.meta.url);
const reactDomServer = req("react-dom/server") as { renderToStaticMarkup: (el: ReactElement) => string };

const { HEALTH_DETAILS_ROUTE_ID, healthPlugin } = await import("./index");
const { HealthDetailsRoute } = await import("./HealthDetailsRoute");

const sampleSummary: HealthPluginSummaryResponse = {
  pluginId: HEALTH_PLUGIN_ID,
  config: { turnContextEnabled: true, autoCloseWalkTasks: true, stepsTarget: 8000, minWalkMinutes: 20 },
  today: { date: "2026-12-28", steps: 7420, exerciseMin: 35, moveMin: 28, stepsTarget: 8000, openWalkTasks: 1 },
  sync: { healthAt: "2026-12-28T12:00:00Z", screentimeAt: null, timeZone: "UTC", notSentWhy: null, notSentAt: null, loggedWalkDays: 2 },
  counts: { syncEventsCount: 3, walkClosuresCount: 1, contextFramesServed: 4, taskEventsObserved: 5 },
  recentSyncEvents: [],
  recentWalkClosures: [],
};

function render(element: ReactElement, preserveHooks = false): string {
  hookCtx.effects = [];
  hookCtx.capturedSubscribes = [];
  hookCtx.pressByLabel.clear();
  hookCtx.switchByLabel.clear();
  hookCtx.memoIdx = 0;
  hookCtx.stateIdx = 0;
  if (!preserveHooks) {
    hookCtx.memoSlots = [];
    hookCtx.stateSlots = [];
  }
  return reactDomServer.renderToStaticMarkup(element);
}

async function flushAsync(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 10));
}

describe("healthPlugin declarative HealthDetails route", () => {
  beforeEach(() => {
    hookCtx.effects = [];
    hookCtx.memoSlots = [];
    hookCtx.memoIdx = 0;
    hookCtx.stateSlots = [];
    hookCtx.stateIdx = 0;
    hookCtx.capturedSubscribes = [];
    hookCtx.pressByLabel.clear();
    hookCtx.switchByLabel.clear();
  });

  it("declares HealthDetails route, onRoute:HealthDetails activation event, and keeps health-settings-row slot", () => {
    expect(healthPlugin.manifest.capabilities).toContain("routes");
    expect(healthPlugin.manifest.routes).toEqual([{ routeId: HEALTH_DETAILS_ROUTE_ID, title: "Health Summary", presentation: "screen" }]);
    expect(healthPlugin.manifest.activationEvents).toEqual(["onBoot", "onSlot:settings_panel", "onRoute:HealthDetails"]);
    expect(healthPlugin.manifest.uiSlots?.map((s) => s.slotId)).toEqual(["health-settings-row"]);
  });

  it("resolves HealthDetails lazily through the client kernel", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin(healthPlugin);

    const entry = kernel.resolveRoute(HEALTH_DETAILS_ROUTE_ID);
    expect(entry?.pluginId).toBe(HEALTH_PLUGIN_ID);
    expect(entry?.declaration).toEqual({ routeId: "HealthDetails", title: "Health Summary", presentation: "screen" });

    const loaded = await entry!.loader();
    expect(loaded.default).toBe(HealthDetailsRoute);
    expect(kernel.resolveSlots("settings_panel").map((s) => s.declaration.slotId)).toEqual(["health-settings-row"]);
  });

  it("renders @opensecond/ext-health/view through DeclarativeExtensionView and dispatches refresh and toggle via HOST_HTTP_TOKEN", async () => {
    const http: HostHttpClient = {
      get: vi.fn(async () => sampleSummary) as HostHttpClient["get"],
      post: vi.fn(async (_path, body) => ({
        ...sampleSummary.config,
        ...(body as Partial<HealthPluginSummaryResponse["config"]>),
      })) as HostHttpClient["post"],
      put: vi.fn() as HostHttpClient["put"],
      patch: vi.fn() as HostHttpClient["patch"],
      delete: vi.fn() as HostHttpClient["delete"],
    };
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerService(HOST_HTTP_TOKEN, http);
    kernel.registerPlugin(healthPlugin);

    const entry = kernel.resolveRoute(HEALTH_DETAILS_ROUTE_ID)!;
    const element = (
      <HealthDetailsRoute pluginId={entry.pluginId} manifest={entry.manifest} declaration={entry.declaration} kernel={kernel} />
    );

    const initialHtml = render(element);
    expect(initialHtml).toContain('data-testid="health-details-route"');
    expect(initialHtml).toContain('data-testid="health-declarative-view"');

    // Attach external store subscriptions and run mount effect to trigger initial store.refresh(http).
    hookCtx.capturedSubscribes.forEach((attach) => attach());
    for (const effect of hookCtx.effects) effect();
    await flushAsync();
    expect(http.get).toHaveBeenCalledWith("/api/plugins/health/summary");

    // Re-render with populated summary snapshot preserved in memoized store.
    const loadedHtml = render(element, true);
    expect(loadedHtml).toContain("7420 / 8000");
    expect(loadedHtml).toContain("35 min");

    // Trigger toggle and refresh actions through DeclarativeExtensionView -> provider -> HOST_HTTP_TOKEN.
    hookCtx.switchByLabel.get("Turn-context injection")?.(false);
    hookCtx.pressByLabel.get("Refresh")?.();
    await flushAsync();

    expect(http.post).toHaveBeenCalledWith("/api/plugins/health/config", { turnContextEnabled: false });
    expect(http.get).toHaveBeenCalledTimes(2);
  });
});
