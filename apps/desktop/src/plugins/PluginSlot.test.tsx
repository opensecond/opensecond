import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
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
});
