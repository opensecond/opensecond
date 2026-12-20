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

  it("exposes Star / Unstar, Notifications, Run on device, and Node card & links in the actions menu", () => {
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

    // Morning / Evening moved out of the menu to the header's own switch.
    act(() => store.getState().selectRoom(3));
    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    expect(screen.queryByRole("menuitem", { name: /theme|Morning|Evening/ })).not.toBeInTheDocument();
  });

  it("keeps one crisp Morning / Evening switch beside the actions, on every page, and remembers the pick", () => {
    const { store } = renderHeader({}, (s) => s.getState().selectRoom(3));
    const actions = screen.getByTestId("workspace-header-actions");
    const toggle = within(actions).getByRole("switch", { name: "Evening" });
    expect(toggle).toBe(screen.getByTestId("header-theme-toggle"));
    // It sits first, before the actions menu and the sidebar toggle, and adds no other control.
    expect(
      within(actions)
        .getAllByRole("button")
        .map((b) => b.getAttribute("data-testid")),
    ).toEqual(["room-actions-trigger", "room-right-sidebar-toggle"]);
    expect(Boolean(toggle.compareDocumentPosition(screen.getByTestId("room-actions-trigger")) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(
      true,
    );

    // The test system prefers dark, so it opens in the Evening.
    expect(document.documentElement.getAttribute("data-scheme")).toBe("dark");
    expect(toggle).toHaveAttribute("aria-checked", "true");

    fireEvent.click(toggle);
    expect(document.documentElement.getAttribute("data-scheme")).toBe("light");
    expect(screen.getByRole("switch", { name: "Evening" })).toHaveAttribute("aria-checked", "false");
    expect(document.documentElement.style.getPropertyValue("--eh-bg")).toBe("#FFFFFF");
    expect(document.documentElement.style.getPropertyValue("--eh-sidebar-bg")).toBe("#FBF8F2");
    expect(localStorage.getItem("opensecond:appearance")).toBe("light");

    fireEvent.click(screen.getByRole("switch", { name: "Evening" }));
    expect(document.documentElement.getAttribute("data-scheme")).toBe("dark");
    expect(document.documentElement.style.getPropertyValue("--eh-bg")).toBe("#121110");
    expect(localStorage.getItem("opensecond:appearance")).toBe("dark");

    // Away from a room the calm header keeps only the switch.
    act(() => store.getState().navigate({ kind: "projects" }));
    expect(within(screen.getByTestId("workspace-header-actions")).getByRole("switch", { name: "Evening" })).toBeInTheDocument();
    expect(within(screen.getByTestId("workspace-header-actions")).queryAllByRole("button")).toHaveLength(0);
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
