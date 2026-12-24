import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { AgentInfoResponse } from "@/api";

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

vi.mock("@tanstack/react-query", () => ({
  useQueryClient: () => ({ invalidateQueries: vi.fn() }),
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#FFFFFF",
      surface: "#FFFFFF",
      surfaceL1: "#FBF8F2",
      surfaceL2: "#F4EFE6",
      surfaceL3: "#EAE4DA",
      borderLight: "#E6E0D6",
      borderDefault: "#D8D1C6",
      text: "#1C1917",
      textSecondary: "#5F5952",
      textTertiary: "#7A736A",
      accent: "#1C1917",
      statusSuccess: "#1F7A4D",
      statusInfo: "#2F7FCB",
      statusWarning: "#B86A0A",
      statusWarningBg: "#FFF6E4",
      statusWarningText: "#8A5200",
      statusError: "#C4382A",
      statusErrorBg: "#FFF1EE",
      statusErrorText: "#8F2F24",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { md: 12, lg: 16, pill: 999 },
    warm: { glassEdge: "#E6E0D6", sun: "#FFB84D", sunInk: "#1B1712" },
  }),
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/openChat", () => ({ openChat: vi.fn() }));
vi.mock("@/state/query", () => ({
  queryKeys: { agentInfo: (id: string) => ["agents", id, "info"], groupInfo: (r: number) => ["rooms", r, "info"] },
}));
vi.mock("@/services", () => ({
  api: { scopes: { updateMember: vi.fn() } },
  chatStore: { getState: () => ({ hold: vi.fn() }) },
}));

vi.mock("@/state/queries", () => ({
  useAgentInfo: () => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn() }),
  useUpdateAgentInfo: () => ({ mutate: vi.fn(), isPending: false }),
  useAddAgentToGroup: () => ({ mutate: vi.fn(), isPending: false }),
  useOpenAgentDm: () => ({ mutateAsync: vi.fn(), isPending: false }),
}));

vi.mock("@/ui", () => ({
  Button: ({ label }: { label: string }) => <button>{label}</button>,
  ErrorState: () => null,
  GlassCircle: ({ label }: { label: string }) => <button>{label}</button>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: () => null,
  ProgressBar: () => <div data-testid="progress-bar" />,
  Segmented: ({ options }: { options: readonly { label: string }[] }) => (
    <div>
      {options.map((o) => (
        <span key={o.label}>{o.label}</span>
      ))}
    </div>
  ),
  Sheet: ({ children, title }: { children?: ReactNode; title?: string }) => <section aria-label={title}>{children}</section>,
  TeammateAvatar: ({ name }: { name: string }) => <b data-avatar={name} />,
  Text: box("span"),
  TextField: ({ placeholder }: { placeholder?: string }) => <input placeholder={placeholder} />,
  WarmGlow: () => null,
  castRoleFor: () => "coder",
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));

const { AgentInfoContent } = await import("./AgentInfoScreen");

const THEO_INFO: AgentInfoResponse = {
  id: "theo",
  name: "Theo",
  role: "Architect",
  instructions: "Design clean contracts.",
  active: true,
  availabilityStatus: "busy",
  homeSpaceId: 2,
  homeSpaceName: "Product",
  dmRoomId: 9,
  principal: "owner",
  principalKind: "internal_specialist",
  notifications: "important",
  counts: { threads: 12, media: 48, memory: 142, starred: 4 },
  appsTools: { count: 5, items: [{ kind: "mcp", name: "GitHub", connected: true }] },
  approvalsLimits: {
    summary: "Ask outward",
    pendingApprovals: 1,
    escalationPolicy: "one_hop",
    maxConcurrentThreads: 4,
    workerShell: false,
    exemptionsCount: 0,
  },
  modelCompute: { label: "Auto · Fast" },
  monthlyLimit: { brake: "ok", limitCents: 2500, spentCents: 750, reservedCents: 0, periodMonth: "2026-12", utilizationPct: 30 },
  groupsInCommon: [
    {
      room: 12,
      name: "Product Launch",
      spaceId: 2,
      spaceName: "Product",
      isGuest: false,
      isLead: false,
      joinedAt: "2026-12-01T00:00:00Z",
      memberCount: 5,
      mode: "listen",
      sharePastMessages: true,
    },
  ],
  availableGroups: [
    {
      room: 15,
      name: "Ops Sync",
      spaceId: 3,
      spaceName: "Operations",
      memberCount: 3,
      defaultSharePastMessages: false,
      wouldJoinAsGuest: true,
    },
  ],
};

describe("Mobile W13.6-W13.7 Agent Info UI", () => {
  it("renders Message/Voice/Search quick actions, counts, controls, and Groups in Common", () => {
    const html = renderToStaticMarkup(
      <AgentInfoContent
        info={THEO_INFO}
        onMessage={vi.fn()}
        onVoice={vi.fn()}
        onSearch={vi.fn()}
        onUpdate={vi.fn()}
        onOpenApprovals={vi.fn()}
        onOpenGroup={vi.fn()}
        onChangeGroupMode={vi.fn()}
        onAddToGroup={vi.fn()}
      />,
    );
    expect(html).toContain("Theo");
    expect(html).toContain("Busy");
    expect(html).toContain("Message");
    expect(html).toContain("Voice");
    expect(html).toContain("Search");
    expect(html).toContain("142 notes");
    expect(html).toContain("Apps &amp; tools");
    expect(html).toContain("Approvals &amp; limits");
    expect(html).toContain("Ask outward");
    expect(html).toContain("Notifications");
    expect(html).toContain("Important");
    expect(html).toContain("Auto · Fast");
    expect(html).toContain("$7.50 / $25 mo");
    expect(html).toContain("1 group in common");
    expect(html).toContain("Product Launch");
    expect(html).toContain("Ops Sync");
    expect(html).toContain("Guest — isolated to this group");
  });
});
