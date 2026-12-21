import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { ASSISTANT, taskKey, type Issue } from "@/api";
import { CircularProgressRing } from "./CircularProgressRing";
import { TaskActionsBar } from "./TaskActionsBar";
import { DecisionPanel } from "./Decision";
import { LiveActivityCard, ResultCard } from "./ThreadHero";
import { threadState, type ThreadState } from "./threadState";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

type Props = { children?: ReactNode | ((state: { pressed: boolean }) => ReactNode); testID?: string; accessibilityLabel?: string };

vi.mock("react-native", () => ({
  StyleSheet: { create: <T extends Record<string, unknown>>(styles: T) => styles, hairlineWidth: 1, absoluteFill: {} },
  View: ({ children, testID, accessibilityLabel }: Props) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children as ReactNode}
    </div>
  ),
  ScrollView: ({ children }: Props) => <div data-scroll="true">{children as ReactNode}</div>,
  Pressable: ({ children, testID, accessibilityLabel }: Props) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {typeof children === "function" ? children({ pressed: false }) : children}
    </button>
  ),
  Animated: {
    Value: class {},
    loop: () => ({ start: () => undefined, stop: () => undefined }),
    sequence: () => ({}),
    timing: () => ({}),
    View: ({ children }: Props) => <span data-pulse="true">{children as ReactNode}</span>,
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

vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ canGoBack: () => false, goBack: () => undefined }) }));
vi.mock("expo-clipboard", () => ({ setStringAsync: async () => true }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/services", () => ({ actionsStore: { getState: () => ({}) } }));
vi.mock("@/state/hooks", () => ({
  useActions: (pick: (s: { sending: Set<number>; gone: Set<number> }) => boolean) => pick({ sending: new Set(), gone: new Set() }),
}));
vi.mock("@/features/needsYou/UndoToast", () => ({ useLiftToast: () => () => undefined }));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: {
      focal: "#6E6CF0",
      statusWarning: "#F5C46B",
      statusWarningBg: "#3A2A10",
      statusWarningText: "#F5C46B",
      borderDefault: "#333333",
      borderHeavy: "#444444",
      textTertiary: "#777777",
      textSecondary: "#AAAAAA",
      surface: "#111111",
      surfaceL1: "#111111",
      controlFill: "#222222",
      border: "#333333",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
  }),
}));

vi.mock("@/features/files/FileScreen", () => ({ Video: ({ path }: { path: string }) => <video data-video={path} /> }));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 0, bottom: 0, left: 0, right: 0 }) }));

vi.mock("@/features/files/ServerImage", () => ({
  ServerImage: ({ path }: { path: string }) => <img data-server-image={path} alt="" />,
}));

vi.mock("@/ui", () => ({
  Card: ({ children }: { children?: ReactNode }) => <div data-card="true">{children}</div>,
  Collapsible: ({ text }: { text: string }) => <p>{text}</p>,
  Section: ({ children, title }: { children?: ReactNode; title?: string }) => <section data-section={title ?? ""}>{children}</section>,
  SectionHeading: ({ children }: { children?: ReactNode }) => <h3>{children}</h3>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Chip: ({ label }: { label: string }) => <span data-chip="true">{label}</span>,
  Markdown: ({ text }: { text: string }) => <p data-markdown="true">{text}</p>,
  Button: ({ label, accessibilityLabel }: { label: string; accessibilityLabel?: string }) => (
    <button type="button" aria-label={accessibilityLabel}>
      {label}
    </button>
  ),
  ActionSheet: () => null,
}));

const html = (node: ReactNode) => renderToStaticMarkup(node).replace(/<!-- -->/g, "");

function task(fields: Partial<Issue> = {}): Issue {
  return {
    id: 7,
    key: taskKey(7),
    title: "Ship the redesign",
    owner: ASSISTANT,
    status: "working",
    priority: 2,
    today: false,
    updated: "",
    ...fields,
  };
}

describe("the circular progress ring", () => {
  it("draws done of total as an arc, breathing while it runs", () => {
    const out = html(<CircularProgressRing done={2} total={5} state="running" />);
    expect(out).toContain('data-fraction="0.40"');
    expect(out).toContain('data-pulse="true"');
    expect(out).toContain('stroke="#6E6CF0"');
  });

  it("keeps a sliver at 0/N while running, shows a waiting beacon without a fake arc, and checks once done", () => {
    expect(html(<CircularProgressRing done={0} total={5} state="running" />)).toContain('data-fraction="0.12"');
    const waitingZero = html(<CircularProgressRing done={0} total={7} state="waiting" />);
    expect(waitingZero).toContain('data-fraction="0.00"');
    expect(waitingZero).toContain('data-testid="progress-ring-waiting"');
    expect(waitingZero).toContain('stroke="#F5C46B"');
    expect(waitingZero).not.toContain('data-testid="progress-ring-arc"');
    expect(waitingZero).not.toContain('data-pulse="true"');
    const waiting = html(<CircularProgressRing done={1} total={4} state="waiting" />);
    expect(waiting).toContain('data-fraction="0.25"');
    expect(waiting).toContain('data-testid="progress-ring-arc"');
    expect(waiting).toContain('data-testid="progress-ring-waiting"');
    expect(waiting).toContain('stroke="#F5C46B"');
    expect(waiting).not.toContain('data-pulse="true"');
    const done = html(<CircularProgressRing done={5} total={5} state="done" />);
    expect(done).toContain('data-testid="progress-ring-check"');
    expect(done).not.toContain('data-testid="progress-ring-arc"');
  });
});

describe("the task thread's hero", () => {
  it("runs as a Live Activity: ring, the step it's on and its meta, with no dot-to-dot track", () => {
    const out = html(
      <LiveActivityCard
        state="running"
        done={2}
        total={5}
        headline="Write component tests"
        meta="Step 3 of 5 · 14m elapsed"
        steps={<ol>steps</ol>}
      />,
    );
    expect(out).toContain('data-testid="thread-hero-running"');
    expect(out).toContain("Working now");
    expect(out).toContain("Write component tests");
    expect(out).toContain("Step 3 of 5 · 14m elapsed");
    expect(out).not.toContain("journey-track");
    expect(out).not.toContain("Deliverable");
    expect(out).toContain("Show all 5 steps");
    expect(out).not.toContain("Starting");
  });

  it("puts the result first once ready: what it came to, what to confirm, its files", () => {
    const result = html(
      <ResultCard
        text={"Draft is ready.\n- [confirm] the launch date"}
        callouts={["the launch date"]}
        files={[{ id: 1, kind: "link", name: "Pull request", url: "https://example.com/pull/1", at: "" }]}
        onOpenFile={() => undefined}
      />,
    );
    expect(result).toContain('data-testid="thread-result"');
    expect(result).toContain("Draft is ready.");
    expect(result).toContain('data-testid="thread-callout"');
    expect(result).toContain("Open");
    expect(result).toContain("Copy");
  });

  it("shows the outputs while it needs you: the recommendation, the HTML report to open, the pictures", () => {
    const out = html(
      <ResultCard
        state="waiting"
        text="I'd take the primary handle."
        callouts={[]}
        files={[{ id: 1, kind: "html", name: "profile-preview.html", caption: "5 post drafts", url: "/api/artifacts/1", at: "" }]}
        media={[
          { id: 2, kind: "image", name: "avatar.png", caption: "Avatar", thumb: "/api/artifacts/2/thumb", url: "/api/artifacts/2", at: "" },
        ]}
        onOpenFile={() => undefined}
      />,
    );
    expect(out).toContain("Recommendation");
    expect(out).toContain("I&#x27;d take the primary handle.");
    expect(out).toContain('data-testid="thread-result-report"');
    expect(out).toContain("HTML report · 5 post drafts");
    expect(out).toContain('aria-label="Open profile-preview.html"');
    expect(out).toContain('data-testid="thread-media-gallery"');
    expect(out).toContain('data-server-image="/api/artifacts/2/thumb"');
    // Outputs sit on the page itself, not in a card around them.
    expect(out).not.toContain("Show evidence");
  });
});

describe("the ask, flat on the page", () => {
  it("has no card around it, no repeated title or key, and marks the recommended answer", () => {
    const out = html(
      <DecisionPanel
        decision={{
          question: "Pick a handle, or park until naming is settled.",
          context: "All four handles are still free.",
          options: ["I signed up", "Park until naming is settled"],
          notes: ["I set up the profile", "It stays parked"],
          recommend: 1,
          asked: "2026-11-27T04:49:11Z",
        }}
        decideBy="2026-12-15"
        updated="2026-12-09T06:34:58Z"
        artifacts={[]}
        onAnswer={() => undefined}
      />,
    );
    expect(out).toContain('data-testid="thread-decision"');
    expect(out).toContain("Needs you");
    expect(out).toContain("decide by");
    expect(out).toContain("All four handles are still free.");
    expect(out).toContain("Recommended");
    expect(out).toContain('aria-label="Park until naming is settled, recommended"');
    expect(out).not.toContain("OpenSecond&#x27;s pick");
    expect(out).not.toContain("Waiting on you");
    expect(out).not.toContain("thread-hero-waiting");
    expect(out).not.toContain("Ship the redesign");
    expect(out).not.toContain(taskKey(7));
  });
});

describe("the state-gated actions", () => {
  const bar = (t: Issue, state: ThreadState) =>
    html(
      <TaskActionsBar
        task={t}
        issues={[t]}
        decision={null}
        answersInPage={false}
        state={state}
        onStop={() => undefined}
        onMore={() => undefined}
      />,
    );

  it("offers Stop only while it really runs, never over a finished plan", () => {
    const live = task({ live: { state: "running", alarm: false }, plan: { done: 3, total: 5 } });
    expect(threadState(live)).toBe("running");
    const running = bar(live, threadState(live));
    expect(running).toContain(">Stop<");
    expect(running).not.toContain("Mark done");

    const finished = task({ live: { state: "running", alarm: false }, plan: { done: 5, total: 5 } });
    const ready = bar(finished, threadState(finished));
    expect(ready).not.toContain(">Stop<");
    expect(ready).toContain("Mark done");
  });

  it("keeps one main action and the rest behind …, with no Not now on the assistant's work", () => {
    const out = bar(task({ status: "todo" }), "ready");
    expect(out).toContain("Mark done");
    expect(out).toContain('aria-label="More actions"');
    expect(out).not.toContain("Not now");
    expect(out).not.toContain("Archive");
    expect(bar(task({ status: "done" }), "done")).toContain("Reopen");
  });
});
