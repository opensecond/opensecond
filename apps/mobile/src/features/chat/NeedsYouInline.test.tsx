import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Approval } from "@/api";
import { NeedsYouInline } from "./NeedsYouInline";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const alertSpy = vi.fn();
const sendSpy = vi.fn();
const takeSpy = vi.fn(() => true);
const releaseSpy = vi.fn();
const pressables = new Map<string, { onPress?: () => void }>();

vi.mock("react-native", () => ({
  Alert: { alert: (...args: unknown[]) => alertSpy(...args) },
  StyleSheet: {
    create: <T extends Record<string, unknown>>(s: T) => s,
    hairlineWidth: 1,
  },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, onPress }: { children?: ReactNode; testID?: string; onPress?: () => void }) => {
    if (testID) pressables.set(testID, { onPress });
    return (
      <button type="button" data-testid={testID}>
        {children}
      </button>
    );
  },
  ActivityIndicator: () => <span />,
  Animated: {
    Value: class {
      interpolate() {
        return "0%";
      }
      setValue() {}
    },
    timing: () => ({ start: () => undefined, stop: () => undefined }),
    View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  },
  Easing: { linear: (v: number) => v },
}));

vi.mock("expo-haptics", () => ({
  ImpactFeedbackStyle: { Light: "light" },
  NotificationFeedbackType: { Success: "success" },
  impactAsync: vi.fn(async () => undefined),
  notificationAsync: vi.fn(async () => undefined),
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/features/approvals/useDecision", () => ({
  useDecision: () => ({
    data: null,
    isError: false,
    error: null,
    isPending: false,
    turn: { take: takeSpy, release: releaseSpy },
    send: sendSpy,
  }),
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      surface: "#FFFFFF",
      surfaceRaised: "#F4F0E9",
      background: "#F8F6F2",
      border: "#E7E1D7",
      borderDefault: "#E7E1D7",
      danger: "#C4382A",
      bubbleTheirs: "#FFFFFF",
      bubbleTheirsEdge: "#E7E1D7",
    },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      waitingInk: "#1B1712",
      mintBg: "#E9F7F0",
      mintLine: "rgba(31, 122, 77, 0.18)",
      mintInk: "#17603C",
    },
  }),
}));

vi.mock("@/ui/AgentMentionChip", () => ({
  AgentMentionChip: ({ name, testID }: { name: string; testID?: string }) => <span data-testid={testID}>@{name}</span>,
}));
vi.mock("@/ui/Icon", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
}));
vi.mock("@/ui/Text", () => ({
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("@/ui", async () => {
  const { HoldToConfirmButton } = await import("@/ui/HoldToConfirmButton");
  const { MintUndoStrip, UNDO_WINDOW_MS } = await import("@/ui/MintUndoStrip");
  const { NeedsYouHeader } = await import("@/ui/NeedsYouHeader");
  return {
    AgentMentionChip: ({ name, testID }: { name: string; testID?: string }) => <span data-testid={testID}>@{name}</span>,
    HoldToConfirmButton,
    Icon: ({ name }: { name: string }) => <i data-icon={name} />,
    MintUndoStrip,
    NeedsYouHeader,
    Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
    UNDO_WINDOW_MS,
  };
});

vi.mock("@/ui/cast", () => ({
  castRoleFor: () => "scout",
}));

const BASE_APPROVAL: Approval = {
  id: 8801,
  agent: "maya",
  agentName: "Maya",
  kind: "send",
  target: "email:Alex Chen (New York)",
  summary: "Send updated Toronto site itinerary",
  text: "Confirmed flights for Thursday.",
  payloadHash: "sha256:toronto123",
  approver: "owner",
  waitsOnOwner: true,
  state: "pending",
  createdAt: new Date(Date.now() - 18 * 60_000).toISOString(),
};

afterEach(() => {
  alertSpy.mockReset();
  sendSpy.mockReset();
  takeSpy.mockClear();
  releaseSpy.mockClear();
  pressables.clear();
  vi.useRealTimers();
});

describe("NeedsYouInline (unified header + no Alert.alert + Tier 3 hold)", () => {
  it("renders agent mention chip, aged Waiting N min badge, and 1-tap Approve without Alert.alert", () => {
    const html = renderToStaticMarkup(<NeedsYouInline approval={BASE_APPROVAL} onReview={() => undefined} />);
    expect(html).toContain('data-testid="needs-you-agent-chip"');
    expect(html).toContain("@Maya");
    expect(html).toContain('data-testid="needs-you-waiting-badge"');
    expect(html).toContain("Waiting 18 min");
    expect(html).toContain('data-testid="needs-you-approve"');

    vi.useFakeTimers();
    pressables.get("needs-you-approve")?.onPress?.();
    expect(alertSpy).not.toHaveBeenCalled();
    expect(sendSpy).not.toHaveBeenCalled();

    // After 5s undo window, approval commits once.
    vi.advanceTimersByTime(5_100);
    expect(sendSpy).toHaveBeenCalledTimes(1);
  });

  it("uses 1.2s HoldToConfirmButton for Tier 3 payment approvals instead of single tap", () => {
    const payApproval: Approval = {
      ...BASE_APPROVAL,
      id: 8802,
      kind: "payment",
      amountCents: 24800,
      amountCurrency: "USD",
      summary: "Hold refundable New York hotel deposit",
    };
    const html = renderToStaticMarkup(<NeedsYouInline approval={payApproval} onReview={() => undefined} />);
    expect(html).toContain('data-testid="needs-you-hold-approve"');
    expect(html).not.toContain('data-testid="needs-you-approve"');
    expect(html).toContain("Hold to approve");
  });
});
