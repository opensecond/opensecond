import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondState, RoomNotificationPage, RoomNotificationPatch } from "@/api";
import { NotificationsSettingsScreen } from "./NotificationsSettingsScreen";
import { RoomNotificationsScreen, draftFromPrefs, resolveDraftPrefs } from "./RoomNotificationsScreen";
import { buildRoomNotificationPatch, normalizeRoomNotificationPrefs } from "./model";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const captured = vi.hoisted(() => ({
  buttons: [] as { label: string; onPress?: () => void; disabled?: boolean }[],
  pressables: [] as { accessibilityLabel?: string; onPress?: () => void }[],
  headerOptions: null as Record<string, unknown> | null,
  navigate: vi.fn(),
  mutate: vi.fn(),
  roomPrefsPage: undefined as RoomNotificationPage | undefined,
  stateData: undefined as OpenSecondState | undefined,
}));

vi.mock("react-native", () => ({
  StyleSheet: {
    create: <T extends Record<string, unknown>>(styles: T) => styles,
    hairlineWidth: 1,
  },
  Platform: { OS: "ios", Version: "18.0" },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Image: ({ source, accessibilityLabel }: { source?: { uri?: string }; accessibilityLabel?: string }) => (
    <img src={source?.uri ?? ""} alt={accessibilityLabel ?? ""} />
  ),
  Pressable: ({ children, onPress, accessibilityLabel }: { children?: ReactNode; onPress?: () => void; accessibilityLabel?: string }) => {
    captured.pressables.push({ accessibilityLabel, onPress });
    return (
      <button type="button" aria-label={accessibilityLabel} onClick={onPress}>
        {children}
      </button>
    );
  },
}));

vi.mock("react-native-svg", () => {
  const Svg = ({ children, testID }: { children?: ReactNode; testID?: string }) => <svg data-testid={testID}>{children}</svg>;
  const shape = (tag: "circle" | "ellipse" | "rect" | "path") => {
    function Shape(props: { fill?: string; stroke?: string }) {
      const Tag = tag;
      return <Tag fill={props.fill} stroke={props.stroke} />;
    }
    Shape.displayName = tag;
    return Shape;
  };
  return { default: Svg, Svg, Circle: shape("circle"), Ellipse: shape("ellipse"), Rect: shape("rect"), Path: shape("path") };
});

vi.mock("expo-haptics", () => ({
  NotificationFeedbackType: { Success: "success" },
  notificationAsync: vi.fn(async () => undefined),
  selectionAsync: vi.fn(async () => undefined),
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("@/services", () => ({
  api: {
    files: {
      source: (path: string) => ({ uri: `http://opensecond.test${path}`, headers: { Authorization: "Bearer test" } }),
    },
  },
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  goalColors: () => ["#E0501E", "#2563EB", "#059669"],
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#FFFFFF",
      surface: "#F8FAFC",
      surfaceRaised: "#FFFFFF",
      border: "#CBD5E1",
      text: "#0F172A",
      textSecondary: "#475569",
      textTertiary: "#94A3B8",
      accent: "#E0501E",
      onAccent: "#FFFFFF",
      primary: "#E0501E",
      onPrimary: "#FFFFFF",
      danger: "#DC2626",
      warning: "#D97706",
      done: "#059669",
      needsYou: "#E0501E",
      working: "#2563EB",
      track: "#E2E8F0",
      raised: "#FFFFFF",
      raisedEdge: "#CBD5E1",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
  }),
}));

vi.mock("@/ui", () => ({
  Screen: ({ children }: { children?: ReactNode }) => <main>{children}</main>,
  Section: ({ title, subtitle, footer, children }: { title?: string; subtitle?: string; footer?: string; children?: ReactNode }) => (
    <section data-section={title}>
      {title ? <h2>{title}</h2> : null}
      {subtitle ? <p>{subtitle}</p> : null}
      <div>{children}</div>
      {footer ? <small>{footer}</small> : null}
    </section>
  ),
  Segmented: ({
    options,
    value,
    accessibilityLabel,
  }: {
    options: readonly { value: string; label: string }[];
    value: string;
    accessibilityLabel: string;
  }) => (
    <div role="radiogroup" aria-label={accessibilityLabel} data-value={value}>
      {options.map((opt) => (
        <span key={opt.value} data-selected={opt.value === value}>
          {opt.label}
        </span>
      ))}
    </div>
  ),
  PickChip: ({ label, selected, accessibilityLabel }: { label: string; selected?: boolean; accessibilityLabel: string }) => (
    <span data-chip={label} data-selected={Boolean(selected)} aria-label={accessibilityLabel}>
      {label}
    </span>
  ),
  TextField: ({ value, placeholder, accessibilityLabel }: { value?: string; placeholder?: string; accessibilityLabel?: string }) => (
    <input aria-label={accessibilityLabel} placeholder={placeholder} defaultValue={value} />
  ),
  Button: ({ label, onPress, disabled }: { label: string; onPress?: () => void; disabled?: boolean }) => {
    captured.buttons.push({ label, onPress, disabled });
    return (
      <button type="button" disabled={disabled} onClick={onPress}>
        {label}
      </button>
    );
  },
  Chip: ({ label }: { label: string }) => <span data-badge-chip={label}>{label}</span>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: ({ label }: { label?: string }) => <div>{label ?? "Loading"}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));

vi.mock("@/features/settings/FloatingPage", () => ({
  useFloatingChrome: (navigation: { setOptions: (opts: Record<string, unknown>) => void }) => navigation.setOptions({ headerShown: false }),
  FloatingPage: ({ title, children }: { title: string; children?: ReactNode }) => <main data-floating-title={title}>{children}</main>,
}));

vi.mock("@/ui/SettingsCard", () => ({
  SettingsLabel: ({ children }: { children?: ReactNode }) => <h2>{children}</h2>,
  SettingsCard: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  SettingsRow: ({
    title,
    subtitle,
    leading,
    meta,
    onPress,
    accessibilityLabel,
  }: {
    title: ReactNode;
    subtitle?: string;
    leading?: ReactNode;
    meta?: ReactNode;
    onPress?: () => void;
    accessibilityLabel?: string;
  }) => {
    captured.pressables.push({ accessibilityLabel, onPress });
    return (
      <button type="button" aria-label={accessibilityLabel} onClick={onPress}>
        {leading}
        {title}
        {subtitle}
        {meta}
      </button>
    );
  },
}));

vi.mock("@/features/settings/PushRow", () => ({
  PushRow: () => <div data-testid="push-row">Phone notifications</div>,
}));

vi.mock("@/state/hooks", () => ({
  usePrefs: (select: (s: { showAgents: boolean }) => unknown) => select({ showAgents: true }),
  useRoomNotificationsStore: (
    select: (s: { byRoom: Record<number, unknown>; updatedAtByRoom: Record<number, string | null> }) => unknown,
  ) => select({ byRoom: {}, updatedAtByRoom: {} }),
}));

vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({
    isPending: false,
    data: captured.stateData,
    refetch: vi.fn(async () => undefined),
  }),
  useRoomNotifications: () => ({
    isPending: false,
    data: captured.roomPrefsPage,
    refetch: vi.fn(async () => undefined),
  }),
  usePatchRoomNotifications: () => ({
    isPending: false,
    isError: false,
    error: null,
    mutate: (patch: RoomNotificationPatch, opts?: { onSuccess?: () => void }) => {
      captured.mutate(patch);
      opts?.onSuccess?.();
    },
  }),
}));

function mockNav(setOptions?: (opts: Record<string, unknown>) => void) {
  return {
    navigate: captured.navigate,
    setOptions: setOptions ?? ((opts: Record<string, unknown>) => void (captured.headerOptions = opts)),
  };
}

describe("RoomNotificationsScreen & NotificationsSettingsScreen UI", () => {
  beforeEach(() => {
    captured.buttons = [];
    captured.pressables = [];
    captured.headerOptions = null;
    captured.navigate.mockReset();
    captured.mutate.mockReset();
    captured.stateData = {
      on: true,
      busy: false,
      push: true,
      unread: false,
      pending: 0,
      checkins: [],
      did: [],
      chat: [],
      earlier: false,
      room: 2,
      rooms: [
        { id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true },
        {
          id: 2,
          name: "Backend",
          project: 10,
          unread: 0,
          needs: 0,
          busy: false,
          active: true,
          notifications: {
            mode: "important",
            priority: "time_sensitive",
            sound: "chime",
            preview: "room_only",
            customTitle: "Prod Ops",
            icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
          },
        },
        {
          id: 5,
          name: "Alerts",
          project: 11,
          unread: 0,
          needs: 0,
          busy: false,
          active: true,
          notifications: {
            mode: "muted",
            mutedUntil: 2_000_000_000,
            priority: "passive",
            sound: "silent",
            preview: "hidden",
            icon: { kind: "image", path: "avatars/ops.png" },
          },
        },
      ],
    };
    captured.roomPrefsPage = {
      room: 2,
      notifications: {
        mode: "important",
        priority: "time_sensitive",
        sound: "chime",
        preview: "room_only",
        customTitle: "Prod Ops",
        icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
      },
      effectiveMode: "important",
      updatedAt: "2026-12-03T11:30:00.000Z",
    };
  });

  it("renders all customization sections, live banner preview, all 7 sounds, and triggers reset patch", () => {
    const html = renderToStaticMarkup(
      <RoomNotificationsScreen
        route={{ key: "rn", name: "RoomNotifications", params: { room: 2, roomName: "Backend" } }}
        navigation={mockNav() as never}
      />,
    );

    expect(html).toContain("Preview");
    expect(html).toContain("Prod Ops");
    expect(html).toContain("New message");
    expect(html).toContain("Time-Sensitive");
    expect(html).toContain("Important only · Sound: Chime");
    for (const sound of ["Default", "Silent", "Chime", "Ember", "Pulse", "Glass", "Knock"]) {
      expect(html).toContain(sound);
    }
    expect(html).toContain("Badge");
    expect(html).toContain("🔥");
    expect(html).toContain("#E0501E");
    expect(html).toContain("Reset to defaults");

    const resetBtn = captured.buttons.find((b) => b.label === "Reset to defaults");
    expect(resetBtn).toBeDefined();
    resetBtn?.onPress?.();
    expect(captured.mutate).toHaveBeenCalledWith({
      mode: "all",
      priority: "normal",
      sound: "default",
      preview: "full",
      customTitle: null,
      icon: null,
    });
  });

  it("renders mute duration presets and one-tap Unmute now when room is muted", () => {
    captured.roomPrefsPage = {
      room: 5,
      notifications: {
        mode: "muted",
        mutedUntil: null,
        priority: "passive",
        sound: "silent",
        preview: "hidden",
        icon: { kind: "image", path: "avatars/ops.png" },
      },
      effectiveMode: "muted",
      updatedAt: "2026-12-03T11:35:00.000Z",
    };

    const html = renderToStaticMarkup(
      <RoomNotificationsScreen
        route={{ key: "rn-5", name: "RoomNotifications", params: { room: 5, roomName: "Alerts" } }}
        navigation={mockNav() as never}
      />,
    );

    for (const preset of ["1 hour", "8 hours", "24 hours", "Until unmuted"]) {
      expect(html).toContain(preset);
    }
    expect(html).toContain("Muted — push alerts paused");
    expect(html).toContain("avatars/ops.png");
    expect(html).toContain("Unmute now");

    const unmuteBtn = captured.buttons.find((b) => b.label === "Unmute now");
    expect(unmuteBtn).toBeDefined();
    unmuteBtn?.onPress?.();
    expect(captured.mutate).toHaveBeenCalledWith({ mode: "all", mutedUntil: null });
  });

  it("validates draft edits across badge/image/title and computes exact PATCH payloads", () => {
    const initial = normalizeRoomNotificationPrefs(captured.roomPrefsPage?.notifications);
    const draft = draftFromPrefs(initial);
    const edited = resolveDraftPrefs({
      ...draft,
      mode: "muted",
      mutedUntil: 1_800_003_600,
      sound: "knock",
      preview: "hidden",
      customTitleText: "  Pager Duty  ",
      iconKind: "image",
      imagePath: "avatars/pager.png",
    });

    expect(edited.titleError).toBeNull();
    expect(edited.imageError).toBeNull();
    const patch = buildRoomNotificationPatch(initial, edited.prefs);
    expect(patch).toEqual({
      mode: "muted",
      mutedUntil: 1_800_003_600,
      sound: "knock",
      preview: "hidden",
      customTitle: "Pager Duty",
      icon: { kind: "image", path: "avatars/pager.png" },
    });

    const invalid = resolveDraftPrefs({
      ...draft,
      iconKind: "image",
      imagePath: "../bad.png",
    });
    expect(invalid.imageError).not.toBeNull();
  });

  it("picks a geometry and quiet tint, previews it live, and saves a geometry patch", () => {
    captured.roomPrefsPage = {
      room: 2,
      notifications: { mode: "all", priority: "normal", sound: "default", preview: "full" },
      effectiveMode: "all",
      updatedAt: "2026-12-03T11:30:00.000Z",
    };
    const initial = normalizeRoomNotificationPrefs(captured.roomPrefsPage.notifications);
    const draft = draftFromPrefs(initial, "2");
    expect(draft.iconKind).toBe("none");
    expect(draft.geometryShape).toBe("arch");
    expect(draft.geometryColor).toBeNull();

    const mono = resolveDraftPrefs({ ...draft, iconKind: "geometry", geometryShape: "orbit" });
    expect(buildRoomNotificationPatch(initial, mono.prefs)).toEqual({ icon: { kind: "geometry", shape: "orbit" } });
    const tinted = resolveDraftPrefs({ ...draft, iconKind: "geometry", geometryShape: "hex", geometryColor: "#5B74A8" });
    expect(buildRoomNotificationPatch(initial, tinted.prefs)).toEqual({ icon: { kind: "geometry", shape: "hex", color: "#5B74A8" } });

    // The room shows its default geometry before any custom icon is chosen.
    const html = renderToStaticMarkup(
      <RoomNotificationsScreen
        route={{ key: "rn-geo", name: "RoomNotifications", params: { room: 2, roomName: "Backend" } }}
        navigation={mockNav() as never}
      />,
    );
    expect(html).toContain("Geometry");
    expect(html).toContain('data-testid="room-geometry-arch"');
  });

  it("renders the 4x4 filled geometry grid and palette swatches for a saved geometry icon", () => {
    captured.roomPrefsPage = {
      room: 2,
      notifications: {
        mode: "all",
        priority: "normal",
        sound: "default",
        preview: "full",
        icon: { kind: "geometry", shape: "prism", color: "#3E8A8F" },
      },
      effectiveMode: "all",
      updatedAt: "2026-12-03T11:30:00.000Z",
    };
    const html = renderToStaticMarkup(
      <RoomNotificationsScreen
        route={{ key: "rn-geo2", name: "RoomNotifications", params: { room: 2, roomName: "Backend" } }}
        navigation={mockNav() as never}
      />,
    );
    for (const label of [
      "Orb",
      "Orbit",
      "Ring",
      "Concentric",
      "Eclipse",
      "Split",
      "Prism",
      "Diamond",
      "Hex",
      "Frame",
      "Quad",
      "Triad",
      "Spark",
      "Crosshair",
      "Arch",
      "Waves",
    ]) {
      expect(html).toContain(`aria-label="${label}"`);
    }
    for (const swatch of ["Automatic colour", "Indigo colour", "Teal colour", "Ember colour", "Sky colour"]) {
      expect(html).toContain(`aria-label="${swatch}"`);
    }
    // An earlier tint keeps its own colour and fills the marks: never a hollow grey outline.
    expect(html).toContain("Prism · Custom");
    expect(html).toContain('fill="#3E8A8F"');
    expect(html).not.toContain("stroke=");
  });

  it("renders Settings > Notifications with all rooms, custom icons, summaries, and one-tap navigation", () => {
    const html = renderToStaticMarkup(
      <NotificationsSettingsScreen route={{ key: "notif", name: "Notifications" }} navigation={mockNav() as never} />,
    );

    // Its own floating chrome: the title capsule, and no navigation bar.
    expect(html).toContain('data-floating-title="Notifications"');
    expect(captured.headerOptions).toEqual({ headerShown: false });
    expect(html).toContain("Phone notifications");
    expect(html).toContain("Main");
    expect(html).toContain("Backend");
    expect(html).toContain("Prod Ops");
    expect(html).toContain("Important only · Time-Sensitive · Chime · Channel only");
    expect(html).toContain("Alerts");
    expect(html).toContain("http://opensecond.test/uploads/avatars/ops.png");

    const backendRow = captured.pressables.find((p) => p.accessibilityLabel?.startsWith("Backend,"));
    expect(backendRow).toBeDefined();
    backendRow?.onPress?.();
    expect(captured.navigate).toHaveBeenCalledWith("RoomNotifications", { room: 2, roomName: "Backend" });
  });
});
