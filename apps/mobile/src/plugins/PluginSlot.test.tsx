import { createClientKernel, type ClientPlugin } from "@opensecond/client-kernel";
import { createRequire } from "node:module";
import { createElement, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLogSink, type LogSink } from "@/log";
import type { MobilePluginRouteComponentProps, MobilePluginSlotComponentProps } from "./tokens";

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

const { browserPlugin } = await import("./browser");
const { chatPlugin } = await import("./chat");
const { cloudVmPlugin } = await import("./cloud-vm");
const { diaryPlugin } = await import("./diary");
const { BUILT_IN_MOBILE_PLUGINS, createMobileKernel } = await import("./kernel");
const { opsPlugin } = await import("./ops");
const { PluginErrorBoundary } = await import("./PluginErrorBoundary");
const { PluginRouteScreen } = await import("./PluginRouteScreen");
const { PluginSlot } = await import("./PluginSlot");
const { settingsPlugin } = await import("./settings");

const stripComments = (html: string): string => html.replace(/<!--[\s\S]*?-->/g, "");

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

  it("omits the outer wrapper when bare is true and returns empty markup when no entries exist", async () => {
    const emptyKernel = createClientKernel({ platform: "mobile" });
    expect(reactDomServer.renderToStaticMarkup(<PluginSlot kernel={emptyKernel} slot="right_rail" bare />)).toBe("");

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin(
      makeSlotPlugin("first", "First", "first-rail", 20, async () => ({
        default: () => <div data-testid="slot-first">First</div>,
      })),
    );
    kernel.registerPlugin(
      makeSlotPlugin("second", "Second", "second-rail", 10, async () => ({
        default: () => <div data-testid="slot-second">Second</div>,
      })),
    );

    const html = await renderAsync(<PluginSlot kernel={kernel} slot="right_rail" bare />);
    expect(html).not.toContain('data-testid="plugin-slot-right_rail"');
    expect([...html.matchAll(/data-testid="slot-([^"]+)"/g)].map((m) => m[1])).toEqual(["first", "second"]);
  });

  it("renders empty markup with zero errors when proactive and health extensions are omitted or unregistered", async () => {
    const strippedKernel = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== "proactive" && p.manifest.id !== "health"),
    });
    const unregisteredKernel = createMobileKernel();
    unregisteredKernel.unregisterPlugin("proactive");
    unregisteredKernel.unregisterPlugin("health");

    for (const kernel of [strippedKernel, unregisteredKernel]) {
      const errors: unknown[] = [];
      const connectionsBare = await renderAsync(
        <PluginSlot slot="settings_panel" kernel={kernel} context={{ group: "connections" }} bare />,
        (err) => errors.push(err),
      );
      const devicesBare = await renderAsync(
        <PluginSlot slot="settings_panel" kernel={kernel} context={{ group: "devices", sectionRow: true }} bare />,
        (err) => errors.push(err),
      );
      const connectionsWrapped = await renderAsync(
        <PluginSlot slot="settings_panel" kernel={kernel} context={{ group: "connections" }} />,
        (err) => errors.push(err),
      );
      expect(stripComments(connectionsBare)).toBe("");
      expect(stripComments(devicesBare)).toBe("");
      expect(stripComments(connectionsWrapped)).toBe('<div data-testid="plugin-slot-settings_panel"></div>');
      expect(errors).toEqual([]);
      expect(logged).toEqual([]);
    }
  });

  it("renders empty markup with zero errors when ops, tasks, and cloud-vm extensions are omitted or unregistered", async () => {
    const strippedKernel = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== "ops" && p.manifest.id !== "tasks" && p.manifest.id !== "cloud-vm"),
    });
    const unregisteredKernel = createMobileKernel();
    unregisteredKernel.unregisterPlugin("ops");
    unregisteredKernel.unregisterPlugin("tasks");
    unregisteredKernel.unregisterPlugin("cloud-vm");

    for (const kernel of [strippedKernel, unregisteredKernel]) {
      const errors: unknown[] = [];
      const opsHtml = await renderAsync(<PluginSlot slot="chat_message_action" kernel={kernel} />, (err) => errors.push(err));
      const cloudVmHtml = await renderAsync(<PluginSlot slot="right_rail" kernel={kernel} />, (err) => errors.push(err));
      expect(stripComments(opsHtml)).toBe("");
      expect(stripComments(cloudVmHtml)).toBe("");
      expect(errors).toEqual([]);
      expect(logged).toEqual([]);
    }
  });

  it("guards diary, ops, cloud-vm, and browser slot loaders without importing native screens when context is absent", async () => {
    const cases = [
      { id: "diary", slot: "sidebar_section", plugins: [settingsPlugin, diaryPlugin] },
      { id: "ops", slot: "chat_message_action", plugins: [settingsPlugin, chatPlugin, opsPlugin] },
      { id: "cloud-vm", slot: "right_rail", plugins: [settingsPlugin, cloudVmPlugin] },
      { id: "browser", slot: "chat_header_action", plugins: [settingsPlugin, chatPlugin, browserPlugin] },
    ] as const;

    for (const { id, slot, plugins } of cases) {
      const kernel = createMobileKernel({ plugins });
      const errors: unknown[] = [];
      const mounted = await renderAsync(<PluginSlot slot={slot} kernel={kernel} bare />, (err) => errors.push(err));
      expect(stripComments(mounted), id).toBe("");
      expect(errors, id).toEqual([]);

      expect(kernel.unregisterPlugin(id)).toBe(true);
      const removed = await renderAsync(<PluginSlot slot={slot} kernel={kernel} bare />, (err) => errors.push(err));
      expect(stripComments(removed), `${id} removed`).toBe("");
      expect(errors, `${id} removed`).toEqual([]);
      expect(logged, id).toEqual([]);
    }
  });
});

describe("PluginRouteScreen", () => {
  it("renders a calm unavailable state when an extension route is omitted or unregistered", () => {
    const strippedKernel = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== "proactive" && p.manifest.id !== "health"),
    });
    const html = reactDomServer.renderToStaticMarkup(<PluginRouteScreen routeId="proactive.page" kernel={strippedKernel} />);
    expect(html).toContain('data-testid="plugin-route-unavailable-proactive.page"');
    expect(html).toContain('role="summary"');
    expect(html).toContain("proactive.page is unavailable");
    expect(html).toContain("No enabled extension currently provides this screen.");

    const custom = reactDomServer.renderToStaticMarkup(
      <PluginRouteScreen routeId="proactive.page" kernel={strippedKernel} fallbackTitle="Custom unavailable" />,
    );
    expect(custom).toContain("Custom unavailable");
  });

  it("renders calm unavailable fallbacks when diary, cloud-vm, or browser are omitted or unregistered", () => {
    const cases = [
      { pluginId: "diary", routeId: "Diary", fallbackTitle: "Diary is unavailable" },
      { pluginId: "diary", routeId: "QuickNote", fallbackTitle: "Quick note is unavailable" },
      { pluginId: "cloud-vm", routeId: "LiveScreen", fallbackTitle: "Live screen is unavailable" },
      { pluginId: "browser", routeId: "Browser", fallbackTitle: "Browser is unavailable" },
    ] as const;

    for (const { pluginId, routeId, fallbackTitle } of cases) {
      const omitted = createMobileKernel({
        plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== pluginId),
      });
      const unregistered = createMobileKernel();
      expect(unregistered.unregisterPlugin(pluginId)).toBe(true);

      for (const kernel of [omitted, unregistered]) {
        const html = reactDomServer.renderToStaticMarkup(
          <PluginRouteScreen routeId={routeId} kernel={kernel} fallbackTitle={fallbackTitle} />,
        );
        expect(html, `${pluginId}:${routeId}`).toContain(`data-testid="plugin-route-unavailable-${routeId}"`);
        expect(html, `${pluginId}:${routeId}`).toContain('role="summary"');
        expect(html, `${pluginId}:${routeId}`).toContain(fallbackTitle);
        expect(html, `${pluginId}:${routeId}`).toContain("No enabled extension currently provides this screen.");
      }
    }
  });

  it("guards Diary, QuickNote, LiveScreen, and Browser route loaders without importing native screens when navigation/route are absent", async () => {
    const kernel = createMobileKernel();
    for (const routeId of ["Diary", "QuickNote", "LiveScreen", "Browser"] as const) {
      const errors: unknown[] = [];
      const html = await renderAsync(<PluginRouteScreen routeId={routeId} kernel={kernel} />, (err) => errors.push(err));
      expect(stripComments(html), routeId).toBe("");
      expect(errors, routeId).toEqual([]);
    }
    expect(logged).toEqual([]);
  });

  it("lazily mounts a registered route, reacts to disable/unregister, and isolates route errors", async () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const received: { pluginId: string; routeId: string; tab?: unknown }[] = [];

    kernel.registerPlugin({
      manifest: {
        id: "demo-ext",
        name: "Demo Extension",
        version: "0.1.0",
        description: "Demo route plugin",
        platforms: ["mobile"],
        capabilities: ["routes"],
        routes: [{ routeId: "Demo", title: "Demo Screen", presentation: "screen" }],
      },
      setup(ctx) {
        ctx.addDisposable(
          ctx.registerRoute<React.ComponentType<MobilePluginRouteComponentProps>>("Demo", async () => ({
            default: ({ pluginId, declaration, params, kernel: ctxKernel }) => {
              received.push({ pluginId, routeId: declaration.routeId, tab: params?.tab });
              return (
                <div data-testid="demo-route">
                  {declaration.title}:{String(params?.tab)}:{String(ctxKernel === kernel)}
                </div>
              );
            },
          })),
        );
      },
    });

    const mounted = await renderAsync(<PluginRouteScreen routeId="Demo" kernel={kernel} params={{ tab: "overview" }} />);
    expect(mounted).toContain('data-testid="demo-route"');
    expect(stripComments(mounted)).toContain("Demo Screen:overview:true");
    expect(received).toEqual([{ pluginId: "demo-ext", routeId: "Demo", tab: "overview" }]);

    kernel.disablePlugin("demo-ext");
    const disabled = reactDomServer.renderToStaticMarkup(<PluginRouteScreen routeId="Demo" kernel={kernel} />);
    expect(disabled).toContain('data-testid="plugin-route-unavailable-Demo"');

    kernel.enablePlugin("demo-ext");
    expect(kernel.unregisterPlugin("demo-ext")).toBe(true);
    const unregistered = reactDomServer.renderToStaticMarkup(<PluginRouteScreen routeId="Demo" kernel={kernel} />);
    expect(unregistered).toContain('data-testid="plugin-route-unavailable-Demo"');

    const errors: unknown[] = [];
    const crashKernel = createClientKernel({ platform: "mobile" });
    crashKernel.registerPlugin({
      manifest: {
        id: "crash-ext",
        name: "Crash Extension",
        version: "0.1.0",
        description: "Throws during route render",
        platforms: ["mobile"],
        capabilities: ["routes"],
        routes: [{ routeId: "Crash", title: "Crash", presentation: "screen" }],
      },
      setup(ctx) {
        ctx.addDisposable(
          ctx.registerRoute("Crash", async () => ({
            default: () => {
              throw new Error("route exploded");
            },
          })),
        );
      },
    });

    const crashed = await renderAsync(
      <div>
        <div data-testid="host-shell">Host Shell</div>
        <PluginRouteScreen routeId="Crash" kernel={crashKernel} />
      </div>,
      (err) => errors.push(err),
    );
    expect(crashed).toContain('data-testid="host-shell"');
    expect(errors.length).toBeGreaterThanOrEqual(1);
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
