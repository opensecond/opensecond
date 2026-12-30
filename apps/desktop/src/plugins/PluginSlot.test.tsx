import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type { MessageBlock, PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { ToastProvider } from "@/design-system/index.ts";
import { getDesktopMessageBlockRenderer, MessageBlocks } from "@/features/chat/MessageBlocks.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  HOST_MESSAGE_BLOCKS_TOKEN,
  bindDesktopKernelLifecycle,
  clearDesktopRuntimeExtensions,
  createDesktopKernel,
  resetDesktopKernelForTests,
  syncDesktopRuntimeExtensions,
} from "./kernel.ts";
import { resolveDesktopKernelMessageBlockRenderer, setDesktopKernel } from "./kernelRef.ts";
import { PluginSlot } from "./PluginSlot.tsx";
import { clearPluginSlotRegistry, registerPluginSlotComponent, type PluginSlotComponentProps } from "./registry.ts";

function makePlugin(id: string, name: string, slotId: string, priority: number, enabled = true): PluginDescriptor {
  return {
    id,
    name,
    version: "0.1.0",
    description: `${name} description`,
    enabled,
    defaultEnabled: true,
    capabilities: [],
    hooks: [],
    migrations: [],
    uiSlots: [
      {
        slot: "chat.rightRail",
        slotId,
        title: name,
        priority,
      },
    ],
    routePrefix: null,
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  clearPluginSlotRegistry();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("PluginSlot", () => {
  it("renders nothing when no enabled plugin contributes a registered component to the slot", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      plugins: [makePlugin("disabled-plug", "Disabled", "rail", 10, false), makePlugin("unreg", "Unregistered", "missing", 10, true)],
    });

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" />
      </WorkspaceStoreProvider>,
    );

    expect(container.firstChild).toBeNull();
    expect(screen.queryByTestId("plugin-slot-chat.rightRail")).not.toBeInTheDocument();
  });

  it("lazily renders registered slot components in priority order and delivers plugin events", async () => {
    registerPluginSlotComponent("alpha", "a-rail", () =>
      Promise.resolve({
        default: ({ plugin, events, context }: PluginSlotComponentProps) => (
          <div data-testid={`slot-${plugin.id}`}>
            {plugin.name} ({events.length} events) room={typeof context?.roomId === "number" ? context.roomId : ""}
          </div>
        ),
      }),
    );
    registerPluginSlotComponent("beta", "b-rail", () =>
      Promise.resolve({
        default: ({ plugin, events }: PluginSlotComponentProps) => (
          <div data-testid={`slot-${plugin.id}`}>
            {plugin.name} ({events.length} events)
          </div>
        ),
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    const evt: PluginLiveEvent = {
      pluginId: "beta",
      topic: "beta.tick",
      payload: { ok: true },
      emittedAt: "2026-12-06T10:00:00.000Z",
    };
    store.setState({
      plugins: [makePlugin("alpha", "Alpha Plugin", "a-rail", 10), makePlugin("beta", "Beta Plugin", "b-rail", 50)],
    });
    store.getState().applyPluginEvent(evt);

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("slot-beta")).toBeInTheDocument();
      expect(screen.getByTestId("slot-alpha")).toBeInTheDocument();
    });

    expect(screen.getByTestId("slot-beta")).toHaveTextContent("Beta Plugin (1 events)");
    expect(screen.getByTestId("slot-alpha")).toHaveTextContent("Alpha Plugin (0 events) room=1");

    const host = screen.getByTestId("plugin-slot-chat.rightRail");
    const ids = Array.from(host.querySelectorAll("[data-testid^='slot-']")).map((el) => el.getAttribute("data-testid"));
    expect(ids).toEqual(["slot-beta", "slot-alpha"]);
  });

  it("isolates a throwing plugin in PluginErrorBoundary so siblings and host shell stay intact", async () => {
    let shouldThrow = true;

    registerPluginSlotComponent("flaky", "flaky-rail", () =>
      Promise.resolve({
        default: () => {
          if (shouldThrow) {
            throw new Error("Plugin render exploded");
          }
          return <div data-testid="slot-flaky-ok">Flaky recovered</div>;
        },
      }),
    );
    registerPluginSlotComponent("steady", "steady-rail", () =>
      Promise.resolve({
        default: () => <div data-testid="slot-steady-ok">Steady stays rendered</div>,
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      plugins: [makePlugin("flaky", "Flaky Plugin", "flaky-rail", 20), makePlugin("steady", "Steady Plugin", "steady-rail", 10)],
    });

    render(
      <WorkspaceStoreProvider value={store}>
        <div data-testid="host-shell">Host Shell Content</div>
        <PluginSlot slot="chat.rightRail" />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("plugin-slot-error-flaky-flaky-rail")).toBeInTheDocument();
      expect(screen.getByTestId("slot-steady-ok")).toBeInTheDocument();
    });
    expect(screen.getByTestId("host-shell")).toBeInTheDocument();
    expect(screen.getByText("Flaky Plugin failed to render")).toBeInTheDocument();

    shouldThrow = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => {
      expect(screen.getByTestId("slot-flaky-ok")).toBeInTheDocument();
    });
    expect(screen.queryByTestId("plugin-slot-error-flaky-flaky-rail")).not.toBeInTheDocument();
  });

  it("renders drop-in runtime extensions synced via syncDesktopRuntimeExtensions even when state.plugins is empty", async () => {
    const kernel = createDesktopKernel({ plugins: [] });
    setDesktopKernel(kernel);
    try {
      const http: HostHttpClient = {
        get: <T,>(path: string): Promise<T> => {
          if (path === "/api/plugins/runtime") {
            return Promise.resolve({
              directory: "/tmp/ext",
              extensions: [
                {
                  id: "hello-runtime",
                  name: "Hello Runtime",
                  version: "1.0.0",
                  description: "Drop-in runtime extension",
                  source: "runtime",
                  enabled: true,
                  capabilities: ["ui_slots"],
                  uiSlots: [
                    {
                      slot: "sidebar_section",
                      slotId: "hello-sidebar",
                      title: "Hello Runtime",
                      priority: 25,
                    },
                  ],
                  hasView: true,
                  healthStatus: "healthy",
                },
              ],
            } as T);
          }
          if (path === "/api/plugins/runtime/hello-runtime/view") {
            return Promise.resolve({
              id: "hello-runtime",
              title: "Hello Runtime",
              nodes: [{ kind: "notice", id: "hello-notice", tone: "success", title: "Live Drop-In", body: "Rendered without recompile." }],
            } as T);
          }
          return Promise.reject(new Error(`unexpected path: ${path}`));
        },
        post: () => Promise.reject(new Error("unexpected post")),
        put: () => Promise.reject(new Error("unexpected put")),
        patch: () => Promise.reject(new Error("unexpected patch")),
        delete: () => Promise.reject(new Error("unexpected delete")),
      };

      const synced = await syncDesktopRuntimeExtensions(kernel, http);
      expect(synced.registered).toEqual(["hello-runtime"]);

      const store = createWorkspaceStore({ demoMode: null });
      store.setState({ plugins: [] });

      render(
        <WorkspaceStoreProvider value={store}>
          <PluginSlot slot="sidebar.section" />
        </WorkspaceStoreProvider>,
      );

      await waitFor(() => {
        expect(screen.getByTestId("runtime-ext-hello-runtime")).toBeInTheDocument();
        expect(screen.getByText("Live Drop-In")).toBeInTheDocument();
        expect(screen.getByText("Rendered without recompile.")).toBeInTheDocument();
      });

      expect(clearDesktopRuntimeExtensions(kernel)).toEqual(["hello-runtime"]);
      await waitFor(() => {
        expect(screen.queryByTestId("runtime-ext-hello-runtime")).not.toBeInTheDocument();
      });
    } finally {
      setDesktopKernel(null);
    }
  });

  it("renders plugin message blocks registered via HOST_MESSAGE_BLOCKS_TOKEN and unregisters on plugin removal", () => {
    const kernel = resetDesktopKernelForTests({ plugins: [] });
    try {
      kernel.registerPlugin({
        manifest: {
          id: "demo-blocks",
          name: "Demo Blocks",
          version: "1.0.0",
          description: "Registers custom message block",
          platforms: ["desktop"],
          capabilities: ["services"],
          defaultEnabled: true,
        },
        setup(ctx) {
          ctx.requireService(HOST_MESSAGE_BLOCKS_TOKEN).register(
            "demo.card",
            (block) => {
              const typed = block as { payload?: { title?: string } };
              return <div data-testid="kernel-custom-block">{typed.payload?.title ?? "missing"}</div>;
            },
            "demo-blocks",
          );
        },
      });

      const store = createWorkspaceStore({ demoMode: null });
      const blocks = [{ kind: "demo.card", payload: { title: "From Kernel Registry" } }] as unknown as MessageBlock[];
      const { rerender } = render(
        <WorkspaceStoreProvider value={store}>
          <MessageBlocks blocks={blocks} roomId={1} onNavigate={vi.fn()} onOpenExternal={vi.fn()} />
        </WorkspaceStoreProvider>,
      );

      expect(screen.getByTestId("kernel-custom-block")).toHaveTextContent("From Kernel Registry");

      expect(kernel.unregisterPlugin("demo-blocks")).toBe(true);
      rerender(
        <WorkspaceStoreProvider value={store}>
          <MessageBlocks blocks={blocks} roomId={1} onNavigate={vi.fn()} onOpenExternal={vi.fn()} />
        </WorkspaceStoreProvider>,
      );
      expect(screen.queryByTestId("kernel-custom-block")).not.toBeInTheDocument();

      // Fault isolation: throwing renderers and invalid non-ReactNode returns must not crash MessageBlocks.
      kernel.requireService(HOST_MESSAGE_BLOCKS_TOKEN).register(
        "demo.throws",
        () => {
          throw new Error("boom");
        },
        "demo-faulty",
      );
      kernel.requireService(HOST_MESSAGE_BLOCKS_TOKEN).register("demo.bad_obj", () => ({ notReactNode: true }), "demo-faulty");
      const faultyBlocks = [
        { kind: "demo.throws", payload: {} },
        { kind: "demo.bad_obj", payload: {} },
      ] as unknown as MessageBlock[];
      rerender(
        <WorkspaceStoreProvider value={store}>
          <MessageBlocks blocks={faultyBlocks} roomId={1} onNavigate={vi.fn()} onOpenExternal={vi.fn()} />
        </WorkspaceStoreProvider>,
      );
      expect(screen.getByTestId("message-blocks")).toBeInTheDocument();

      // Replacing active kernel clears the stale resolver; bindDesktopKernelLifecycle restores it.
      setDesktopKernel(createDesktopKernel({ plugins: [] }));
      expect(resolveDesktopKernelMessageBlockRenderer("demo.throws")).toBeUndefined();
      const unbind = bindDesktopKernelLifecycle(store, { emitBoot: false });
      try {
        expect(resolveDesktopKernelMessageBlockRenderer("demo.throws")).toBeTypeOf("function");
      } finally {
        unbind();
      }
    } finally {
      setDesktopKernel(null);
    }
  });

  it("registers onboarding message block kinds outside the core switch and renders them cleanly", () => {
    const onboardingKinds = ["first_steps", "connect_apps", "agents_intro", "memory_intro", "hosting_choices", "phone_pair_qr"] as const;

    for (const kind of onboardingKinds) {
      expect(getDesktopMessageBlockRenderer(kind)).toBeTypeOf("function");
    }

    const blocks: MessageBlock[] = [
      {
        kind: "first_steps",
        payload: {
          completed: false,
          dismissed: false,
          doneCount: 0,
          nextStepId: null,
          requiredDoneCount: 0,
          requiredTotalCount: 7,
          stage: "new",
          steps: [],
          totalCount: 9,
        },
      },
      {
        kind: "connect_apps",
        payload: {
          browseRoute: "/connections",
          catalogTotalCount: 10,
          connectedCount: 1,
          featured: [],
        },
      },
      {
        kind: "agents_intro",
        payload: {
          acknowledged: false,
          customAgentsCount: 0,
          examples: [],
          highlights: [],
        },
      },
      {
        kind: "memory_intro",
        payload: {
          acknowledged: false,
          factsCount: 0,
          layers: [],
          rulesCount: 0,
        },
      },
      {
        kind: "hosting_choices",
        payload: {
          currentMode: "local",
          options: [],
          pairedDevicesCount: 1,
          pairedMachinesCount: 1,
          remoteReachable: false,
          workspaceRole: "primary",
        },
      },
      {
        kind: "phone_pair_qr",
        payload: {
          code: "ABCD-EFGH",
          expiresAt: null,
          link: null,
          mobilePaired: false,
          note: "Scan to pair.",
        },
      },
    ];

    const store = createWorkspaceStore({ demoMode: null });
    render(
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageBlocks blocks={blocks} roomId={1} onNavigate={vi.fn()} onOpenExternal={vi.fn()} />
        </WorkspaceStoreProvider>
      </ToastProvider>,
    );

    expect(screen.getByTestId("message-block-first-steps")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-connect-apps")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-agents-intro")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-memory-intro")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-hosting-choices")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-phone-pair-qr")).toBeInTheDocument();
  });
});
