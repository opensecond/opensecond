import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { WorkspaceHeader, type WorkspaceHeaderProps } from "./WorkspaceHeader.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function renderHeader(props: Partial<WorkspaceHeaderProps> = {}, customize?: (store: ReturnType<typeof createWorkspaceStore>) => void) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  customize?.(store);
  const result = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkspaceHeader isMac={false} {...props} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { store, ...result };
}

describe("WorkspaceHeader calm channel layout", () => {
  it("shows channel title and roster on the left and only actions menu and right-sidebar toggle on the right", () => {
    renderHeader({}, (store) => store.getState().selectRoom(3));

    const header = screen.getByRole("banner");
    expect(within(header).getByRole("heading", { name: "Design System" })).toBeInTheDocument();
    expect(within(header).getByTestId("room-roster-pill")).toBeInTheDocument();

    const actions = screen.getByTestId("workspace-header-actions");
    const buttons = within(actions).getAllByRole("button");
    expect(buttons.map((b) => b.getAttribute("data-testid"))).toEqual(["room-actions-trigger", "room-right-sidebar-toggle"]);

    expect(screen.queryByTestId("titlebar-spotlight-trigger")).not.toBeInTheDocument();
    expect(screen.queryByTestId("room-star-toggle")).not.toBeInTheDocument();
    expect(screen.queryByTestId("room-notifications-trigger")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Theme & appearance" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Channel card & links" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /focus/i })).not.toBeInTheDocument();
  });

  it("exposes Star / Unstar, Notifications, Run on device, Node card & links, and theme toggle in the actions menu", () => {
    const { store } = renderHeader({}, (s) => s.getState().selectRoom(3));

    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Star" }));
    expect(store.getState().state?.starred).toContain(3);

    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Unstar" }));
    expect(store.getState().state?.starred).not.toContain(3);

    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /Notifications/ }));
    expect(screen.getByTestId("room-notification-modal")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /Run on device/ }));
    expect(store.getState().taskLauncher).toEqual({ mode: "run" });

    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Node card & links" }));
    expect(store.getState().route).toEqual({ kind: "nodeDetails", roomId: 3 });

    act(() => store.getState().selectRoom(3));
    const before = document.documentElement.getAttribute("data-scheme");
    const target = before === "dark" ? "light" : "dark";
    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: `Switch to ${target} theme` }));
    expect(document.documentElement.getAttribute("data-scheme")).toBe(target);
  });

  it("shows Linux Electron window controls only when not hidden", () => {
    const linuxPlatform = { isElectron: true, platform: "linux" as const, arch: "x64", appVersion: "0.1.0", isMaximized: false };
    const { rerender, store } = renderHeader({ platform: linuxPlatform, hideWindowControls: false });

    const actions = screen.getByTestId("workspace-header-actions");
    expect(within(actions).getByRole("button", { name: "Minimize window" })).toBeInTheDocument();
    expect(within(actions).getByRole("button", { name: "Maximize window" })).toBeInTheDocument();
    expect(within(actions).getByRole("button", { name: "Close window" })).toBeInTheDocument();

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <WorkspaceHeader isMac={false} platform={linuxPlatform} hideWindowControls />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByRole("button", { name: "Minimize window" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Maximize window" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Close window" })).not.toBeInTheDocument();
  });
});
