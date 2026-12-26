import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentBrainView, ConnectionView, ProviderInstance, SpaceComputeView } from "@/api";
import { buildSpaceAccountView, type SpaceDescriptor } from "./modelPickerDial";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

let mockScheme: "light" | "dark" = "dark";
let mockViewportHeight = 852;

type Props = {
  children?: ReactNode;
  testID?: string;
  accessibilityLabel?: string;
  accessibilityState?: { checked?: boolean; selected?: boolean };
} & Record<string, unknown>;

function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, accessibilityState }: Props) {
    const El = tag;
    return (
      <El
        data-testid={testID}
        aria-label={accessibilityLabel}
        aria-checked={accessibilityState?.checked}
        aria-selected={accessibilityState?.selected}
      >
        {children}
      </El>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
  PanResponder: { create: () => ({ panHandlers: {} }) },
  useWindowDimensions: () => ({ width: 393, height: mockViewportHeight, scale: 3, fontScale: 1 }),
  View: box("div"),
  ScrollView: box("div"),
  Pressable: box("div"),
  Modal: ({ visible, children }: { visible: boolean; children?: ReactNode }) => (visible ? <div data-modal="true">{children}</div> : null),
  Text: box("span"),
  Switch: ({ value, testID, accessibilityLabel }: { value: boolean; testID?: string; accessibilityLabel?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={accessibilityLabel} checked={value} readOnly />
  ),
  Alert: { alert: vi.fn() },
}));

vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Path: () => <path />,
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 44, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("expo-haptics", () => ({
  selectionAsync: vi.fn(() => Promise.resolve()),
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/features/chat/LivingHairBot", () => ({
  LivingHairBot: ({ name, still, size }: { name: string; still?: boolean; size: number }) => (
    <div data-testid="thinking-hero-bot" data-name={name} data-still={String(Boolean(still))} data-size={String(size)} />
  ),
}));
vi.mock("@/theme", () => ({
  useTheme: () => ({ scheme: mockScheme }),
}));
vi.mock("@/ui", () => ({
  ErrorState: () => null,
  GlassCircle: ({ label }: { label: string }) => <button>{label}</button>,
  Loading: () => null,
  Text: box("span"),
  castRoleFor: () => "lead",
}));
vi.mock("./TeammateSecondarySheets", () => ({
  MonthlyLimitSheet: () => null,
}));
vi.mock("@/state/queries", () => ({
  useAgent: () => ({ data: undefined }),
  useAgentInfo: () => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn() }),
  useAgentBrain: () => ({ isPending: false, data: undefined }),
  useProviders: () => ({ isPending: false, isError: false, data: { instances: [] }, refetch: vi.fn() }),
  useUpdateAgentBrain: () => ({ mutate: vi.fn(), isPending: false }),
  useUpdateAgentInfo: () => ({ mutate: vi.fn(), isPending: false }),
}));
vi.mock("@/state/spaces", () => ({
  useSpaces: () => ({ data: undefined }),
  useConnections: () => ({ data: undefined }),
  useSpaceComputes: () => [],
  useShareProviderToSpace: () => ({ mutate: vi.fn(), isPending: false }),
}));

const { AgentThinkingContent } = await import("./AgentThinkingScreen");
const { ProviderAccountSheetContent } = await import("./ProviderAccountSheet");

const NOW_MS = new Date(2026, 11, 26, 14, 0, 0).getTime();
const AT_340_PM = new Date(2026, 11, 26, 15, 40, 0).toISOString();
const AT_510_PM = new Date(2026, 11, 26, 17, 10, 0).toISOString();

function inst(overrides: Partial<ProviderInstance> & Pick<ProviderInstance, "id" | "label" | "driver">): ProviderInstance {
  return {
    device: "server",
    continuationFamily: overrides.driver === "claude" ? "claude" : `${overrides.driver}:${overrides.id}`,
    initials: "AC",
    enabled: true,
    health: { installed: true, auth: "authenticated" },
    source: "server",
    models: [],
    ...overrides,
  };
}

function spaceCompute(spaceId: number, grants: { device: string; instanceId: string }[]): SpaceComputeView {
  return { spaceId, grants, effectiveGrants: grants, explicitGrants: true, workerPolicies: {} };
}

function brain(preferredAccounts: AgentBrainView["preferredAccounts"] = []): AgentBrainView {
  return {
    agentId: "maya",
    options: {},
    lowEffortEvents: false,
    strictProvider: false,
    preferredAccounts,
    primary: {
      device: "server",
      instanceId: "acct_secret_991",
      driver: "claude",
      continuationFamily: "claude",
      model: "claude-sonnet-4-6",
      options: { effort: "high" },
    },
  };
}

const PERSONAL: SpaceDescriptor = { id: 1, name: "Personal" };
const WORK: SpaceDescriptor = { id: 2, name: "Work" };

const noop = () => undefined;

function renderScreen(
  accountView: ReturnType<typeof buildSpaceAccountView>,
  instances: readonly ProviderInstance[],
  options: { missingClaude?: boolean; provider?: "auto" | "gemini" | "claude" | "codex" } = {},
) {
  return renderToStaticMarkup(
    <AgentThinkingContent
      agentId="maya"
      agentName="Maya"
      provider={options.provider ?? "claude"}
      stop={2}
      goDeeperInThreads
      monthlyLimitLabel="$25"
      instances={instances}
      accountView={accountView}
      missingProviders={options.missingClaude ? { claude: true } : {}}
      onBack={noop}
      onChangeStop={noop}
      onSelectProvider={noop}
      onToggleGoDeeper={noop}
      onOpenAccountSheet={noop}
      onOpenMonthlyLimit={noop}
      onUseAutoForNow={noop}
      onSignIn={noop}
    />,
  );
}

describe("AgentThinkingContent & ProviderAccountSheetContent (all 9 cases, themes & iPhone sizes)", () => {
  beforeEach(() => {
    mockScheme = "dark";
    mockViewportHeight = 852;
  });

  it("renders case 1 (one account) hiding the account row completely", () => {
    const list = [inst({ id: "acct_secret_1", label: "Personal (maya@example.com)", driver: "claude" })];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: list,
      spaceComputes: new Map([[1, spaceCompute(1, [{ device: "server", instanceId: "acct_secret_1" }])]]),
      nowMs: NOW_MS,
    });
    const html = renderScreen(view, list);
    expect(html).toContain("How Maya thinks");
    expect(html).toContain("Thinks it through");
    expect(html).toContain("Claude Sonnet, high thinking");
    expect(html).not.toContain("thinking-account-row");
    expect(html).not.toContain("acct_secret_1");
    expect(html).not.toContain("maya@example.com");
  });

  it("renders cases 2 & 3 (two accounts + sheet) with Automatic first, friendly names, and plain room left", () => {
    const list = [
      inst({ id: "acct_secret_1", label: "Personal (owner@example.com)", driver: "claude" }),
      inst({ id: "acct_secret_2", label: "Family", driver: "claude" }),
    ];
    const view = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: list,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "acct_secret_1" },
            { device: "server", instanceId: "acct_secret_2" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    const screen = renderScreen(view, list);
    expect(screen).toContain("Claude account");
    expect(screen).toContain("Automatic");

    const sheet = renderToStaticMarkup(
      <ProviderAccountSheetContent
        mode="accounts"
        agentName="Maya"
        accountView={view}
        isDark
        onPickAccount={noop}
        onSignInAccount={noop}
        onAddNewAccount={noop}
        onShareAccount={noop}
      />,
    );
    expect(sheet.indexOf('data-testid="account-option-1-auto"')).toBeLessThan(sheet.indexOf('data-testid="account-option-1-0"'));
    expect(sheet.indexOf(">Automatic<")).toBeLessThan(sheet.indexOf(">Personal<"));
    expect(sheet).toContain("On Personal now");
    expect(sheet).toContain("Plenty left");
    expect(sheet).not.toContain("acct_secret_1");
    expect(sheet).not.toContain("owner@example.com");
  });

  it("renders cases 4, 5, 6, 7, 8, and 9 accurately in Morning Light and Evening Dark", () => {
    // Case 4: one ran out on Automatic
    const movedList = [
      inst({ id: "p1", label: "Personal", driver: "claude", limitedUntil: AT_340_PM }),
      inst({ id: "f1", label: "Family", driver: "claude" }),
    ];
    const movedView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: movedList,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "p1" },
            { device: "server", instanceId: "f1" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(renderScreen(movedView, movedList)).toContain("On Family now");

    // Case 5: picked one is out
    const pinnedView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain([{ spaceId: 1, driver: "claude", device: "server", instanceId: "p1" }]),
      instances: movedList,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "p1" },
            { device: "server", instanceId: "f1" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    const pinnedHtml = renderScreen(pinnedView, movedList);
    expect(pinnedHtml).toContain("Personal");
    expect(pinnedHtml).toContain("On Family until 3:40 PM");

    // Case 6: all out (Morning Light on small iPhone SE height)
    mockScheme = "light";
    mockViewportHeight = 667;
    const allOutList = [
      inst({ id: "p1", label: "Personal", driver: "claude", limitedUntil: AT_340_PM }),
      inst({ id: "f1", label: "Family", driver: "claude", limitedUntil: AT_510_PM }),
    ];
    const allOutView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: allOutList,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "p1" },
            { device: "server", instanceId: "f1" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    const allOutHtml = renderScreen(allOutView, allOutList);
    expect(allOutHtml).toContain("Claude is out until 3:40 PM");
    expect(allOutHtml).toContain("Use Auto for now");
    expect(allOutHtml).toContain('data-size="92"');
    expect(allOutHtml).toContain('data-still="true"');

    // Case 7a: one signed out sheet
    const oneOffList = [
      inst({ id: "p1", label: "Personal", driver: "claude" }),
      inst({ id: "f1", label: "Family", driver: "claude", health: { installed: true, auth: "unauthenticated" } }),
    ];
    const oneOffView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: oneOffList,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "p1" },
            { device: "server", instanceId: "f1" },
          ]),
        ],
      ]),
      nowMs: NOW_MS,
    });
    expect(renderScreen(oneOffView, oneOffList)).toContain("Family is signed out");
    const oneOffSheet = renderToStaticMarkup(
      <ProviderAccountSheetContent
        mode="accounts"
        agentName="Maya"
        accountView={oneOffView}
        isDark={false}
        onPickAccount={noop}
        onSignInAccount={noop}
        onAddNewAccount={noop}
        onShareAccount={noop}
      />,
    );
    expect(oneOffSheet).toContain("Sign in");
    expect(oneOffSheet).toContain("Signed out");

    // Case 7b: all signed out (large iPhone height)
    mockScheme = "dark";
    mockViewportHeight = 932;
    const signedOutList = [inst({ id: "p1", label: "Personal", driver: "claude", health: { installed: true, auth: "unauthenticated" } })];
    const signedOutView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL],
      brain: brain(),
      instances: signedOutList,
      spaceComputes: new Map([[1, spaceCompute(1, [{ device: "server", instanceId: "p1" }])]]),
      nowMs: NOW_MS,
    });
    const signedOutHtml = renderScreen(signedOutView, signedOutList);
    expect(signedOutHtml).toContain("Claude is signed out");
    expect(signedOutHtml).toContain("Sign in");
    expect(signedOutHtml).toContain('data-size="128"');

    // Case 8: none in this Space
    const otherList = [inst({ id: "p1", label: "Personal", driver: "claude" })];
    const connections: ConnectionView[] = [
      {
        id: "provider:server:p1",
        kind: "provider",
        connector: "claude",
        label: "Personal",
        spaces: [1],
        state: "connected",
        auth: "connected",
        groups: [],
        actionsThisWeek: 0,
      },
    ];
    const noneView = buildSpaceAccountView({
      provider: "claude",
      spaces: [WORK],
      brain: brain(),
      instances: otherList,
      spaceComputes: new Map([[2, spaceCompute(2, [])]]),
      connections,
      nowMs: NOW_MS,
    });
    expect(renderScreen(noneView, otherList, { missingClaude: true, provider: "gemini" })).toContain('aria-label="Add Claude"');
    const addSheet = renderToStaticMarkup(
      <ProviderAccountSheetContent
        mode="add"
        agentName="Maya"
        accountView={noneView}
        isDark={false}
        onPickAccount={noop}
        onSignInAccount={noop}
        onAddNewAccount={noop}
        onShareAccount={noop}
      />,
    );
    expect(addSheet).toContain("Add Claude to Work");
    expect(addSheet).toContain("Sign in to an account");
    expect(addSheet).toContain("Share Personal");

    // Case 9: several Spaces grouped cleanly
    const multiList = [
      inst({ id: "p1", label: "Personal", driver: "claude" }),
      inst({ id: "f1", label: "Family", driver: "claude" }),
      inst({ id: "w1", label: "Work", driver: "claude" }),
    ];
    const multiView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL, WORK],
      brain: brain(),
      instances: multiList,
      spaceComputes: new Map([
        [
          1,
          spaceCompute(1, [
            { device: "server", instanceId: "p1" },
            { device: "server", instanceId: "f1" },
          ]),
        ],
        [2, spaceCompute(2, [{ device: "server", instanceId: "w1" }])],
      ]),
      nowMs: NOW_MS,
    });
    const multiScreen = renderScreen(multiView, multiList);
    expect(multiScreen).toContain("Claude accounts");
    expect(multiScreen).toContain("By Space");
    const multiSheet = renderToStaticMarkup(
      <ProviderAccountSheetContent
        mode="accounts"
        agentName="Maya"
        accountView={multiView}
        isDark
        onPickAccount={noop}
        onSignInAccount={noop}
        onAddNewAccount={noop}
        onShareAccount={noop}
      />,
    );
    expect(multiSheet).toContain("Each Space only uses its own.");
    expect(multiSheet).toContain("Personal Space");
    expect(multiSheet).toContain("Work Space");

    // Multi-Space where home Space (Personal) lacks Claude while Work has one: Add sheet offers Share Work.
    const workOnlyList = [inst({ id: "w1", label: "Work", driver: "claude" })];
    const shareView = buildSpaceAccountView({
      provider: "claude",
      spaces: [PERSONAL, WORK],
      brain: brain(),
      instances: workOnlyList,
      spaceComputes: new Map([
        [1, spaceCompute(1, [])],
        [2, spaceCompute(2, [{ device: "server", instanceId: "w1" }])],
      ]),
      nowMs: NOW_MS,
    });
    expect(shareView.needsAccount).toBe(true);
    const shareSheet = renderToStaticMarkup(
      <ProviderAccountSheetContent
        mode="add"
        agentName="Maya"
        accountView={shareView}
        isDark
        onPickAccount={noop}
        onSignInAccount={noop}
        onAddNewAccount={noop}
        onShareAccount={noop}
      />,
    );
    expect(shareSheet).toContain("Add Claude to Personal");
    expect(shareSheet).toContain("Sign in to an account");
    expect(shareSheet).toContain("Share Work");
  });
});
