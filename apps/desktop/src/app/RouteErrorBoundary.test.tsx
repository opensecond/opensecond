import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
// Loaded up front: the Devices route renders this large page lazily, and importing it inside a timed findBy is what ran out of time.
import "@/features/settings/SettingsPage.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { RouteErrorBoundary } from "./RouteErrorBoundary.tsx";
import { WorkspaceShell } from "./WorkspaceShell.tsx";

let shouldThrowHuts = true;

vi.mock("@/features/huts/HutsPage.tsx", () => ({
  HutsPage: function MockHutsPage() {
    if (shouldThrowHuts) {
      throw new Error("Simulated Huts render failure");
    }
    return <div data-testid="mock-huts-recovered">Recovered Huts</div>;
  },
}));

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  shouldThrowHuts = true;
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("RouteErrorBoundary", () => {
  it("catches a child render error and recovers when clicking Try again", () => {
    let shouldThrow = true;
    function FlakyView() {
      if (shouldThrow) {
        throw new Error("Boom during render");
      }
      return <div data-testid="recovered-child">All good</div>;
    }

    render(
      <ThemeProvider>
        <RouteErrorBoundary routeLabel="Huts & Machines" onBackToMain={vi.fn()}>
          <FlakyView />
        </RouteErrorBoundary>
      </ThemeProvider>,
    );

    const alert = screen.getByTestId("route-error-boundary");
    expect(alert).toHaveAttribute("role", "alert");
    expect(screen.getByText("Couldn't display Huts & Machines")).toBeInTheDocument();
    expect(screen.getByText("Boom during render")).toBeInTheDocument();

    shouldThrow = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByTestId("recovered-child")).toBeInTheDocument();
    expect(screen.queryByTestId("route-error-boundary")).not.toBeInTheDocument();
  });

  it("invokes onBackToMain and clears error state when clicking Back to Main", () => {
    const onBackToMain = vi.fn();
    function ThrowingView(): never {
      throw new Error("Missing field");
    }

    render(
      <ThemeProvider>
        <RouteErrorBoundary routeLabel="Huts & Machines" onBackToMain={onBackToMain}>
          <ThrowingView />
        </RouteErrorBoundary>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Back to Main" }));
    expect(onBackToMain).toHaveBeenCalledTimes(1);
  });

  it("isolates route crashes inside WorkspaceShell and recovers on sidebar navigation, Back to Main, and Try again", async () => {
    const store = createWorkspaceStore({ demoMode: null });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <WorkspaceShell
              isMac={false}
              onStartHut={() => Promise.reject(new Error("unused"))}
              onStopHut={() => Promise.reject(new Error("unused"))}
              onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
              onSaveSession={() => Promise.resolve()}
              onOpenExternal={vi.fn()}
              onSyncServerTheme={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    act(() => store.getState().navigate({ kind: "machines" }));

    expect(await screen.findByTestId("route-error-boundary")).toBeInTheDocument();
    expect(screen.getByText("Couldn't display Devices")).toBeInTheDocument();
    expect(screen.getByText("Simulated Huts render failure")).toBeInTheDocument();
    expect(screen.getByTestId("workspace-sidebar")).toBeInTheDocument();

    // Clicking another sidebar item immediately resets the keyed boundary.
    fireEvent.click(screen.getByTestId("sidebar-nav-connections"));
    expect(store.getState().route).toEqual({ kind: "connections" });
    await waitFor(() => expect(screen.queryByTestId("route-error-boundary")).not.toBeInTheDocument());

    // Back to Main recovers to room 1.
    act(() => store.getState().navigate({ kind: "machines" }));
    expect(await screen.findByTestId("route-error-boundary")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Back to Main" }));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    expect(screen.queryByTestId("route-error-boundary")).not.toBeInTheDocument();

    // Try again remounts the current route once the error clears.
    act(() => store.getState().navigate({ kind: "machines" }));
    expect(await screen.findByTestId("route-error-boundary")).toBeInTheDocument();
    shouldThrowHuts = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByTestId("mock-huts-recovered")).toBeInTheDocument();
    expect(screen.queryByTestId("route-error-boundary")).not.toBeInTheDocument();
  });
});
