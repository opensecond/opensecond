import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { GroupInfoResponse, GroupMemberView } from "@/api";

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
    scheme: "dark",
    colors: {
      background: "#0D0D0D",
      surface: "#141414",
      surfaceL1: "#141414",
      surfaceL2: "#191919",
      surfaceL3: "#212121",
      borderLight: "#1F1F1F",
      borderDefault: "#2A2A2A",
      borderHeavy: "#444444",
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
      accent: "#F5F2EC",
      statusSuccess: "#7FD3A3",
      statusInfo: "#7CC4F8",
      statusInfoBg: "#132638",
      statusInfoText: "#9DD4FC",
      statusWarning: "#FFB84D",
      statusWarningBg: "#332612",
      statusWarningText: "#FFD085",
      statusError: "#F58E7E",
      statusErrorBg: "#351A17",
      statusErrorText: "#F8B4A8",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24 },
    radius: { md: 12, lg: 16, pill: 999 },
    warm: { glassEdge: "#2A2A2A", sun: "#FFB84D", sunInk: "#1B1712" },
  }),
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/openChat", () => ({ openChat: vi.fn() }));
vi.mock("@/state/query", () => ({ queryKeys: { groupInfo: (r: number) => ["rooms", r, "info"], allStates: ["state"] } }));
vi.mock("@/services", () => ({
  api: {
    roomNotifications: { patchRoomNotifications: vi.fn() },
    scopes: { star: vi.fn(), unstar: vi.fn() },
  },
  chatStore: { getState: () => ({ hold: vi.fn() }) },
  roomNotificationsStore: {
    getState: () => ({ byRoom: {}, updatedAtByRoom: {}, applyUpdate: vi.fn() }),
    setState: vi.fn(),
  },
}));
vi.mock("./deleteChannel", () => ({ confirmDeleteChannel: vi.fn() }));

vi.mock("@/state/queries", () => ({
  useGroupInfo: () => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn() }),
  useOpenSecondState: () => ({ data: undefined }),
  usePatchRoom: () => ({ mutate: vi.fn(), isPending: false }),
  useDeleteRoom: () => ({ mutate: vi.fn(), isPending: false }),
  useOpenAgentDm: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useMentionCandidates: () => ({
    isPending: false,
    data: {
      room: 12,
      spaceId: 2,
      spaceName: "Product",
      inGroup: [],
      canAdd: [
        {
          agentId: "theo",
          name: "Theo",
          role: "Architect",
          availabilityStatus: "active",
          homeSpaceId: 2,
          homeSpaceName: "Product",
          isCrossSpaceGuest: false,
          defaultSharePastMessages: true,
          mode: "listen",
          principalKind: "internal_specialist",
        },
        {
          agentId: "eli",
          name: "Eli",
          role: "Research",
          availabilityStatus: "idle",
          homeSpaceId: 1,
          homeSpaceName: "Personal",
          isCrossSpaceGuest: true,
          defaultSharePastMessages: false,
          mode: "listen",
          principalKind: "internal_specialist",
        },
      ],
    },
  }),
  useAddGroupMembers: () => ({ mutate: vi.fn(), isPending: false }),
  useUpdateGroupMember: () => ({ mutate: vi.fn(), isPending: false }),
  useRemoveGroupMember: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/features/notifications/ChannelIcon", () => ({
  ChannelIcon: ({ name }: { name: string }) => <i data-channel={name} />,
}));

vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button>{label}</button>,
  ErrorState: () => null,
  GlassCircle: ({ label }: { label: string }) => <button>{label}</button>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: () => null,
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
  castRoleFor: ({ id }: { id: string }) => (id === "maya" ? "lead" : id === "eli" ? "everyday" : "coder"),
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));

const { GroupInfoContent } = await import("./GroupInfoScreen");
const { AddMembersSheet } = await import("./AddMembersSheet");
const { MemberParticipationSheet } = await import("./MemberParticipationSheet");

const MAYA: GroupMemberView = {
  agentId: "maya",
  name: "Maya",
  role: "Chief of Staff",
  availabilityStatus: "active",
  homeSpaceId: 2,
  homeSpaceName: "Product",
  isGuest: false,
  isLead: true,
  joinedAt: "2026-12-01T00:00:00Z",
  mode: "listen",
  principalKind: "internal_specialist",
  scopeRole: "member",
  sharePastMessages: true,
};

const ELI: GroupMemberView = {
  agentId: "eli",
  name: "Eli",
  role: "Research",
  availabilityStatus: "idle",
  homeSpaceId: 1,
  homeSpaceName: "Personal",
  isGuest: true,
  isLead: false,
  joinedAt: "2026-12-02T00:00:00Z",
  mode: "mention",
  principalKind: "internal_specialist",
  scopeRole: "channel_guest",
  sharePastMessages: false,
};

const INFO: GroupInfoResponse = {
  room: 12,
  name: "Product Launch",
  spaceId: 2,
  spaceName: "Product",
  visibility: "private",
  kind: "ongoing",
  archived: false,
  starred: false,
  muted: false,
  groupBrief: "Ship Q2 launch assets.",
  leadAgentId: "maya",
  memberCount: 3,
  agentCount: 2,
  guestCount: 1,
  counts: { threads: 4, appsTools: 5, media: 8, pinned: 2 },
  notifications: {
    room: 12,
    notifications: { mode: "all", priority: "normal", sound: "ember", preview: "full" },
    effectiveMode: "all",
    updatedAt: "2026-12-24T04:00:00Z",
  },
  members: [MAYA, ELI],
};

describe("Mobile W13.1-W13.3 Group Info UI", () => {
  it("renders dynamic Space name, brief, quick actions, canonical modes, separate Lead flag, and Guest isolation", () => {
    const html = renderToStaticMarkup(
      <GroupInfoContent
        info={INFO}
        onSaveBrief={vi.fn()}
        onSearch={vi.fn()}
        onThreads={vi.fn()}
        onApps={vi.fn()}
        onToggleMute={vi.fn()}
        onToggleStar={vi.fn()}
        onOpenNotifications={vi.fn()}
        onAddMembers={vi.fn()}
        onSelectMember={vi.fn()}
      />,
    );
    expect(html).toContain("Product · 3 members");
    expect(html).not.toContain("OpenSecond · 3 members");
    expect(html).toContain("Ship Q2 launch assets.");
    expect(html).toContain("Search");
    expect(html).toContain("Threads");
    expect(html).toContain("Apps");
    expect(html).toContain("Mute");
    expect(html).toContain("Lead");
    expect(html).toContain("Smart");
    expect(html).toContain("@only");
    expect(html).toContain("Guest");
    expect(html).toContain("Personal");
  });

  it("renders AddMembersSheet separating same-Space teammates from cross-Space Guests", () => {
    const html = renderToStaticMarkup(<AddMembersSheet visible room={12} spaceName="Product" onClose={vi.fn()} />);
    expect(html).toContain("In this space");
    expect(html).toContain("Other spaces · joins as Guest");
    expect(html).toContain("Theo");
    expect(html).toContain("Eli");
    expect(html).toContain("Isolated");
  });

  it("renders MemberParticipationSheet with canonical modes, separate Lead switch, and Guest isolation hint", () => {
    const html = renderToStaticMarkup(
      <MemberParticipationSheet visible room={12} groupSpaceName="Product" member={ELI} onClose={vi.fn()} onViewAgentInfo={vi.fn()} />,
    );
    expect(html).toContain("Active");
    expect(html).toContain("Smart");
    expect(html).toContain("@only");
    expect(html).toContain("Group Lead");
    expect(html).toContain("Guest — isolated to this group");
    expect(html).toContain("Remove from group");
    expect(html).toContain("View agent info");
  });
});
