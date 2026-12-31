import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PickerPage, PoolsPage, ProvidersPage } from "@/api";
import { demoPools, demoProviders } from "@/features/providers/fixtures";
import { AddModelsSheet } from "./AddModelsSheet";
import { ModelPicker } from "./ModelPicker";
import { RuntimeSheet } from "./RuntimeSheet";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const hookState = vi.hoisted(() => ({
  enabled: false,
  values: [] as unknown[],
  cursor: 0,
  memos: [] as { deps: readonly unknown[] | undefined; value: unknown }[],
  memoCursor: 0,
}));

const mockState = vi.hoisted(() => ({
  pickerPage: undefined as PickerPage | undefined,
  providersPage: undefined as ProvidersPage | undefined,
  poolsPage: undefined as PoolsPage | undefined,
  changePickerSpy: vi.fn(),
  checkUsageSpy: vi.fn(),
  pressables: new Map<string, () => void>(),
  byTestId: new Map<string, () => void>(),
  textInputs: new Map<string, (text: string) => void>(),
}));

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => {
      if (!hookState.enabled) return actual.useState(initial);
      const idx = hookState.cursor++;
      if (!(idx in hookState.values)) {
        hookState.values[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      }
      const setState = (next: T | ((prev: T) => T)) => {
        const prev = hookState.values[idx] as T;
        hookState.values[idx] = typeof next === "function" ? (next as (p: T) => T)(prev) : next;
      };
      return [hookState.values[idx] as T, setState] as const;
    },
    useMemo: <T,>(factory: () => T, deps: readonly unknown[]) => {
      if (!hookState.enabled) return actual.useMemo(factory, deps);
      const idx = hookState.memoCursor++;
      const prev = hookState.memos[idx];
      const sameDeps = prev && prev.deps && deps.length === prev.deps.length && deps.every((d, i) => Object.is(d, prev.deps![i]));
      if (sameDeps) return prev.value as T;
      const value = factory();
      hookState.memos[idx] = { deps, value };
      return value;
    },
  };
});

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
    testID,
    accessibilityLabel,
    disabled,
    onPress,
  }: {
    children?: ReactNode;
    testID?: string;
    accessibilityLabel?: string;
    disabled?: boolean;
    onPress?: () => void;
  }) => {
    if (accessibilityLabel && onPress && !disabled) mockState.pressables.set(accessibilityLabel, onPress);
    if (testID && onPress && !disabled) mockState.byTestId.set(testID, onPress);
    return (
      <button type="button" data-testid={testID} aria-label={accessibilityLabel} disabled={disabled}>
        {children}
      </button>
    );
  },
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  TextInput: ({
    placeholder,
    value,
    accessibilityLabel,
    onChangeText,
  }: {
    placeholder?: string;
    value?: string;
    accessibilityLabel?: string;
    onChangeText?: (text: string) => void;
  }) => {
    if (accessibilityLabel && onChangeText) mockState.textInputs.set(accessibilityLabel, onChangeText);
    return <input placeholder={placeholder} defaultValue={value} aria-label={accessibilityLabel} />;
  },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
}));

vi.mock("react-native-safe-area-context", () => ({
  SafeAreaView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 34, left: 0 }),
}));

vi.mock("react-native-svg", () => ({
  default: ({ children }: { children?: ReactNode }) => <svg>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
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
  PickChip: ({
    label,
    selected,
    dim,
    accessibilityLabel,
    onPress,
  }: {
    label: string;
    selected?: boolean;
    dim?: boolean;
    accessibilityLabel?: string;
    onPress?: () => void;
  }) => {
    if (onPress) mockState.pressables.set(`chip:${label}`, onPress);
    if (accessibilityLabel && onPress) mockState.pressables.set(accessibilityLabel, onPress);
    return (
      <button type="button" aria-pressed={selected} aria-label={accessibilityLabel} data-dim={dim ? "true" : undefined}>
        {label}
      </button>
    );
  },
  ProgressBar: ({ value, label }: { value: number; label?: string }) => <progress aria-label={label} value={value} max={1} />,
  SectionHeading: ({ children }: { children?: ReactNode }) => <h3>{children}</h3>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextField: ({
    placeholder,
    value,
    accessibilityLabel,
    onChangeText,
  }: {
    placeholder?: string;
    value?: string;
    accessibilityLabel?: string;
    onChangeText?: (text: string) => void;
  }) => {
    if (accessibilityLabel && onChangeText) mockState.textInputs.set(accessibilityLabel, onChangeText);
    return <input placeholder={placeholder} defaultValue={value} aria-label={accessibilityLabel} />;
  },
  Toggle: ({ label, value, disabled }: { label: string; value: boolean; disabled?: boolean }) => (
    <input type="checkbox" aria-label={label} defaultChecked={value} disabled={disabled} />
  ),
}));

vi.mock("./EngineSetupSheet", () => ({
  EngineSetupSheet: () => null,
}));
vi.mock("@tanstack/react-query", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tanstack/react-query")>();
  return {
    ...actual,
    useQueryClient: () => ({ invalidateQueries: vi.fn(async () => undefined) }),
  };
});
vi.mock("@/services", () => ({
  api: { http: { post: vi.fn(async () => ({})) } },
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
        {
          id: "claude-opus-5-5",
          name: "Claude Opus 5.5",
          shortName: "Opus 5.5",
          isDefault: true,
          options: [
            {
              id: "effort",
              kind: "select",
              label: "Effort",
              role: "reasoning",
              default: "medium",
              choices: [
                { value: "low", label: "Low" },
                { value: "medium", label: "Medium" },
                { value: "high", label: "High" },
                { value: "xhigh", label: "Extra high" },
                { value: "max", label: "Max" },
              ],
            },
          ],
        },
        { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", shortName: "Sonnet 5.5", isDefault: false },
      ],
      modes: [
        { mode: "supervised", label: "Supervised", allowed: true },
        { mode: "auto", label: "Auto", allowed: true },
      ],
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
    {
      id: "ollama-office",
      driver: "http",
      device: "office",
      label: "Ollama (office)",
      initials: "OL",
      accent: "#0F766E",
      auth: "authenticated",
      available: true,
      models: [{ id: "qwen2.5-coder:32b", name: "Qwen 2.5 Coder 32B", shortName: "Qwen 32B", isDefault: true }],
      modes: [{ mode: "auto", label: "Auto", allowed: true }],
    },
  ],
  favorites: [{ instanceId: "personal", model: "claude-opus-5-5" }],
  hiddenModels: [{ instanceId: "personal", model: "claude-sonnet-5-5" }],
  selection: { instanceId: "personal", model: "claude-opus-5-5", mode: "auto", options: [{ id: "effort", value: "medium" }] },
  ceiling: "full",
};

function renderStateful(render: () => ReactNode): string {
  hookState.enabled = true;
  hookState.cursor = 0;
  hookState.memoCursor = 0;
  mockState.pressables.clear();
  mockState.byTestId.clear();
  mockState.textInputs.clear();
  return renderToStaticMarkup(render());
}

describe("ModelPicker, AddModelsSheet, and RuntimeSheet UI", () => {
  beforeEach(() => {
    hookState.enabled = false;
    hookState.values = [];
    hookState.cursor = 0;
    hookState.memos = [];
    hookState.memoCursor = 0;
    mockState.pickerPage = claudePicker;
    mockState.providersPage = {
      ...demoProviders,
      instances: demoProviders.instances.map((i) =>
        i.id === "personal" && i.device === "Home (PC)" ? { ...i, used5h: 42, used7d: 18 } : i,
      ),
    };
    mockState.poolsPage = demoPools;
    mockState.pressables.clear();
    mockState.byTestId.clear();
    mockState.textInputs.clear();
    mockState.changePickerSpy.mockClear();
    mockState.checkUsageSpy.mockClear();
  });

  it("filters hidden models, renders progressive provider family chips, 5-level Effort, and Auto mode trigger", () => {
    const onSelect = vi.fn();
    const onStartAfresh = vi.fn();
    const html = renderToStaticMarkup(
      <ModelPicker
        page={claudePicker}
        onSelect={onSelect}
        onFavorites={vi.fn()}
        onModelOrder={vi.fn()}
        onHiddenModels={vi.fn()}
        onStartAfresh={onStartAfresh}
      />,
    );
    expect(html).toContain("Claude Opus 5.5");
    expect(html).not.toContain("Claude Sonnet 5.5");
    expect(html).toContain("Reorder models");
    expect(html).toContain("Reorder");

    // Progressive disclosure: only configured families appear (Claude, Gemini, Ollama — no OpenAI/OpenRouter).
    expect(html).toContain('data-testid="mobile-model-picker-family-claude"');
    expect(html).toContain('data-testid="mobile-model-picker-family-gemini"');
    expect(html).toContain('data-testid="mobile-model-picker-family-ollama"');
    expect(html).not.toContain('data-testid="mobile-model-picker-family-openai"');
    expect(html).not.toContain('data-testid="mobile-model-picker-family-openrouter"');

    // 5-level Effort selector + Auto trigger + Add models + Start afresh.
    expect(html).toContain('data-testid="mobile-model-picker-effort"');
    for (const label of ["Low", "Medium", "High", "Extra high", "Max"]) {
      expect(html).toContain(label);
    }
    expect(html).toContain('data-testid="mobile-model-picker-mode-trigger"');
    expect(html).toContain('data-testid="mobile-model-picker-add-models"');
    expect(html).toContain('data-testid="mobile-model-picker-start-afresh"');

    mockState.pressables.get("Effort: Extra high")?.();
    expect(onSelect).toHaveBeenCalledWith(
      expect.objectContaining({
        instanceId: "personal",
        model: "claude-opus-5-5",
        options: [{ id: "effort", value: "xhigh" }],
      }),
    );

    mockState.byTestId.get("mobile-model-picker-start-afresh")?.();
    expect(onStartAfresh).toHaveBeenCalledOnce();
  });

  it("performs cross-source search across providers and devices and shows compact device badges", () => {
    renderStateful(() => <ModelPicker page={claudePicker} onSelect={vi.fn()} onFavorites={vi.fn()} />);

    // Type "qwen" while the Claude instance tab is active — search must find Ollama on office!
    mockState.textInputs.get("Search models")?.("qwen");
    const html = renderStateful(() => <ModelPicker page={claudePicker} onSelect={vi.fn()} onFavorites={vi.fn()} />);
    expect(html).toContain("Qwen 2.5 Coder 32B");
    expect(html).toContain("office");
    expect(html).not.toContain("Claude Opus 5.5");

    // Searching by device name matches all models on that device.
    mockState.textInputs.get("Search models")?.("office");
    const officeHtml = renderStateful(() => <ModelPicker page={claudePicker} onSelect={vi.fn()} onFavorites={vi.fn()} />);
    expect(officeHtml).toContain("Qwen 2.5 Coder 32B");
    expect(officeHtml).toContain("Ollama (office)");
  });

  it("switches silently on an empty thread and asks confirmation before moving a running thread across devices", () => {
    const silentSelect = vi.fn();
    renderStateful(() => (
      <ModelPicker page={claudePicker} currentDevice="Home (PC)" isRunningThread={false} onSelect={silentSelect} onFavorites={vi.fn()} />
    ));
    mockState.byTestId.get("mobile-model-picker-family-ollama")?.();
    renderStateful(() => (
      <ModelPicker page={claudePicker} currentDevice="Home (PC)" isRunningThread={false} onSelect={silentSelect} onFavorites={vi.fn()} />
    ));
    mockState.pressables.get("Qwen 2.5 Coder 32B, on Ollama (office), office, default")?.();
    expect(silentSelect).toHaveBeenCalledWith(expect.objectContaining({ instanceId: "ollama-office", model: "qwen2.5-coder:32b" }));

    // Now on a running thread, switching to another device shows inline confirmation first.
    hookState.values = [];
    hookState.memos = [];
    const runningSelect = vi.fn();
    renderStateful(() => (
      <ModelPicker page={claudePicker} currentDevice="Home (PC)" isRunningThread={true} onSelect={runningSelect} onFavorites={vi.fn()} />
    ));
    mockState.byTestId.get("mobile-model-picker-family-ollama")?.();
    renderStateful(() => (
      <ModelPicker page={claudePicker} currentDevice="Home (PC)" isRunningThread={true} onSelect={runningSelect} onFavorites={vi.fn()} />
    ));
    mockState.pressables.get("Qwen 2.5 Coder 32B, on Ollama (office), office, default")?.();
    expect(runningSelect).not.toHaveBeenCalled();

    const confirmHtml = renderStateful(() => (
      <ModelPicker page={claudePicker} currentDevice="Home (PC)" isRunningThread={true} onSelect={runningSelect} onFavorites={vi.fn()} />
    ));
    expect(confirmHtml).toContain('data-testid="mobile-device-follows-confirm"');
    expect(confirmHtml).toContain("Move this session from Home (PC) to office?");
    expect(confirmHtml).toContain("Move &amp; switch");
    expect(confirmHtml).toContain("Cancel");

    mockState.byTestId.get("mobile-device-follows-move")?.();
    expect(runningSelect).toHaveBeenCalledWith(expect.objectContaining({ instanceId: "ollama-office", model: "qwen2.5-coder:32b" }));
  });

  it("opens AddModelsSheet with all 4 guided paths and forwards selection (or shows inline instructions)", () => {
    const onSelectPath = vi.fn();
    const sheetHtml = renderToStaticMarkup(<AddModelsSheet visible onClose={vi.fn()} onSelectPath={onSelectPath} />);
    expect(sheetHtml).toContain('data-testid="add-models-path-sign_in"');
    expect(sheetHtml).toContain('data-testid="add-models-path-api_key"');
    expect(sheetHtml).toContain('data-testid="add-models-path-local_device"');
    expect(sheetHtml).toContain('data-testid="add-models-path-custom_server"');
    expect(sheetHtml).toContain("Sign in");
    expect(sheetHtml).toContain("Paste a key");
    expect(sheetHtml).toContain("Run on a device");
    expect(sheetHtml).toContain("Your own server");

    mockState.byTestId.get("add-models-path-local_device")?.();
    expect(onSelectPath).toHaveBeenCalledWith("local_device");

    // Without callback, selecting a path reveals inline instructions.
    renderStateful(() => <AddModelsSheet visible onClose={vi.fn()} />);
    mockState.byTestId.get("add-models-path-local_device")?.();
    const instructionsHtml = renderStateful(() => <AddModelsSheet visible onClose={vi.fn()} />);
    expect(instructionsHtml).toContain('data-testid="add-models-instructions-local_device"');
    expect(instructionsHtml).toContain("Ollama");
  });

  it("expands access modes when Auto trigger is tapped and calls onSelect with chosen mode", () => {
    const onSelect = vi.fn();
    renderStateful(() => <ModelPicker page={claudePicker} onSelect={onSelect} onFavorites={vi.fn()} />);
    mockState.byTestId.get("mobile-model-picker-mode-trigger")?.();
    const expanded = renderStateful(() => <ModelPicker page={claudePicker} onSelect={onSelect} onFavorites={vi.fn()} />);
    expect(expanded).toContain('data-testid="mobile-model-picker-modes"');
    expect(expanded).toContain("Supervised");
    mockState.pressables.get("Supervised")?.();
    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ mode: "supervised" }));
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
