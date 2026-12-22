import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Agent, AgentRow } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
const pressMap = new Map<string, () => void>();

function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, accessibilityState, onPress }: Props & { onPress?: () => void }) {
    if (testID && onPress) pressMap.set(testID, onPress);
    const state = accessibilityState as { expanded?: boolean; selected?: boolean; checked?: boolean } | undefined;
    const El = tag;
    return (
      <El
        data-testid={testID}
        aria-label={accessibilityLabel}
        aria-expanded={state?.expanded}
        aria-selected={state?.selected}
        aria-checked={state?.checked}
      >
        {children}
      </El>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  Pressable: box("div"),
  Text: box("span"),
  Switch: ({ value, testID, accessibilityLabel }: { value: boolean; testID?: string; accessibilityLabel?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={accessibilityLabel} checked={value} readOnly />
  ),
}));

const colors = {
  background: "#0D0D0D",
  surface: "#141414",
  surfaceL2: "#191919",
  surfaceL3: "#212121",
  controlFill: "#191919",
  controlEdge: "#353535",
  borderDefault: "#2A2A2A",
  text: "#F5F2EC",
  textSecondary: "#B0ACA6",
  textTertiary: "#94908A",
  danger: "#D9534F",
  warning: "#E0941E",
  done: "#3BA56E",
};
const warm = { glassEdge: "rgba(255,255,255,0.10)", okDot: "#3BA56E" };

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors,
    warm,
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { md: 12, lg: 16, pill: 999 },
    type: { body: {}, footnote: {}, caption: {}, headline: {} },
  }),
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/openChat", () => ({ openChat: vi.fn() }));
vi.mock("./AgentModelsSection", () => ({ AgentModelsSection: () => null }));
vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: { agents: [] }, refetch: vi.fn() }),
  useAgent: () => ({ isPending: true }),
  useApprovers: () => ({ isPending: true }),
  useTrustedRequesters: () => ({ isPending: true }),
  useUpdateAgent: () => ({ mutate: vi.fn(), isPending: false }),
  useUpdateAgentSupervision: () => ({ mutate: vi.fn(), isPending: false }),
  useAgentSupervisionAction: () => ({ mutate: vi.fn(), isPending: false }),
  useReplaceAgentPolicies: () => ({ mutate: vi.fn(), isPending: false }),
  useReplaceTrustedRequesters: () => ({ mutate: vi.fn(), isPending: false }),
  useAgentBrain: () => ({ data: null, isPending: false }),
  usePicker: () => ({ data: { instances: [] } }),
  useUpdateAgentBrain: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/ui/Icon", () => ({ Icon: ({ name }: { name: string }) => <i data-icon={name} /> }));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label, onPress, accessibilityLabel }: { label: string; onPress: () => void; accessibilityLabel?: string }) => {
    pressMap.set(accessibilityLabel ?? label, onPress);
    return (
      <button type="button" aria-label={accessibilityLabel ?? label}>
        {label}
      </button>
    );
  },
  Chip: ({ label }: { label: string }) => <span data-chip={label}>{label}</span>,
  EmptyState: ({ title, message, action }: { title: string; message: string; action?: ReactNode }) => (
    <section>
      <h2>{title}</h2>
      <p>{message}</p>
      {action}
    </section>
  ),
  ErrorState: () => null,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  ListRow: ({ title, subtitle, trailing }: { title: string; subtitle?: string; trailing?: ReactNode }) => (
    <div>
      <span>{title}</span>
      <span>{subtitle}</span>
      {trailing}
    </div>
  ),
  Loading: () => null,
  PickChip: ({ label, selected }: { label: string; selected?: boolean }) => (
    <span data-pick={label} data-selected={selected ? "true" : "false"}>
      {label}
    </span>
  ),
  Screen: ({ children }: Props) => <div>{children}</div>,
  Section: ({ title, subtitle, children }: { title?: string; subtitle?: string; children: ReactNode }) => (
    <section>
      <h2>{title}</h2>
      {subtitle ? <p>{subtitle}</p> : null}
      {children}
    </section>
  ),
  TeammateAvatar: ({ name }: { name: string }) => <b aria-label={name} />,
  Text: box("span"),
  TextField: ({ testID, value, placeholder }: { testID?: string; value?: string; placeholder?: string }) => (
    <textarea data-testid={testID} defaultValue={value} placeholder={placeholder} />
  ),
  castRoleFor: () => "scout",
  usePullRefresh: () => ({}),
}));

const { TeamListContent } = await import("./TeamDrawerScreen");
const { AgentDetailContent } = await import("./AgentDetailScreen");

const MAIN_AGENT: AgentRow = {
  id: "main",
  name: "Main",
  principal: "owner",
  room: 1,
  enabled: true,
  pendingApprovals: 0,
};

const HELPER_AGENT: Agent = {
  id: "helper-slug",
  name: "Helper",
  principal: "Ops",
  room: 2,
  enabled: true,
  pendingApprovals: 1,
  reportsTo: "main",
  persona: "Checks drafts before sending.",
  budgetLimitCents: 2500,
  budgetSpentCents: 500,
  escalationPolicy: "direct_owner",
};

describe("Mobile friendly Team & unified Teammate UI", () => {
  it("renders calm Your team list with no corporate jargon and single Chat + unified card tap", () => {
    pressMap.clear();
    const onOpenChat = vi.fn();
    const onOpenDetail = vi.fn();
    const onAddTeammate = vi.fn();

    const html = renderToStaticMarkup(
      <TeamListContent
        agents={[MAIN_AGENT, HELPER_AGENT]}
        onOpenChat={onOpenChat}
        onOpenDetail={onOpenDetail}
        onAddTeammate={onAddTeammate}
      />,
    );

    expect(html).toContain("Your team");
    expect(html).toContain("Teammates who work for you. Direct teammates appear on Home.");
    expect(html).toContain("Works directly with you");
    expect(html).toContain("Works under Main");
    expect(html).toContain("Active");
    expect(html).toContain("Needs your OK");
    expect(html).toContain("Chat");
    expect(html).toContain("Add teammate");
    expect(html).not.toContain("TEAM HIERARCHY");
    expect(html).not.toContain("Chief");
    expect(html).not.toContain("Lead");
    expect(html).not.toContain("Reports to Owner");
    expect(html).not.toContain(">Manage<");
    expect(html).not.toContain(">Details<");

    pressMap.get("team-card-open-helper-slug")?.();
    expect(onOpenDetail).toHaveBeenCalledWith(HELPER_AGENT);
    pressMap.get("Chat with Helper")?.();
    expect(onOpenChat).toHaveBeenCalledWith(2);
    pressMap.get("Add teammate")?.();
    expect(onAddTeammate).toHaveBeenCalledTimes(1);
  });

  it("hides Save changes until dirty and hides internal id on the unified profile card", () => {
    const baseProps = {
      agent: HELPER_AGENT,
      allAgents: [MAIN_AGENT, HELPER_AGENT],
      policies: [],
      policiesDirty: false,
      allApprovers: [],
      scopedRequesters: [],
      onChangePersona: vi.fn(),
      onSavePersona: vi.fn(),
      onCancelPersona: vi.fn(),
      onToggleEnabled: vi.fn(),
      onOpenChat: vi.fn(),
      onPickWorksWith: vi.fn(),
      onSelectBudgetPreset: vi.fn(),
      onTogglePauseAndAsk: vi.fn(),
      onMoveToHome: vi.fn(),
      onResolveEscalation: vi.fn(),
      onSetPolicyMode: vi.fn(),
      onTogglePolicyApprover: vi.fn(),
      onSavePolicies: vi.fn(),
      onAddRequester: vi.fn(),
      onRemoveRequester: vi.fn(),
      aiSection: <div data-testid="mock-ai-disclosure">AI &amp; Speed (Advanced)</div>,
    };

    const cleanHtml = renderToStaticMarkup(<AgentDetailContent {...baseProps} personaDraft={null} />);
    expect(cleanHtml).toContain("What they do");
    expect(cleanHtml).toContain("Team &amp; limits");
    expect(cleanHtml).toContain("Works with");
    expect(cleanHtml).toContain("Under Main · stays in Team");
    expect(cleanHtml).toContain("Monthly limit");
    expect(cleanHtml).toContain("No limit");
    expect(cleanHtml).toContain("$10");
    expect(cleanHtml).toContain("$25");
    expect(cleanHtml).toContain("$50");
    expect(cleanHtml).toContain("Custom");
    expect(cleanHtml).toContain("Pause &amp; ask me if reached");
    expect(cleanHtml).toContain("Needs your OK");
    expect(cleanHtml).toContain("AI &amp; Speed (Advanced)");
    expect(cleanHtml).not.toContain("id helper-slug");
    expect(cleanHtml).not.toContain("SUPERVISION &amp; BUDGET");
    expect(cleanHtml).not.toContain("Save persona &amp; status");
    expect(cleanHtml).not.toContain("Save changes");

    const dirtyHtml = renderToStaticMarkup(<AgentDetailContent {...baseProps} personaDraft="Updated friendly role instructions." />);
    expect(dirtyHtml).toContain("Save changes");
  });
});
