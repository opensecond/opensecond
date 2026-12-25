import { createClientKernel, type ClientPlugin } from "@opensecond/client-kernel";
import { createRequire } from "node:module";
import { createElement, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLogSink, type LogSink } from "@/log";
import type { MobilePluginSlotComponentProps } from "./tokens";

type MockProps = {
  children?: ReactNode;
  testID?: string;
  accessibilityRole?: string;
  accessibilityLabel?: string;
  onPress?: () => void;
} & Record<string, unknown>;

const pressHandlers = new Map<string, () => void>();

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(styles: T) => styles },
  View: ({ children, testID, accessibilityRole }: MockProps) => (
    <div data-testid={testID} role={accessibilityRole}>
      {children}
    </div>
  ),
  Text: ({ children, testID }: MockProps) => <span data-testid={testID}>{children}</span>,
  Pressable: ({ children, testID, accessibilityRole, accessibilityLabel, onPress }: MockProps) => {
    if (testID && onPress) pressHandlers.set(testID, onPress);
    return (
      <button type="button" data-testid={testID} role={accessibilityRole} aria-label={accessibilityLabel}>
        {children}
      </button>
    );
  },
}));

const reactDomServer = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
  renderToReadableStream: (
    element: ReactElement,
    options?: { onError?: (error: unknown) => string | void },
  ) => Promise<ReadableStream<Uint8Array> & { allReady: Promise<void> }>;
};

const { PluginErrorBoundary } = await import("./PluginErrorBoundary");
const { PluginSlot } = await import("./PluginSlot");

async function renderAsync(element: ReactElement, onError?: (error: unknown) => void): Promise<string> {
  const stream = await reactDomServer.renderToReadableStream(element, {
    onError: (error) => {
      onError?.(error);
    },
  });
  await stream.allReady;
  return await new Response(stream).text();
}

function makeSlotPlugin(
  id: string,
  name: string,
  slotId: string,
  priority: number,
  loader: () => Promise<{ default: React.ComponentType<MobilePluginSlotComponentProps> }>,
): ClientPlugin {
  return {
    manifest: {
      id,
      name,
      version: "0.1.0",
      description: `${name} plugin`,
      platforms: ["mobile"],
      capabilities: ["ui_slots"],
      uiSlots: [{ slot: "right_rail", slotId, title: name, priority }],
    },
    setup(ctx) {
      ctx.registerSlot(slotId, loader);
    },
  };
}

let prevLogSink: LogSink | null = null;
const logged: { where: string; cause: unknown }[] = [];

beforeEach(() => {
  pressHandlers.clear();
  logged.length = 0;
  prevLogSink = setLogSink((where, cause) => {
    logged.push({ where, cause });
  });
});

afterEach(() => {
  if (prevLogSink) {
    setLogSink(prevLogSink);
    prevLogSink = null;
  }
});

describe("PluginSlot", () => {
  it("renders nothing when no enabled plugin registers a component for the slot", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin(
      makeSlotPlugin("alpha", "Alpha", "alpha-rail", 10, async () => ({
        default: () => <div data-testid="slot-alpha">Alpha</div>,
      })),
    );
    kernel.disablePlugin("alpha");

    const html = reactDomServer.renderToStaticMarkup(<PluginSlot kernel={kernel} slot="right_rail" />);
    expect(html).toBe("");
  });

  it("lazily renders slot entries in descending priority order and tie-breaks by registration order", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const receivedProps: { id: string; roomId: unknown; hasKernel: boolean; slotId: string }[] = [];

    const makeLoader = (label: string) => async () => ({
      default: ({ pluginId, declaration, kernel: ctxKernel, context }: MobilePluginSlotComponentProps) => {
        receivedProps.push({
          id: pluginId,
          roomId: context?.roomId,
          hasKernel: ctxKernel === kernel,
          slotId: declaration.slotId,
        });
        return (
          <div data-testid={`slot-${pluginId}`}>
            {label}:{declaration.slotId}
          </div>
        );
      },
    });

    kernel.registerPlugin(makeSlotPlugin("low", "Low", "low-rail", 10, makeLoader("Low")));
    kernel.registerPlugin(makeSlotPlugin("high-a", "High A", "high-a-rail", 50, makeLoader("High A")));
    kernel.registerPlugin(makeSlotPlugin("high-b", "High B", "high-b-rail", 50, makeLoader("High B")));

    const html = await renderAsync(<PluginSlot kernel={kernel} slot="right_rail" context={{ roomId: 42 }} />);
    expect(html).toContain('data-testid="plugin-slot-right_rail"');

    const ids = [...html.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1]);
    expect(ids).toEqual(["high-a", "high-b", "low"]);
    expect(receivedProps).toEqual([
      { id: "high-a", roomId: 42, hasKernel: true, slotId: "high-a-rail" },
      { id: "high-b", roomId: 42, hasKernel: true, slotId: "high-b-rail" },
      { id: "low", roomId: 42, hasKernel: true, slotId: "low-rail" },
    ]);
  });

  it("reacts to kernel enable/disable toggles and dynamic slot registration via useSyncExternalStore", async () => {
    const base = createClientKernel({ platform: "mobile" });
    const subscribeSpy = vi.spyOn(base, "subscribe");
    const getVersionSpy = vi.spyOn(base, "getVersion");

    base.registerPlugin(
      makeSlotPlugin("first", "First", "first-rail", 50, async () => ({
        default: () => <div data-testid="slot-first">First</div>,
      })),
    );
    base.registerPlugin(
      makeSlotPlugin("second", "Second", "second-rail", 20, async () => ({
        default: () => <div data-testid="slot-second">Second</div>,
      })),
    );

    const initial = await renderAsync(<PluginSlot kernel={base} slot="right_rail" />);
    expect(getVersionSpy).toHaveBeenCalled();
    expect([...initial.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1])).toEqual(["first", "second"]);

    base.disablePlugin("first");
    const disabled = await renderAsync(<PluginSlot kernel={base} slot="right_rail" />);
    expect([...disabled.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1])).toEqual(["second"]);

    base.enablePlugin("first");
    const reenabled = await renderAsync(<PluginSlot kernel={base} slot="right_rail" />);
    expect([...reenabled.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1])).toEqual(["first", "second"]);

    base.unregisterSlot("second", "second-rail");
    const unregistered = await renderAsync(<PluginSlot kernel={base} slot="right_rail" />);
    expect([...unregistered.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1])).toEqual(["first"]);

    expect(subscribeSpy).toHaveBeenCalledTimes(0);
  });

  it("isolates a throwing plugin and a rejecting loader so sibling plugins and host shell keep rendering", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const errors: unknown[] = [];

    kernel.registerPlugin(
      makeSlotPlugin("throwing", "Throwing", "throw-rail", 30, async () => ({
        default: () => {
          throw new Error("render exploded");
        },
      })),
    );
    kernel.registerPlugin(
      makeSlotPlugin("rejecting", "Rejecting", "reject-rail", 20, async () => {
        throw new Error("loader exploded");
      }),
    );
    kernel.registerPlugin(
      makeSlotPlugin("healthy", "Healthy", "healthy-rail", 10, async () => ({
        default: () => <div data-testid="slot-healthy">Healthy sibling</div>,
      })),
    );

    const html = await renderAsync(
      <div>
        <div data-testid="host-shell">Host Shell</div>
        <PluginSlot kernel={kernel} slot="right_rail" fallback={<span data-testid="slot-fallback">fallback</span>} />
      </div>,
      (err) => {
        errors.push(err);
      },
    );

    expect(html).toContain('data-testid="host-shell"');
    expect(html).toContain('data-testid="slot-healthy"');
    expect(html).toContain("Healthy sibling");
    expect(errors.length).toBeGreaterThanOrEqual(2);
  });
});

describe("PluginErrorBoundary", () => {
  it("renders children when healthy and exposes derived error state with block and inline fallbacks", () => {
    const healthy = reactDomServer.renderToStaticMarkup(
      <PluginErrorBoundary pluginId="demo" pluginName="Demo" slotId="demo-slot">
        <div data-testid="child-ok">OK</div>
      </PluginErrorBoundary>,
    );
    expect(healthy).toContain('data-testid="child-ok"');

    const error = new Error("widget crashed");
    expect(PluginErrorBoundary.getDerivedStateFromError(error)).toEqual({ error });

    const onError = vi.fn();
    const blockBoundary = new PluginErrorBoundary({
      pluginId: "demo",
      pluginName: "Demo",
      slotId: "demo-slot",
      onError,
      children: createElement("div", { "data-testid": "recovered" }, "Recovered"),
    });
    blockBoundary.componentDidCatch(error, { componentStack: "in Demo" });
    expect(logged).toEqual([{ where: "plugin:demo:demo-slot", cause: error }]);
    expect(onError).toHaveBeenCalledWith(error, { componentStack: "in Demo" });

    blockBoundary.state = { error, retryCount: 0 };
    const blockHtml = reactDomServer.renderToStaticMarkup(blockBoundary.render() as ReactElement);
    expect(blockHtml).toContain('data-testid="plugin-slot-error-demo-demo-slot"');
    expect(blockHtml).toContain('role="alert"');
    expect(blockHtml).toContain("Demo failed to render");
    expect(blockHtml).toContain("widget crashed");
    expect(blockHtml).toContain('data-testid="plugin-slot-retry-demo-demo-slot"');

    const setStateSpy = vi.spyOn(blockBoundary, "setState").mockImplementation((updater) => {
      const next = typeof updater === "function" ? updater(blockBoundary.state, blockBoundary.props) : updater;
      blockBoundary.state = { ...blockBoundary.state, ...next };
    });
    pressHandlers.get("plugin-slot-retry-demo-demo-slot")?.();
    expect(setStateSpy).toHaveBeenCalledOnce();
    expect(blockBoundary.state).toEqual({ error: null, retryCount: 1 });

    const recoveredHtml = reactDomServer.renderToStaticMarkup(blockBoundary.render() as ReactElement);
    expect(recoveredHtml).toContain('data-testid="recovered"');

    const inlineBoundary = new PluginErrorBoundary({
      pluginId: "mini",
      pluginName: "Mini",
      slotId: "mini-slot",
      inline: true,
      children: null,
    });
    inlineBoundary.state = { error: new Error(""), retryCount: 0 };
    const inlineHtml = reactDomServer.renderToStaticMarkup(inlineBoundary.render() as ReactElement);
    expect(inlineHtml).toContain('data-testid="plugin-slot-error-mini-mini-slot"');
    expect(inlineHtml).toContain("Mini error");
    expect(inlineHtml).toContain('data-testid="plugin-slot-retry-mini-mini-slot"');
  });
});
