import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { OWNER, taskKey, type Issue } from "@/api";
import { PersonalTaskRow } from "./PersonalTaskRow";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

type Props = {
  children?: ReactNode | ((state: { pressed: boolean }) => ReactNode);
  testID?: string;
  accessibilityLabel?: string;
  style?: unknown;
};

vi.mock("react-native", () => ({
  StyleSheet: { create: <T extends Record<string, unknown>>(styles: T) => styles, hairlineWidth: 1, absoluteFill: {} },
  LayoutAnimation: { configureNext: () => undefined, Presets: { easeInEaseOut: {} } },
  Alert: { alert: vi.fn() },
  View: ({ children, testID, accessibilityLabel, style }: Props) => (
    <div data-testid={testID} aria-label={accessibilityLabel} data-style={JSON.stringify(style ?? null)}>
      {children as ReactNode}
    </div>
  ),
  Pressable: ({ children, testID, accessibilityLabel }: Props) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {typeof children === "function" ? children({ pressed: false }) : children}
    </button>
  ),
  ScrollView: ({ children }: Props) => <div>{children as ReactNode}</div>,
  Animated: {
    Value: class {},
    loop: () => ({ start: () => undefined, stop: () => undefined }),
    sequence: () => ({}),
    timing: () => ({}),
    View: ({ accessibilityLabel }: Props) => <span data-dot="live" aria-label={accessibilityLabel} />,
  },
  AccessibilityInfo: { isReduceMotionEnabled: async () => true },
}));

vi.mock("react-native-svg", () => {
  const pass = (props: Record<string, unknown>) =>
    Object.fromEntries(Object.entries(props).filter(([k]) => k.startsWith("data-") || k === "stroke" || k === "strokeDashoffset"));
  return {
    default: ({ children, testID, ...rest }: { children?: ReactNode; testID?: string } & Record<string, unknown>) => (
      <svg data-testid={testID} {...pass(rest)}>
        {children}
      </svg>
    ),
    Circle: ({ testID, ...rest }: { testID?: string } & Record<string, unknown>) => <circle data-testid={testID} {...pass(rest)} />,
    Path: ({ testID }: { testID?: string }) => <path data-testid={testID} />,
  };
});

vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: {
      background: "#000000",
      surface: "#111111",
      surfaceRaised: "#222222",
      border: "#333333",
      borderDefault: "#333333",
      text: "#FFFFFF",
      textSecondary: "#AAAAAA",
      textTertiary: "#777777",
      accent: "#6E6CF0",
      focal: "#6E6CF0",
      statusSuccess: "#7FD3A3",
      statusWarning: "#F5C46B",
      track: "#222222",
      surfaceL1: "#111111",
      surfaceL2: "#191919",
      shadow: "#000000",
      controlFill: "#222222",
      controlActive: "#292929",
      controlEdge: "#353535",
      borderLight: "#222222",
      borderHeavy: "#3C3C3C",
      statusWarningBg: "#3A2A10",
      statusWarningText: "#F5C46B",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
  }),
}));

vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Sheet: ({ children, visible }: { children?: ReactNode; visible: boolean }) => (visible ? <section>{children}</section> : null),
}));

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return { id, key: taskKey(id), title: `Task ${id}`, owner: OWNER, status: "todo", priority: 2, today: false, updated: "", ...fields };
}

const noop = () => undefined;

describe("a personal task row", () => {
  it("shows the checkbox, title, project, a warm pill when due today, the effort, and no owner badge", () => {
    const html = renderToStaticMarkup(
      <PersonalTaskRow
        task={issue(4, { title: "Renew passport", deadline: "2026-12-09", size: "M" })}
        project={{ name: "Home", color: "#30D158" }}
        onOpen={noop}
        onToggle={noop}
        onMenu={noop}
        now={new Date(2026, 11, 9, 9)}
      />,
    );
    expect(html).toContain('data-icon="ellipse-outline"');
    expect(html).toContain("Renew passport");
    expect(html).toContain("Home");
    expect(html).toContain('aria-label="Due Today"');
    expect(html).toContain("#3A2A10");
    expect(html).toContain('aria-label="Effort M"');
    expect(html).toContain('aria-label="More for Renew passport"');
    expect(html).not.toContain(">You<");
  });

  it("keeps a future day's pill quiet and a done task ticked", () => {
    const later = renderToStaticMarkup(
      <PersonalTaskRow
        task={issue(5, { deadline: "2026-12-12" })}
        onOpen={noop}
        onToggle={noop}
        onMenu={noop}
        now={new Date(2026, 11, 9, 9)}
      />,
    );
    expect(later).not.toContain("#3A2A10");
    const done = renderToStaticMarkup(<PersonalTaskRow task={issue(6, { status: "done" })} onOpen={noop} onToggle={noop} onMenu={noop} />);
    expect(done).toContain('data-icon="checkmark-circle"');
    expect(done).toContain('aria-label="Reopen Task 6"');
  });
});
