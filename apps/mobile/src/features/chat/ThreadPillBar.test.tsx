import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ThreadPillSummary } from "./threadSecondScreen";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const captured = vi.hoisted(() => ({ presses: new Map<string, () => void>() }));

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 1 },
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, onPress }: { children?: ReactNode; testID?: string; onPress?: () => void }) => {
    if (testID && onPress) captured.presses.set(testID, onPress);
    return <button data-testid={testID}>{children}</button>;
  },
}));
vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div> },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  LinearTransition: { duration: () => undefined },
  useReducedMotion: () => false,
}));
vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Svg: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Circle: () => <circle />,
}));
vi.mock("@/theme", () => ({
  MOTION: { base: 180 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      surface: "#111",
      border: "#333",
      text: "#fff",
      textSecondary: "#aaa",
      textTertiary: "#777",
      statusWarning: "#f59e0b",
      working: "#3b82f6",
      done: "#22c55e",
      danger: "#ef4444",
      needsYou: "#f59e0b",
    },
    radius: { pill: 999 },
    spacing: { xs: 4, sm: 8, md: 12 },
  }),
}));
vi.mock("@/features/tasks/CircularProgressRing", () => ({
  CircularProgressRing: ({ done, total }: { done: number; total: number }) => <span data-ring={`${done}/${total}`} />,
}));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

const { ThreadPillBar } = await import("./ThreadPillBar");

describe("ThreadPillBar", () => {
  it("renders status, plan n/m, outputs count, and live screen pills and wires handlers", () => {
    captured.presses.clear();
    const onOpenPlan = vi.fn();
    const onOpenOutputs = vi.fn();
    const onOpenLiveScreen = vi.fn();
    const summary: ThreadPillSummary = {
      state: "running",
      label: "Working",
      planDone: 3,
      planTotal: 6,
      showPlan: true,
      plan: null,
      outputsCount: 4,
      outputs: [],
      media: [],
      logs: [],
      prLinks: [],
      liveScreen: { kind: "cloudVm", vmId: "vm-1", hostname: "dev-box", label: "Live screen" },
      waitingDecision: null,
      waitingApproval: undefined,
      assigneeLabel: "You",
    };

    const html = renderToStaticMarkup(
      <ThreadPillBar summary={summary} onOpenPlan={onOpenPlan} onOpenOutputs={onOpenOutputs} onOpenLiveScreen={onOpenLiveScreen} />,
    );

    expect(html).toContain('data-testid="thread-status-pill"');
    expect(html).toContain("Running");
    expect(html).toContain('data-testid="thread-plan-pill"');
    expect(html).toContain("3/6");
    expect(html).toContain('data-testid="thread-outputs-pill"');
    expect(html).toContain("Outputs · 4");
    expect(html).toContain('data-testid="thread-live-screen-pill"');
    expect(html).toContain("Live screen");

    captured.presses.get("thread-plan-pill")?.();
    captured.presses.get("thread-outputs-pill")?.();
    captured.presses.get("thread-live-screen-pill")?.();
    expect(onOpenPlan).toHaveBeenCalledOnce();
    expect(onOpenOutputs).toHaveBeenCalledOnce();
    expect(onOpenLiveScreen).toHaveBeenCalledOnce();
  });

  it("renders quiet phase labels for In CI · 5/7, Merging…, Waiting for you, and Blocked", () => {
    const base: ThreadPillSummary = {
      state: "running",
      label: "In CI · 5/7",
      planDone: 0,
      planTotal: 0,
      showPlan: false,
      plan: null,
      outputsCount: 0,
      outputs: [],
      media: [],
      logs: [],
      prLinks: [],
      liveScreen: null,
      waitingDecision: null,
      waitingApproval: undefined,
      assigneeLabel: "Maya",
    };
    const renderLabel = (summary: ThreadPillSummary) =>
      renderToStaticMarkup(<ThreadPillBar summary={summary} onOpenPlan={vi.fn()} onOpenOutputs={vi.fn()} onOpenLiveScreen={vi.fn()} />);

    expect(renderLabel(base)).toContain("In CI · 5/7");
    expect(renderLabel({ ...base, label: "Merging branch" })).toContain("Merging…");
    expect(renderLabel({ ...base, state: "waiting", label: "Needs you" })).toContain("Needs you");
    expect(renderLabel({ ...base, state: "waiting", label: "Needs you", waitingSince: "2026-11-05T11:24:00Z" })).toContain("since Nov 5");
    expect(renderLabel({ ...base, label: "Blocked on Seattle deploy" })).toContain("Blocked");
  });

  it("omits live screen pill when inactive and shows Details label when outputsCount is 0", () => {
    const summary: ThreadPillSummary = {
      state: "ready",
      label: "Ready",
      planDone: 0,
      planTotal: 0,
      showPlan: false,
      plan: null,
      outputsCount: 0,
      outputs: [],
      media: [],
      logs: [],
      prLinks: [],
      liveScreen: null,
      waitingDecision: null,
      waitingApproval: undefined,
      assigneeLabel: "You",
    };

    const html = renderToStaticMarkup(
      <ThreadPillBar summary={summary} onOpenPlan={vi.fn()} onOpenOutputs={vi.fn()} onOpenLiveScreen={vi.fn()} />,
    );
    expect(html).not.toContain('data-testid="thread-plan-pill"');
    expect(html).not.toContain('data-testid="thread-live-screen-pill"');
    expect(html).toContain("Details");
  });
});
