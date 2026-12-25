import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { TeammateRingSummary } from "./rings";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; stroke?: string; accessibilityLabel?: string } & Record<string, unknown>;

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, accessibilityLabel }: Props) => {
    const body = typeof children === "function" ? (children as (s: { pressed: boolean }) => ReactNode)({ pressed: false }) : children;
    return (
      <button data-testid={testID} aria-label={accessibilityLabel}>
        {body}
      </button>
    );
  },
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  },
  Easing: { linear: (v: number) => v },
  cancelAnimation: () => undefined,
  useAnimatedStyle: (fn: () => unknown) => fn(),
  useReducedMotion: () => true,
  useSharedValue: (v: number) => ({ value: v }),
  withRepeat: (v: number) => v,
  withSequence: (v: number) => v,
  withTiming: (v: number) => v,
}));

vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: Props) => <svg data-testid={testID}>{children}</svg>,
  Circle: ({ stroke, testID }: Props) => <circle data-testid={testID} stroke={stroke} />,
  Path: ({ stroke, testID }: Props) => <path data-testid={testID} stroke={stroke} />,
  Rect: ({ stroke, testID }: Props) => <rect data-testid={testID} stroke={stroke} />,
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "dark",
    colors: {
      background: "#11100E",
      text: "#F7F3ED",
      textTertiary: "#8A8073",
      statusWarning: "#D97706",
    },
    warm: {
      sun: "#FFB84D",
      work: "#7CC4F8",
      okDot: "#5FC48D",
      track: "rgba(255,255,255,0.12)",
      ringNeeds: "#FFB84D",
      ringMoving: "#5FC48D",
      ringUpNext: "rgba(255,255,255,0.24)",
      ringTrack: "#2A2A2A",
    },
  }),
}));

vi.mock("@/ui", () => ({
  TeammateAvatar: ({ role }: { role: string }) => <b data-avatar={role} />,
}));

const { FaceRing } = await import("./FaceRing");
const { ThreadGlyph } = await import("@/features/chat/ThreadGlyphs");

function ringWith(state: "moving" | "paused"): TeammateRingSummary {
  return {
    agentId: "maya",
    name: "Maya",
    role: "coder",
    room: 10,
    needsCount: 0,
    movingCount: state === "moving" ? 1 : 0,
    pausedCount: state === "paused" ? 1 : 0,
    waitingCount: 0,
    signature: `1:${state}`,
    spokenLabel: state === "moving" ? "Maya, 1 working" : "Maya, 1 paused",
    issues: [
      {
        taskId: 1,
        key: "T-1",
        title: "Task",
        body: state === "paused" ? "Paused · no active run" : "Running",
        state,
        teammateId: "maya",
        teammateName: "Maya",
        role: "coder",
        threadRoom: null,
        chatRoom: 10,
        decision: null,
        options: [],
      },
    ],
  };
}

describe("FaceRing and ThreadGlyph paused state", () => {
  it("keeps paused FaceRing neutral and never lights up green ringMoving", () => {
    const pausedHtml = renderToStaticMarkup(
      <FaceRing role="coder" name="Maya" room={10} ring={ringWith("paused")} onPress={() => undefined} />,
    );
    expect(pausedHtml).toContain('aria-label="Maya, 1 paused"');
    expect(pausedHtml).not.toContain('stroke="#5FC48D"');
    expect(pausedHtml).toContain('stroke="rgba(255,255,255,0.24)"');

    const movingHtml = renderToStaticMarkup(
      <FaceRing role="coder" name="Maya" room={10} ring={ringWith("moving")} onPress={() => undefined} />,
    );
    expect(movingHtml).toContain('aria-label="Maya, 1 working"');
    expect(movingHtml).toContain('stroke="#5FC48D"');
  });

  it("renders static paused ThreadGlyph instead of the spinning working glyph", () => {
    const pausedHtml = renderToStaticMarkup(<ThreadGlyph group="paused" />);
    expect(pausedHtml).toContain('data-testid="thread-glyph-paused"');
    expect(pausedHtml).not.toContain('data-testid="thread-glyph-working"');

    const workingHtml = renderToStaticMarkup(<ThreadGlyph group="working" />);
    expect(workingHtml).toContain('data-testid="thread-glyph-working"');
  });
});
