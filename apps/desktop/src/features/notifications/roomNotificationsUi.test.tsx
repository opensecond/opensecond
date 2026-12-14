import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { SettingsPrivacyPane } from "@/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { WorkspaceSidebar } from "@/features/shell/WorkspaceSidebar.tsx";
import type { OpenSecondBridge, NotificationPayload } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(window, "opensecond");
});

function renderWithStore(node: React.ReactNode, customize?: (store: ReturnType<typeof createWorkspaceStore>) => void) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  customize?.(store);
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("Per-room notification UI & Settings overview", () => {
  it("opens RoomNotificationModal from WorkspaceHeader, updates live preview, validates inputs, saves, and resets", async () => {
    const { store } = renderWithStore(<WorkspaceHeader isMac={false} />);

    fireEvent.click(screen.getByTestId("room-notifications-trigger"));
    expect(screen.getByTestId("room-notification-modal")).toBeInTheDocument();
    expect(screen.getByTestId("room-notif-preview-title")).toHaveTextContent("OpenSecond");
    expect(screen.getByTestId("room-notif-preview-body")).toHaveTextContent("Build finished and ready for your review.");

    // Switch mode to Muted and pick 8 hours preset
    fireEvent.click(screen.getByRole("radio", { name: "Muted" }));
    expect(screen.getByTestId("mute-preset-1h")).toBeInTheDocument();
    expect(screen.getByTestId("mute-preset-8h")).toBeInTheDocument();
    expect(screen.getByTestId("mute-preset-24h")).toBeInTheDocument();
    expect(screen.getByTestId("mute-preset-forever")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("mute-preset-8h"));
    expect(screen.getByTestId("room-notif-preview-card")).toHaveTextContent(/Muted/i);

    // Switch back to Important only + Time-Sensitive + Silent + Room name only + Custom title
    fireEvent.click(screen.getByRole("radio", { name: "Important only" }));
    fireEvent.click(screen.getByRole("radio", { name: "Time-Sensitive" }));

    const soundTrigger = screen.getAllByRole("combobox")[0]!;
    fireEvent.click(soundTrigger);
    fireEvent.click(screen.getByRole("option", { name: "Silent" }));

    const previewTrigger = screen.getAllByRole("combobox")[1]!;
    fireEvent.click(previewTrigger);
    fireEvent.click(screen.getByRole("option", { name: /Room name only/i }));

    fireEvent.change(screen.getByLabelText("Custom title (optional)"), { target: { value: "Core Alerts" } });
    expect(screen.getByTestId("room-notif-preview-title")).toHaveTextContent("Core Alerts");
    expect(screen.getByTestId("room-notif-preview-body")).toHaveTextContent("New message");

    // Preview Hidden redacts title to OpenSecond
    fireEvent.click(screen.getAllByRole("combobox")[1]!);
    fireEvent.click(screen.getByRole("option", { name: /^Hidden/i }));
    expect(screen.getByTestId("room-notif-preview-title")).toHaveTextContent("OpenSecond");

    // Restore Room name only and configure Badge glyph + color
    fireEvent.click(screen.getAllByRole("combobox")[1]!);
    fireEvent.click(screen.getByRole("option", { name: /Room name only/i }));
    fireEvent.click(screen.getByRole("radio", { name: "Badge" }));
    fireEvent.click(screen.getByRole("button", { name: "Select glyph 🚀" }));
    fireEvent.click(screen.getByRole("button", { name: "Select color #2563EB" }));

    // Test invalid Image path blocks saving
    fireEvent.click(screen.getByRole("radio", { name: "Image" }));
    fireEvent.change(screen.getByLabelText("Relative image path"), { target: { value: "../secret.png" } });
    expect(screen.getByTestId("room-notif-save-btn")).toBeDisabled();
    expect(screen.getByText(/disallowed segments/i)).toBeInTheDocument();

    // Switch back to Badge and Save changes
    fireEvent.click(screen.getByRole("radio", { name: "Badge" }));
    const saveBtn = screen.getByTestId("room-notif-save-btn");
    expect(saveBtn).not.toBeDisabled();
    fireEvent.click(saveBtn);

    await vi.waitFor(() => {
      expect(screen.queryByTestId("room-notification-modal")).not.toBeInTheDocument();
    });

    const saved = store.getState().roomNotificationsByRoom[1];
    expect(saved).toMatchObject({
      mode: "important",
      priority: "time_sensitive",
      sound: "silent",
      preview: "room_only",
      customTitle: "Core Alerts",
      icon: { kind: "badge", glyph: "🚀", color: "#2563EB" },
    });

    // Reopen and verify Reset to defaults restores defaults
    fireEvent.click(screen.getByTestId("room-notifications-trigger"));
    fireEvent.click(screen.getByTestId("room-notif-reset-btn"));
    fireEvent.click(screen.getByTestId("room-notif-save-btn"));

    await vi.waitFor(() => {
      expect(store.getState().roomNotificationsByRoom[1]).toEqual({
        mode: "all",
        priority: "normal",
        sound: "default",
        preview: "full",
      });
    });
  });

  it("opens RoomNotificationModal outside the header's window drag region with working options and Cancel", () => {
    const { container } = renderWithStore(<WorkspaceHeader isMac />);
    const header = container.querySelector("header.eh-drag-region")!;
    fireEvent.click(screen.getByTestId("room-notifications-trigger"));

    const modal = screen.getByTestId("room-notification-modal");
    expect(header).not.toContainElement(modal);
    expect(modal.closest(".eh-drag-region")).toBeNull();
    expect(modal.closest(".eh-no-drag")?.parentElement).toBe(document.body);

    fireEvent.click(screen.getByRole("radio", { name: "Muted" }));
    expect(screen.getByRole("radio", { name: "Muted" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByTestId("room-notification-modal")).not.toBeInTheDocument();
  });

  it("renders per-room overview list in SettingsPrivacyPane with quick mute toggle and edit modal", async () => {
    const { store } = renderWithStore(<SettingsPrivacyPane />);

    expect(screen.getByTestId("settings-room-notifications-card")).toBeInTheDocument();
    expect(screen.getByTestId("room-notif-row-1")).toBeInTheDocument();
    expect(screen.getByTestId("room-notif-row-2")).toBeInTheDocument();
    expect(screen.getByTestId("room-notif-row-5")).toBeInTheDocument();

    // Quick mute room 1 -> muted for 1 hour
    fireEvent.click(screen.getByTestId("room-notif-quick-mute-1"));
    await vi.waitFor(() => {
      expect(store.getState().roomNotificationsByRoom[1]?.mode).toBe("muted");
      expect(screen.getByTestId("room-notif-quick-mute-1")).not.toBeDisabled();
    });
    expect(typeof store.getState().roomNotificationsByRoom[1]?.mutedUntil).toBe("number");

    // Quick unmute room 1 -> all messages
    fireEvent.click(screen.getByTestId("room-notif-quick-mute-1"));
    await vi.waitFor(() => {
      expect(store.getState().roomNotificationsByRoom[1]?.mode).toBe("all");
      expect(screen.getByTestId("room-notif-quick-mute-1")).not.toBeDisabled();
    });

    // Edit button opens RoomNotificationModal for room 2 ("Desktop Shell")
    fireEvent.click(screen.getByTestId("room-notif-edit-2"));
    expect(screen.getByTestId("room-notification-modal")).toBeInTheDocument();
    expect(screen.getByText("Room icon & notifications · Desktop Shell")).toBeInTheDocument();
  });

  it("dispatches customized test notification via Electron bridge and renders sidebar room icon badges and mute indicator", async () => {
    const dispatched: NotificationPayload[] = [];
    Object.defineProperty(window, "opensecond", {
      configurable: true,
      value: {
        shell: {
          notify: (payload: NotificationPayload) => {
            dispatched.push(payload);
            return Promise.resolve();
          },
          setBadge: () => Promise.resolve(),
          openExternal: () => Promise.resolve(true),
          requestMicrophone: () => Promise.resolve("granted"),
        },
      } satisfies Partial<OpenSecondBridge>,
    });

    const { store } = renderWithStore(
      <div>
        <WorkspaceSidebar isMac={false} />
        <WorkspaceHeader isMac={false} />
      </div>,
    );

    // Preview rooms show chosen geometries (2, 3, 4), a glyph badge (7) and an automatic geometry (6); a muted room says so
    act(() =>
      store.setState({
        roomNotificationsByRoom: {
          ...store.getState().roomNotificationsByRoom,
          4: { mode: "muted", priority: "passive", sound: "silent", preview: "room_only" },
        },
      }),
    );
    expect(screen.getByTestId("sidebar-room-2").querySelector("[data-shape]")).toHaveAttribute("data-shape", "orbit");
    expect(screen.getByTestId("sidebar-room-3").querySelector("[data-shape]")).toHaveAttribute("data-shape", "hex");
    expect(screen.getByTestId("sidebar-room-6").querySelector("[data-testid='room-icon-default']")).toHaveAttribute("data-shape", "quad");
    expect(screen.getAllByTestId("room-icon-badge").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByLabelText("Muted")).toBeInTheDocument();

    // Select room 2 (Important only, Time-Sensitive, Chime, orbit geometry) and click Send test inside modal
    store.getState().selectRoom(2);
    fireEvent.click(await screen.findByTestId("room-notifications-trigger"));
    fireEvent.click(screen.getByTestId("room-notif-test-btn"));

    await vi.waitFor(() => {
      expect(dispatched).toHaveLength(1);
    });
    expect(dispatched[0]).toMatchObject({
      title: "Desktop Shell",
      body: "Build finished and ready for your review.",
      deepLink: "opensecond://room/2",
      silent: false,
      urgency: "critical",
      sound: "chime",
      icon: { kind: "geometry", shape: "orbit" },
    });
  });

  it("picks a geometry and tint in the modal, previews it live, and saves it; automatic geometry stores no icon", async () => {
    const { store } = renderWithStore(<WorkspaceHeader isMac={false} />, (s) => s.getState().selectRoom(6));

    // Room 6 has no icon: the header shows its automatic geometry and opens the picker.
    expect(screen.getByTestId("room-header-icon").querySelector("[data-shape]")).toHaveAttribute("data-shape", "quad");
    fireEvent.click(screen.getByTestId("room-header-icon"));
    expect(screen.getByTestId("room-geometry-picker")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Geometry" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getAllByRole("button", { name: /^Geometry / })).toHaveLength(16);
    expect(screen.getByTestId("room-geometry-quad")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("room-notif-save-btn")).toBeDisabled();

    fireEvent.click(screen.getByTestId("room-geometry-arch"));
    fireEvent.click(screen.getByTestId("room-geometry-color-cobalt"));
    expect(screen.getByTestId("room-geometry-name")).toHaveTextContent("Arch");
    const previewMark = screen.getByTestId("room-notif-preview-card").querySelector("[data-testid='room-icon-geometry']");
    expect(previewMark).toHaveAttribute("data-shape", "arch");

    fireEvent.click(screen.getByTestId("room-notif-save-btn"));
    await vi.waitFor(() => {
      expect(store.getState().roomNotificationsByRoom[6]?.icon).toEqual({ kind: "geometry", shape: "arch", color: "#2563EB" });
      expect(screen.queryByTestId("room-notification-modal")).not.toBeInTheDocument();
    });
    expect(screen.getByTestId("room-header-icon").querySelector("[data-shape]")).toHaveAttribute("data-shape", "arch");

    // Back to the automatic geometry in its automatic hue clears the stored icon.
    fireEvent.click(screen.getByTestId("room-header-icon"));
    fireEvent.click(screen.getByTestId("room-geometry-auto"));
    fireEvent.click(screen.getByTestId("room-geometry-color-auto"));
    fireEvent.click(screen.getByTestId("room-notif-save-btn"));
    await vi.waitFor(() => {
      expect(store.getState().roomNotificationsByRoom[6]?.icon).toBeUndefined();
    });
  });

  it("opens the room icon picker from a sidebar room's context menu", () => {
    renderWithStore(<WorkspaceSidebar isMac={false} />);
    fireEvent.contextMenu(screen.getByTestId("sidebar-room-3"));
    fireEvent.click(screen.getByRole("menuitem", { name: /Room icon & notifications/ }));
    expect(screen.getByText("Room icon & notifications · Design System")).toBeInTheDocument();
    expect(screen.getByTestId("room-geometry-hex")).toHaveAttribute("aria-pressed", "true");
  });
});
