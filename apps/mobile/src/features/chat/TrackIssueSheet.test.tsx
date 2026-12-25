import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string } & Record<string, unknown>;

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  ActivityIndicator: () => <i data-spinner="true" />,
  Modal: ({ children }: Props) => <div>{children}</div>,
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID }: Props) => {
    const body = typeof children === "function" ? (children as (s: { pressed: boolean }) => ReactNode)({ pressed: false }) : children;
    return <button data-testid={testID}>{body}</button>;
  },
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      surface: "#FFFFFF",
      surfaceL2: "#F5F0E7",
      surfaceL3: "#ECE5D9",
      borderDefault: "#E6DFD4",
      text: "#1B1712",
      textSecondary: "#5F564B",
      danger: "#D93025",
    },
    warm: { sun: "#FFB84D", sunPressed: "#FFA92B", sunInk: "#1B1712", waitingInk: "#7B5000" },
  }),
}));

vi.mock("@/ui", () => ({
  Text: ({ children }: Props) => <span>{children}</span>,
}));

const { TrackIssueSheet } = await import("./TrackIssueSheet");

const sampleMsg: ChatMsg = {
  id: 55,
  mine: true,
  text: "Stripe webhook retry times out",
  time: "now",
  at: "2026-12-24T12:00:00Z",
  files: [],
};

describe("TrackIssueSheet", () => {
  it("renders nothing when no message is selected", () => {
    expect(
      renderToStaticMarkup(
        <TrackIssueSheet
          message={null}
          spaceId={1}
          roomId={2}
          existingIssues={[]}
          checkDuplicate={async () => []}
          onTrack={async () => undefined}
          onClose={() => undefined}
        />,
      ),
    ).toBe("");
  });

  it("renders excerpt and confirm CTA when tracking a chat message", () => {
    const html = renderToStaticMarkup(
      <TrackIssueSheet
        message={sampleMsg}
        spaceId={1}
        roomId={2}
        existingIssues={[]}
        checkDuplicate={async () => []}
        onTrack={async () => undefined}
        onClose={() => undefined}
      />,
    );
    expect(html).toContain('data-testid="track-issue-sheet"');
    expect(html).toContain("Stripe webhook retry times out");
    expect(html).toContain("Track it in # issues");
    expect(html).toContain('data-testid="track-issue-cancel"');
  });
});
