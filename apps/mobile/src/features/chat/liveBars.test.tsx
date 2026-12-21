import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RoomThread } from "./roomThreads";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
type Layout = (e: { nativeEvent: { layout: { y: number; height: number } } }) => void;

const seen = vi.hoisted(() => ({ props: new Map<string, Record<string, unknown>>() }));

vi.mock("react-native", () => {
  function Box({ children, testID, accessibilityLabel, style, ...rest }: Props) {
    if (testID) seen.props.set(testID, rest);
    const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    return (
      <div data-testid={testID} aria-label={accessibilityLabel} data-style={flat ? JSON.stringify(flat) : undefined}>
        {children}
      </div>
    );
  }
  return {
    StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5, absoluteFill: {} },
    View: Box,
    Pressable: Box,
    Alert: { alert: vi.fn() },
    LayoutAnimation: { configureNext: vi.fn(), Presets: { easeInEaseOut: {} } },
  };
});
vi.mock("@/features/sessions/StatusMark", () => ({ LiveDot: () => <i /> }));
vi.mock("@/features/tasks/CircularProgressRing", () => ({
  CircularProgressRing: ({ state }: { state: string }) => <i data-ring={state} />,
}));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({ scheme: "dark", colors: {}, spacing: { sm: 8, md: 12 }, radius: { lg: 16 } }),
}));
vi.mock("@/ui", () => ({
  Button: () => null,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

const { HandoffBanner } = await import("./Banners");
const { ROOM_ISLAND_CLEARANCE, RoomIsland } = await import("./RoomIsland");
const { activeRoomThreads } = await import("./roomThreads");

const noop = () => undefined;
const thread = (extra: Partial<RoomThread>): RoomThread => ({
  id: "task:1",
  task: 1,
  session: null,
  key: "1",
  title: "Post drafts",
  status: "working",
  policy: "guarded",
  running: false,
  waiting: false,
  finished: false,
  step: null,
  planDone: null,
  planTotal: null,
  place: null,
  threadRoom: null,
  lastAt: null,
  ...extra,
});

beforeEach(() => seen.props.clear());

describe("the room's island", () => {
  const island = (threads: RoomThread[], onClearanceChange?: (h: number) => void) =>
    renderToStaticMarkup(
      <RoomIsland
        threads={activeRoomThreads(threads)}
        roomName="Launch"
        onOpen={noop}
        onHide={noop}
        onStop={noop}
        onClearanceChange={onClearanceChange}
      />,
    );

  it("draws nothing at all when all of the room's work is finished", () => {
    const done = thread({ finished: true, planDone: 7, planTotal: 7 });
    expect(island([done, { ...done, id: "task:2", task: 2 }])).toBe("");
  });

  it("leads with what runs, and counts only what is active", () => {
    const html = island([
      thread({ title: "Write the intro", running: true, planDone: 2, planTotal: 5 }),
      thread({ id: "task:2", task: 2, waiting: true }),
      thread({ id: "task:3", task: 3, finished: true, planDone: 7, planTotal: 7 }),
    ]);
    expect(html).toContain("Active in Launch: Write the intro, and 1 more");
    expect(html).not.toContain("7<!-- -->/");
  });

  it("reports the space its pill really takes, the air under it too, as larger text grows it", () => {
    const onClearance = vi.fn();
    island([thread({ running: true })], onClearance);
    const layout = seen.props.get("room-island-pill")!.onLayout as Layout;
    layout({ nativeEvent: { layout: { y: 8, height: 34 } } });
    layout({ nativeEvent: { layout: { y: 8, height: 45.4 } } });
    expect(onClearance.mock.calls).toEqual([[ROOM_ISLAND_CLEARANCE], [62]]);
  });
});

describe("the browser handoff in the chat", () => {
  const line = "OpenSecond handed you the browser: Sign in";

  it("has its own × to dismiss it, a full touch target, apart from the tap that opens the browser", () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    const html = renderToStaticMarkup(<HandoffBanner line={line} onOpen={onOpen} onDismiss={onDismiss} />);
    expect(html).toContain('aria-label="Dismiss: gives the browser back"');
    expect(html).toContain('data-icon="close"');
    expect(html).toMatch(/data-testid="handoff-dismiss"[^>]*&quot;width&quot;:44,&quot;height&quot;:44/);
    (seen.props.get("handoff-dismiss")!.onPress as () => void)();
    expect(onDismiss).toHaveBeenCalledOnce();
    expect(onOpen).not.toHaveBeenCalled();
    (seen.props.get("handoff-open")!.onPress as () => void)();
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it("takes no second tap while it is being dismissed", () => {
    renderToStaticMarkup(<HandoffBanner line={line} onOpen={noop} onDismiss={noop} dismissing />);
    expect(seen.props.get("handoff-dismiss")!.disabled).toBe(true);
  });
});
