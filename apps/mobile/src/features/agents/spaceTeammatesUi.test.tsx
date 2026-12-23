import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Agent, SpaceView } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel }: Props) {
    const El = tag;
    return (
      <El data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </El>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  ScrollView: box("div"),
  Pressable: box("div"),
  RefreshControl: () => null,
  Text: box("span"),
  Switch: ({ value, testID, accessibilityLabel }: { value: boolean; testID?: string; accessibilityLabel?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={accessibilityLabel} checked={value} readOnly />
  ),
  Alert: { alert: vi.fn() },
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 44, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: {
      background: "#0D0D0D",
      surface: "#141414",
      surfaceL1: "#141414",
      surfaceL2: "#191919",
      surfaceL3: "#212121",
      surfaceL4: "#292929",
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
      borderDefault: "#2A2A2A",
      borderLight: "#1F1F1F",
      controlFill: "#191919",
      controlEdge: "#353535",
      brand: "#F5F2EC",
      onBrand: "#0D0D0D",
      brandPressed: "#E2DDD5",
      accent: "#F5F2EC",
      statusErrorText: "#FAAFA3",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { pill: 999, md: 12, lg: 20 },
    warm: {
      glassEdge: "#2A2A2A",
      okDot: "#7FD3A3",
      sun: "#FFB84D",
      sunInk: "#1B1712",
      sunPressed: "#FFA92B",
      waitingInk: "#F4C87B",
    },
  }),
}));

vi.mock("@/state/queries", () => ({
  useAgents: () => ({ data: [], isPending: false, isError: false, refetch: vi.fn() }),
  useOpenSecondState: () => ({ data: undefined, refetch: vi.fn() }),
  useCreateAgent: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useDeleteAgent: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useAgent: () => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn() }),
  useApprovers: () => ({ data: [], refetch: vi.fn() }),
  useTrustedRequesters: () => ({ data: { requesters: [] }, refetch: vi.fn() }),
  useUpdateAgent: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useUpdateAgentSupervision: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useAgentSupervisionAction: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useReplaceAgentPolicies: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useReplaceTrustedRequesters: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useOpenAgentDm: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
  useCreateApprover: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useUpdateApprover: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useDeleteApprover: () => ({ mutate: vi.fn(), isPending: false, error: null }),
}));

vi.mock("@/state/spaces", () => ({
  useSpaces: () => ({ data: { spaces: [] }, refetch: vi.fn() }),
}));

vi.mock("@/features/settings/FloatingPage", () => ({
  useFloatingChrome: vi.fn(),
  FloatingPage: ({ children, overlay, testID }: { children?: ReactNode; overlay?: ReactNode; testID?: string }) => (
    <div data-testid={testID}>
      {children}
      {overlay}
    </div>
  ),
}));

vi.mock("@/ui", () => ({
  Button: ({ label, testID }: { label: string; testID?: string }) => <button data-testid={testID}>{label}</button>,
  Chip: ({ label }: { label: string }) => <span>{label}</span>,
  EditorialHeading: ({ lead, serif, testID }: { lead: string; serif: string; testID?: string }) => (
    <h1 data-testid={testID}>
      {lead} <em>{serif}</em>
    </h1>
  ),
  EmptyState: ({ title, message }: { title: string; message: string }) => (
    <div>
      <b>{title}</b>
      <p>{message}</p>
    </div>
  ),
  ErrorState: () => null,
  GlassCircle: ({ label, testID }: { label: string; testID?: string }) => <button data-testid={testID}>{label}</button>,
  GlassPill: box("div"),
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  ListRow: ({ title, subtitle }: { title: string; subtitle?: string }) => (
    <div>
      <b>{title}</b>
      <span>{subtitle}</span>
    </div>
  ),
  Loading: () => null,
  PickChip: ({ label }: { label: string }) => <span>{label}</span>,
  Screen: box("div"),
  Section: box("div"),
  Sheet: box("div"),
  TeammateAvatar: ({ name, role }: { name: string; role: string }) => <b data-avatar={role}>{name}</b>,
  Text: box("span"),
  TextField: ({ placeholder, accessibilityLabel }: { placeholder?: string; accessibilityLabel?: string }) => (
    <input placeholder={placeholder} aria-label={accessibilityLabel} />
  ),
  TitleCapsule: ({ title }: { title: string }) => <span>{title}</span>,
  Toggle: () => <input type="checkbox" readOnly />,
  WarmGlow: () => <div data-testid="warm-glow" />,
  castRoleFor: ({ id }: { id: string }) => (id === "main" ? "lead" : id === "coder" ? "coder" : "scout"),
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));

vi.mock("expo-haptics", () => ({ selectionAsync: async () => undefined }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/ui/SettingsCard", () => ({
  SettingsCard: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  SettingsRow: ({ title, subtitle, icon, testID }: { title: string; subtitle?: string; icon?: string; testID?: string }) => (
    <div data-testid={testID} data-icon={icon}>
      <b>{title}</b>
      {subtitle ? <span>{subtitle}</span> : null}
    </div>
  ),
  SettingsSwitch: ({ value, testID, label }: { value: boolean; testID?: string; label: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={label} checked={value} readOnly />
  ),
}));
vi.mock("./AgentModelsSection", () => ({
  AgentModelsSection: () => null,
}));

const { FloatingNewTeammateBar, SpaceTeammatesContent } = await import("./SpaceTeammatesView");
const { TeammateProfileContent } = await import("./AgentDetailScreen");
const { NewTeammateSheetContent } = await import("./NewTeammateSheet");

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-01-01T00:00:00Z" },
  { id: 2, name: "Northwind", kind: "shared", personal: false, createdAt: "2026-01-01T00:00:00Z" },
];

const SCOUT: Agent = {
  id: "scout",
  name: "Scout",
  principal: "owner",
  room: 11,
  homeSpace: 1,
  enabled: true,
  pendingApprovals: 0,
  persona: "Compares prices, flights, and research options for you.",
  budgetLimitCents: 2500,
};

const EMBER: Agent = {
  id: "main",
  name: "Ember",
  principal: "owner",
  room: 1,
  homeSpace: 1,
  enabled: true,
  pendingApprovals: 0,
};

const CODER: Agent = {
  id: "coder",
  name: "Coder",
  principal: "owner",
  room: 12,
  homeSpace: 2,
  enabled: true,
  pendingApprovals: 1,
};

const GUARD: Agent = {
  id: "guard",
  name: "Guard",
  principal: "owner",
  room: 13,
  homeSpace: 2,
  enabled: false,
  pendingApprovals: 0,
};

describe("Mobile W11 Space-native Teammate UI", () => {
  it("renders W11.1 editorial header, Space counts, inline badges, waiting line, and floating bottom bar", () => {
    const html = renderToStaticMarkup(
      <>
        <SpaceTeammatesContent
          spaces={SPACES}
          selectedSpaceId={null}
          chief={{ id: "main", name: "Ember", room: 1 }}
          groups={[
            { spaceId: 1, spaceName: "Personal", personal: true, teammates: [EMBER, SCOUT] },
            { spaceId: 2, spaceName: "Northwind", personal: false, teammates: [CODER, GUARD] },
          ]}
          onSelectSpace={vi.fn()}
          onOpenTeammate={vi.fn()}
          onOpenChat={vi.fn()}
        />
        <FloatingNewTeammateBar chief={{ id: "main", name: "Ember", room: 1 }} spaceName="Personal" onPress={vi.fn()} />
      </>,
    );

    expect(html).toContain("Your <em>teammates</em>");
    expect(html).toContain("Grouped by Space. Ask Ember to tune anyone.");
    expect(html).toContain("Personal");
    expect(html).toContain("Northwind");
    expect(html).toContain("Main assistant");
    expect(html).toContain("Paused");
    expect(html).toContain("1 waiting for your OK");
    expect(html).toContain("New teammate");
    expect(html).toContain("Tell Ember who you need");
    expect(html).not.toContain("space-pill-all");
    expect(html).not.toContain("TEAM HIERARCHY");
    expect(html).not.toContain("Reports to Owner");
    expect(html).not.toContain("Budget brake");
  });

  it("renders W11.2 calm profile sheet with side-by-side actions, whisper caption, icon summary, and zero clutter", () => {
    const html = renderToStaticMarkup(
      <TeammateProfileContent
        agent={SCOUT}
        spaceName="Personal"
        isPersonalSpace
        chief={{ id: "main", name: "Ember", room: 1 }}
        policies={[]}
        onToggleEnabled={vi.fn()}
        onMessage={vi.fn()}
        onAskChiefAdjust={vi.fn()}
        onOpenApprovals={vi.fn()}
        onOpenLimit={vi.fn()}
        onOpenAdvanced={vi.fn()}
      />,
    );

    expect(html).toContain("Scout");
    expect(html).toContain("Personal");
    expect(html).toContain("Active");
    expect(html).toContain("Message");
    expect(html).toContain("Ask Ember to adjust");
    expect(html).toContain("Tell Ember what to change — no forms or prompts.");
    expect(html).toContain("Approvals");
    expect(html).toContain("shield-checkmark-outline");
    expect(html).toContain("Asks before posting, messaging, or spending");
    expect(html).toContain("Monthly limit");
    expect(html).toContain("card-outline");
    expect(html).toContain("$25/mo · Pause if reached");
    expect(html).toContain("Manual &amp; advanced settings");

    expect(html).not.toContain("System prompt");
    expect(html).not.toContain("Trusted senders");
    expect(html).not.toContain("Account security");
    expect(html).not.toContain("Internal ID");
  });

  it("leads + New teammate with asking the Chief of Staff and quiet manual/import links", () => {
    const html = renderToStaticMarkup(
      <NewTeammateSheetContent
        chief={{ id: "main", name: "Ember", room: 1 }}
        spaces={SPACES}
        defaultSpaceId={2}
        mode="ask"
        onModeChange={vi.fn()}
        name=""
        onNameChange={vi.fn()}
        spaceId={2}
        onSpaceIdChange={vi.fn()}
        summary=""
        onSummaryChange={vi.fn()}
        onAskChief={vi.fn()}
        onCreateManual={vi.fn()}
        onImport={vi.fn()}
      />,
    );

    expect(html).toContain("Tell Ember who you need");
    expect(html).toContain("Northwind");
    expect(html).toContain("Ask Ember");
    expect(html).toContain("Or set up manually");
    expect(html).toContain("Import");
  });
});
