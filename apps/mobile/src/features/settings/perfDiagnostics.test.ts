import { createClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { createRequire } from "node:module";
import { createElement, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mobilePerf } from "@/state/clientPerf";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface MockProps {
  children?: ReactNode;
  title?: string;
  subtitle?: string;
  footer?: string;
  label?: string;
  destructive?: boolean;
}

const pluginMocks = vi.hoisted(() => ({
  memoryEnabled: true,
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  Alert: { alert: vi.fn() },
  Linking: { openURL: vi.fn(() => Promise.resolve()) },
  View: ({ children }: MockProps) => createElement("div", null, children),
}));
vi.mock("expo-constants", () => ({ default: { expoConfig: { version: "0.1.0", ios: { buildNumber: "1" } } } }));
vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ navigate: vi.fn() }) }));
vi.mock("@/features/ember/name", () => ({ emberCalled: () => "Ember" }));
vi.mock("@/features/ember/LookPicker", () => ({ LookPicker: () => null }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/plugins", () => ({
  PluginSlot: () => null,
  usePluginEnabled: (id: string) => (id === "memory" ? pluginMocks.memoryEnabled : true),
}));
vi.mock("@/services", () => ({ sessionStore: { getState: () => ({ signOut: vi.fn(() => Promise.resolve()) }) } }));
vi.mock("@/state/connection", () => ({ connectionDiagnosis: () => "online", offlineReason: () => null }));
vi.mock("@/state/hooks", () => ({
  useConnection: (selector: () => unknown) => selector(),
  useSession: (selector: (s: { status: string; serverUrl: string | null; machineId: string | null }) => unknown) =>
    selector({ status: "signedIn", serverUrl: "https://example.test", machineId: "dev-1" }),
}));
vi.mock("@/state/queries", () => ({ useOpenSecondState: () => ({ data: undefined, refetch: vi.fn(() => Promise.resolve()) }) }));
vi.mock("@/theme", () => ({ useTheme: () => ({ spacing: { lg: 16, md: 12 } }) }));
vi.mock("@/ui", () => ({
  Button: ({ label }: MockProps) => createElement("button", null, label),
  Chip: ({ label }: MockProps) => createElement("span", null, label),
  ListRow: ({ title, subtitle, destructive }: MockProps) =>
    createElement(
      "div",
      { "data-row": title, "data-destructive": destructive ? "true" : undefined },
      createElement("strong", null, title),
      subtitle ? createElement("small", null, subtitle) : null,
    ),
  Screen: ({ children }: MockProps) => createElement("main", null, children),
  Section: ({ title, footer, children }: MockProps) =>
    createElement(
      "section",
      { "data-section": title },
      title ? createElement("h2", null, title) : null,
      children,
      footer ? createElement("p", null, footer) : null,
    ),
  SectionDynamic: ({ children }: MockProps) => createElement("div", null, children),
  Text: ({ children }: MockProps) => createElement("span", null, children),
  usePullRefresh: () => ({}),
}));
vi.mock("@/ui/StageTag", () => ({ StageTag: () => null }));
vi.mock("./Appearance", () => ({ Appearance: () => null, RoomsList: () => null, SessionsLook: () => null }));
vi.mock("./BuiltinAiSection", () => ({ BuiltinAiSection: () => null }));
vi.mock("./BusySendMode", () => ({ BusySendModeSection: () => null }));
vi.mock("./ContextIndicator", () => ({ ContextIndicatorSection: () => null }));
vi.mock("./Devices", () => ({ Devices: () => null, PairAnother: () => null }));
vi.mock("./EmberHero", () => ({ EmberHero: () => null }));
vi.mock("./entries", () => ({ calledIn: () => "Ember", groupStatus: () => "" }));
vi.mock("./Environments", () => ({ Environments: () => null }));
vi.mock("./ExtensionsSection", () => ({ ExtensionsSection: () => null }));
vi.mock("./FallbackServer", () => ({ FallbackServer: () => null }));
vi.mock("./PushRow", () => ({ PushRow: () => null }));
vi.mock("./Switches", () => ({ Switches: () => null }));
vi.mock("./updates", () => ({
  productStage: null,
  storeLink: () => ({ title: "Updates", url: "https://example.test", fallback: "https://example.test" }),
  versionLine: () => "0.1.0 (1)",
}));
vi.mock("./useSettingsNow", () => ({ useSettingsNow: () => ({ facts: undefined, lessons: 0 }) }));

const { formatPerfDiagnosticLines, SettingsGroupScreen } = await import("./SettingsGroupScreen");

describe("formatPerfDiagnosticLines", () => {
  it("returns an empty list for an empty snapshot", () => {
    const buffer = createClientPerfBuffer({ capacity: 16 });
    expect(formatPerfDiagnosticLines(buffer.snapshot())).toEqual([]);
  });

  it("formats span summaries sorted by kind with rounded p50, p95, max, and count", () => {
    const buffer = createClientPerfBuffer({ capacity: 16 });
    buffer.recordSpan("room_switch", 18.4);
    buffer.recordSpan("cold_boot", 12.2);
    buffer.recordSpan("cold_boot", 28.6);
    buffer.recordSpan("cold_boot", 41.1);
    buffer.recordSpan("fts_search", 7.8);

    expect(formatPerfDiagnosticLines(buffer.snapshot())).toEqual([
      {
        key: "span:cold_boot",
        kind: "span",
        title: "cold_boot",
        subtitle: "p50 29ms · p95 41ms · max 41ms · n=3",
      },
      {
        key: "span:fts_search",
        kind: "span",
        title: "fts_search",
        subtitle: "p50 8ms · p95 8ms · max 8ms · n=1",
      },
      {
        key: "span:room_switch",
        kind: "span",
        title: "room_switch",
        subtitle: "p50 18ms · p95 18ms · max 18ms · n=1",
      },
    ]);
  });

  it("formats non-zero counters sorted by name after spans", () => {
    const buffer = createClientPerfBuffer({ capacity: 16 });
    buffer.recordSpan("cold_boot", 15);
    buffer.incrementCounter("sse_reconnect", 2);
    buffer.incrementCounter("plugin_error", 1);
    buffer.incrementCounter("ignored_zero", 0);

    expect(formatPerfDiagnosticLines(buffer.snapshot())).toEqual([
      {
        key: "span:cold_boot",
        kind: "span",
        title: "cold_boot",
        subtitle: "p50 15ms · p95 15ms · max 15ms · n=1",
      },
      {
        key: "counter:plugin_error",
        kind: "counter",
        title: "plugin_error: 1",
        subtitle: "Counter",
      },
      {
        key: "counter:sse_reconnect",
        kind: "counter",
        title: "sse_reconnect: 2",
        subtitle: "Counter",
      },
    ]);
  });

  it("returns counter rows when no spans have been recorded yet", () => {
    const buffer = createClientPerfBuffer({ capacity: 16 });
    buffer.incrementCounter("sse_reconnect", 3);

    expect(formatPerfDiagnosticLines(buffer.snapshot())).toEqual([
      {
        key: "counter:sse_reconnect",
        kind: "counter",
        title: "sse_reconnect: 3",
        subtitle: "Counter",
      },
    ]);
  });
});

describe("SettingsGroupScreen client performance diagnostics", () => {
  beforeEach(() => mobilePerf.clear());
  afterEach(() => mobilePerf.clear());

  function renderAdvanced(): string {
    const props = { route: { key: "SettingsGroup", name: "SettingsGroup", params: { group: "advanced" } } };
    return renderToStaticMarkup(createElement(SettingsGroupScreen, props as unknown as Parameters<typeof SettingsGroupScreen>[0]));
  }

  it("shows a calm empty state and refresh action when no metrics are recorded", () => {
    const html = renderAdvanced();
    expect(html).toContain('data-section="Client performance"');
    expect(html).toContain("No spans recorded yet");
    expect(html).toContain("Refresh metrics");
    expect(html).not.toContain("Clear metrics");
    expect(html).toContain("Passive on-device timing spans and counters.");
  });

  it("renders recorded spans, counters, refresh, and destructive clear action", () => {
    mobilePerf.recordSpan("cold_boot", 12);
    mobilePerf.recordSpan("cold_boot", 28);
    mobilePerf.recordSpan("cold_boot", 41);
    mobilePerf.incrementCounter("sse_reconnect", 2);

    const html = renderAdvanced();
    expect(html).toContain('data-section="Client performance"');
    expect(html).toContain("cold_boot");
    expect(html).toContain("p50 28ms · p95 41ms · max 41ms · n=3");
    expect(html).toContain("sse_reconnect: 2");
    expect(html).toContain("3 spans recorded · buffer 3/256");
    expect(html).toContain("Refresh metrics");
    expect(html).toContain('data-row="Clear metrics" data-destructive="true"');
  });
});

describe("SettingsGroupScreen memory plugin gating", () => {
  afterEach(() => {
    pluginMocks.memoryEnabled = true;
  });

  function renderGroup(group: "ember" | "privacy"): string {
    const props = { route: { key: `SettingsGroup-${group}`, name: "SettingsGroup", params: { group } } };
    return renderToStaticMarkup(createElement(SettingsGroupScreen, props as unknown as Parameters<typeof SettingsGroupScreen>[0]));
  }

  it("hides About you rows in Assistant and Privacy groups when the memory plugin is disabled", () => {
    pluginMocks.memoryEnabled = true;
    expect(renderGroup("ember")).toContain('data-row="About you"');
    expect(renderGroup("privacy")).toContain('data-row="What your assistant knows about you"');

    pluginMocks.memoryEnabled = false;
    const emberDisabled = renderGroup("ember");
    expect(emberDisabled).not.toContain('data-row="About you"');
    expect(emberDisabled).not.toContain('data-section="What Ember knows"');

    const privacyDisabled = renderGroup("privacy");
    expect(privacyDisabled).not.toContain('data-row="What your assistant knows about you"');
    expect(privacyDisabled).toContain("Gmail and Slack are read from their own servers.");
  });
});
