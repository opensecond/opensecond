import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const press = new Map<string, () => void>();
type Props = { children?: ReactNode; testID?: string; onPress?: () => void } & Record<string, unknown>;

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, onPress }: Props) => {
    if (testID && onPress) press.set(testID, onPress);
    const body = typeof children === "function" ? (children as (s: { pressed: boolean }) => ReactNode)({ pressed: false }) : children;
    return <button data-testid={testID}>{body}</button>;
  },
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      surface: "#FFFFFF",
      surfaceL2: "#F5F0E7",
      surfaceL3: "#ECE5D9",
      borderDefault: "#E6DFD4",
      borderHeavy: "#D1C8B9",
      text: "#1B1712",
      textSecondary: "#5F564B",
      textTertiary: "#8A8073",
    },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      waitingInk: "#7B5000",
      ringNeeds: "#FFB84D",
      ringMoving: "#3BA56E",
      ringUpNext: "rgba(40,28,12,.20)",
      okDot: "#3BA56E",
    },
  }),
}));

vi.mock("@/ui", () => ({
  TeammateAvatar: ({ role }: { role: string }) => <b data-avatar={role} />,
  Text: ({ children }: Props) => <span>{children}</span>,
  castRoleFor: ({ id }: { id: string }) => (id === "maya" ? "coder" : "lead"),
}));

const { IssueCardBlockView, IssueDuplicateBlockView, IssueListBlockView } = await import("./IssueBlocks");

beforeEach(() => press.clear());

describe("IssueBlocks", () => {
  it("renders issue card with action pills when waiting", () => {
    const onPick = vi.fn();
    const html = renderToStaticMarkup(
      <IssueCardBlockView
        block={{
          taskId: 7,
          key: "T-7",
          title: "Approve invoice",
          status: "waiting",
          assigneeAgentId: "maya",
          agentName: "Maya",
          threadRoom: 30,
          decision: { question: "Send invoice?", options: ["Send it", "Leave it"], recommend: 0 },
        }}
        onPickOption={onPick}
      />,
    );
    expect(html).toContain('data-testid="issue-card-7"');
    expect(html).toContain("T-7, needs you");
    expect(html).toContain("Send invoice?");
    press.get("issue-card-opt-7-0")!();
    expect(onPick).toHaveBeenCalledWith(7, 30, "Send it");
  });

  it("renders issue list rows honestly for running vs paused working issues and forwards taps", () => {
    const onOpen = vi.fn();
    const html = renderToStaticMarkup(
      <IssueListBlockView
        block={{
          items: [
            {
              taskId: 8,
              key: "T-8",
              title: "Fix retry",
              status: "working",
              isRunning: true,
              assigneeAgentId: "maya",
              agentName: "Maya",
              threadRoom: 31,
            },
            {
              taskId: 12,
              key: "T-12",
              title: "Stale task",
              status: "working",
              isRunning: false,
              assigneeAgentId: "maya",
              agentName: "Maya",
            },
          ],
        }}
        onOpen={onOpen}
      />,
    );
    expect(html).toContain('data-testid="issue-list-item-8"');
    expect(html).toContain("T-8, working");
    expect(html).toContain('data-testid="issue-list-item-12"');
    expect(html).toContain("T-12, paused");
    press.get("issue-list-item-8")!();
    expect(onOpen).toHaveBeenCalledWith(8, "T-8", 31);
  });

  it("renders duplicate prompt actions and settled state", () => {
    const onResolve = vi.fn();
    const open = renderToStaticMarkup(
      <IssueDuplicateBlockView
        messageId={99}
        block={{
          candidateText: "Retry fails",
          existingTaskId: 8,
          existingKey: "T-8",
          existingTitle: "Fix retry",
          existingStatus: "working",
        }}
        onResolve={onResolve}
      />,
    );
    expect(open).toContain("Same thing");
    expect(open).toContain("It is new");
    press.get("issue-dup-same-99")!();
    expect(onResolve).toHaveBeenCalledWith(99, "merge");

    const settled = renderToStaticMarkup(
      <IssueDuplicateBlockView
        messageId={99}
        block={{
          candidateText: "Retry fails",
          existingTaskId: 8,
          existingKey: "T-8",
          existingTitle: "Fix retry",
          existingStatus: "working",
          resolvedAction: "merged",
        }}
        onResolve={onResolve}
      />,
    );
    expect(settled).toContain("Added to T-8.");
    expect(settled).not.toContain('data-testid="issue-dup-same-99"');
  });
});
