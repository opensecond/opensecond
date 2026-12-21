import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PickerPage, PoolsPage, ProvidersPage } from "@/api";
import { demoPools, demoProviders } from "@/features/providers/fixtures";
import { ModelPicker } from "./ModelPicker";
import { RuntimeSheet } from "./RuntimeSheet";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const mockState = vi.hoisted(() => ({
  pickerPage: undefined as PickerPage | undefined,
  providersPage: undefined as ProvidersPage | undefined,
  poolsPage: undefined as PoolsPage | undefined,
  changePickerSpy: vi.fn(),
  checkUsageSpy: vi.fn(),
  pressables: new Map<string, () => void>(),
}));

vi.mock("expo-haptics", () => ({
  selectionAsync: vi.fn(async () => undefined),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: {
    create: <T extends Record<string, unknown>>(styles: T) => styles,
    hairlineWidth: 1,
  },
  ActivityIndicator: () => <span data-spinner="true" />,
  Modal: ({ visible, children }: { visible?: boolean; children?: ReactNode }) => (visible ? <dialog open>{children}</dialog> : null),
  Pressable: ({
    children,
    accessibilityLabel,
    disabled,
    onPress,
  }: {
    children?: ReactNode;
    accessibilityLabel?: string;
    disabled?: boolean;
    onPress?: () => void;
  }) => {
    if (accessibilityLabel && onPress && !disabled) mockState.pressables.set(accessibilityLabel, onPress);
    return (
      <button type="button" aria-label={accessibilityLabel} disabled={disabled}>
        {children}
      </button>
    );
  },
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  TextInput: ({ placeholder, value }: { placeholder?: string; value?: string }) => <input placeholder={placeholder} defaultValue={value} />,
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
}));

vi.mock("react-native-safe-area-context", () => ({
  SafeAreaView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 34, left: 0 }),
}));

vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Circle: () => <circle />,
  SvgUri: ({ uri }: { uri: string }) => <svg data-svg-uri={uri} />,
}));

vi.mock("@tanstack/react-query", () => ({
  QueryClient: class {},
  useQueryClient: () => ({ setQueryData: vi.fn(), invalidateQueries: vi.fn(async () => undefined) }),
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    borderWidth: 1,
    colors: {
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#262830",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#818CF8",
      accentSoft: "#262A44",
      onAccent: "#0B0C0E",
      controlFill: "#181A1F",
      danger: "#F87171",
      warning: "#F59E0B",
      done: "#4ADE80",
      statusErrorBg: "#3F1D1D",
      statusErrorText: "#FCA5A5",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
  }),
}));

vi.mock("@/ui", () => ({
  Button: ({ label, disabled, onPress }: { label: string; disabled?: boolean; onPress?: () => void }) => {
    if (onPress && !disabled) mockState.pressables.set(`btn:${label}`, onPress);
    return (
      <button type="button" disabled={disabled}>
        {label}
      </button>
    );
  },
  Chip: ({ label, tone }: { label: string; tone?: string }) => (
    <span data-chip={label} data-tone={tone}>
      {label}
    </span>
  ),
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  PickChip: ({ label, selected, onPress }: { label: string; selected?: boolean; onPress?: () => void }) => {
    if (onPress) mockState.pressables.set(`chip:${label}`, onPress);
    return (
      <button type="button" aria-pressed={selected}>
        {label}
      </button>
    );
  },
  ProgressBar: ({ value, label }: { value: number; label?: string }) => <progress aria-label={label} value={value} max={1} />,
  SectionHeading: ({ children }: { children?: ReactNode }) => <h3>{children}</h3>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextField: ({ placeholder, value }: { placeholder?: string; value?: string }) => <input placeholder={placeholder} defaultValue={value} />,
  Toggle: ({ label, value, disabled }: { label: string; value: boolean; disabled?: boolean }) => (
    <input type="checkbox" aria-label={label} defaultChecked={value} disabled={disabled} />
  ),
}));

vi.mock("./EngineSetupSheet", () => ({
  EngineSetupSheet: () => null,
}));

vi.mock("@/state/queries", () => ({
  usePicker: () => ({
    isPending: false,
    isError: false,
    data: mockState.pickerPage,
    error: null,
  }),
  useChangePicker: () => ({
    isPending: false,
    isError: false,
    error: null,
    mutate: mockState.changePickerSpy,
    reset: vi.fn(),
  }),
  useProviders: () => ({
    isPending: false,
    isLoading: false,
    isError: false,
    data: mockState.providersPage,
    error: null,
  }),
  usePools: () => ({
    isPending: false,
    isLoading: false,
    isError: false,
    data: mockState.poolsPage,
    error: null,
  }),
  useRoomTarget: () => ({
    isPending: false,
    isError: false,
    data: { current: { label: "Home (PC)", machine: "Home (PC)", online: true, own: false } },
  }),
  useSetRoomTarget: () => ({
    isPending: false,
    isError: false,
    error: null,
    mutate: vi.fn(),
    reset: vi.fn(),
  }),
  useCheckUsage: () => ({
    isPending: false,
    isError: false,
    error: null,
    mutate: mockState.checkUsageSpy,
    reset: vi.fn(),
  }),
}));

const claudePicker: PickerPage = {
  instances: [
    {
      id: "personal",
      driver: "claude",
      device: "Home (PC)",
      label: "Personal Claude",
      initials: "PC",
      accent: "#C2410C",
      auth: "authenticated",
      available: true,
      models: [
        { id: "claude-opus-5-5", name: "Claude Opus 5.5", shortName: "Opus 5.5", isDefault: true },
        { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", shortName: "Sonnet 5.5", isDefault: false },
      ],
      modes: [{ mode: "auto", label: "Auto", allowed: true }],
    },
    {
      id: "acp",
      driver: "acp",
      device: "Home (PC)",
      label: "Gemini (agy)",
      initials: "AG",
      accent: "#1D4ED8",
      auth: "authenticated",
      available: true,
      models: [{ id: "gemini-2-5-pro", name: "Gemini 2.5 Pro", shortName: "2.5 Pro", isDefault: true }],
      modes: [{ mode: "auto", label: "Auto", allowed: true }],
    },
  ],
  favorites: [{ instanceId: "personal", model: "claude-opus-5-5" }],
  hiddenModels: [{ instanceId: "personal", model: "claude-sonnet-5-5" }],
  selection: { instanceId: "personal", model: "claude-opus-5-5", options: [] },
  ceiling: "full",
};

describe("ModelPicker and RuntimeSheet UI", () => {
  beforeEach(() => {
    mockState.pickerPage = claudePicker;
    mockState.providersPage = {
      ...demoProviders,
      instances: demoProviders.instances.map((i) =>
        i.id === "personal" && i.device === "Home (PC)" ? { ...i, used5h: 42, used7d: 18 } : i,
      ),
    };
    mockState.poolsPage = demoPools;
    mockState.pressables.clear();
    mockState.changePickerSpy.mockClear();
    mockState.checkUsageSpy.mockClear();
  });

  it("filters hidden models in ModelPicker and exposes Reorder toggle", () => {
    const html = renderToStaticMarkup(
      <ModelPicker page={claudePicker} onSelect={vi.fn()} onFavorites={vi.fn()} onModelOrder={vi.fn()} onHiddenModels={vi.fn()} />,
    );
    expect(html).toContain("Claude Opus 5.5");
    expect(html).not.toContain("Claude Sonnet 5.5");
    expect(html).toContain("Reorder models");
    expect(html).toContain("Reorder");
  });

  it("renders Start afresh and Pool status in RuntimeSheet and fires startAfresh mutation", () => {
    const html = renderToStaticMarkup(
      <RuntimeSheet
        visible
        room={1}
        roomName="Main"
        onClose={vi.fn()}
        onChangeTarget={vi.fn()}
        onOpenPool={vi.fn()}
        onOpenFailoverHistory={vi.fn()}
      />,
    );

    expect(html).toContain("Start afresh");
    expect(html).toContain("Provider &amp; usage");
    expect(html).toContain("5h · 42%");
    expect(html).toContain("7d · 18%");
    expect(html).toContain("Pool · Home Claude");

    mockState.pressables.get("btn:Start afresh")?.();
    expect(mockState.changePickerSpy).toHaveBeenCalledWith({ startAfresh: true });
  });
});
