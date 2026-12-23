import { createRequire } from "node:module";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AcpRegistryPage, ProvidersPage } from "@/api";
import { AddProviderScreen } from "./AddProviderScreen";
import {
  demoProviders,
  demoRegistryAgent,
  demoRegistryInstance,
  demoRegistryPackageAgent,
  demoRegistryPage,
  demoRegistryUnverifiedAgent,
} from "./fixtures";
import { ProviderDetailScreen } from "./ProviderDetailScreen";
import { ProvidersScreen } from "./ProvidersScreen";
import { RegistryAgentIcon, RegistryTrustSheet } from "./RegistryTrustSheet";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactNode) => string;
};

const mockState = vi.hoisted(() => ({
  providersPage: undefined as ProvidersPage | undefined,
  registryPage: undefined as AcpRegistryPage | undefined,
  registryPending: false,
  registryLoading: false,
  registryError: null as Error | null,
  installPending: false,
  installError: null as Error | null,
  updatePending: false,
  updateError: null as Error | null,
  pressables: new Map<string, () => void>(),
  openUrlSpy: vi.fn(async () => undefined),
  inBackgroundSpy: vi.fn(),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: {
    create: <T extends Record<string, unknown>>(styles: T) => styles,
    hairlineWidth: 1,
  },
  ActivityIndicator: () => <span data-spinner="true" />,
  Alert: { alert: vi.fn() },
  Image: ({ source }: { source?: { uri?: string } }) => <img data-image={source?.uri} alt="" />,
  Linking: { openURL: mockState.openUrlSpy },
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
  SafeAreaView: ({ children }: { children?: ReactNode }) => <div data-safe-area="true">{children}</div>,
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 34, left: 0 }),
}));

vi.mock("react-native-svg", () => ({
  SvgUri: ({ uri }: { uri: string }) => <svg data-svg-uri={uri} />,
}));

vi.mock("@tanstack/react-query", () => ({
  QueryClient: class {},
  useQueryClient: () => ({ setQueryData: vi.fn(), invalidateQueries: vi.fn(async () => undefined) }),
}));

vi.mock("@/log", () => ({
  inBackground: mockState.inBackgroundSpy,
}));

vi.mock("@/services", () => ({
  api: { providers: { registry: vi.fn() } },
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
  EmptyState: ({ title, message }: { title: string; message?: string }) => (
    <div>
      {title}
      {message}
    </div>
  ),
  ErrorState: ({ message }: { message: string }) => <div>{message}</div>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  KeyboardAvoider: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  ListRow: ({ title, subtitle }: { title: string; subtitle?: string }) => (
    <div>
      {title}
      {subtitle}
    </div>
  ),
  Loading: () => <div>Loading</div>,
  PickChip: ({ label, selected }: { label: string; selected?: boolean }) => (
    <button type="button" aria-pressed={selected}>
      {label}
    </button>
  ),
  Screen: ({ children }: { children?: ReactNode }) => <main>{children}</main>,
  Section: ({ title, children }: { title?: string; children?: ReactNode }) => (
    <section>
      {title ? <h2>{title}</h2> : null}
      {children}
    </section>
  ),
  SectionHeading: ({ children }: { children?: ReactNode }) => <h3>{children}</h3>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextField: ({ placeholder, value }: { placeholder?: string; value?: string }) => <input placeholder={placeholder} defaultValue={value} />,
  Toggle: ({ label, value, disabled }: { label: string; value: boolean; disabled?: boolean }) => (
    <input type="checkbox" aria-label={label} defaultChecked={value} disabled={disabled} />
  ),
  usePullRefresh: () => ({ refreshing: false, onRefresh: vi.fn() }),
}));

vi.mock("./useNow", () => ({
  useNow: () => Date.parse("2026-12-10T10:05:00Z"),
}));

vi.mock("@/state/queries", () => ({
  useProviders: () => ({
    isPending: false,
    isError: false,
    data: mockState.providersPage,
    refetch: vi.fn(async () => undefined),
  }),
  useAcpRegistry: () => ({
    isPending: mockState.registryPending,
    isLoading: mockState.registryLoading,
    isError: mockState.registryError !== null,
    error: mockState.registryError,
    data: mockState.registryPage,
    refetch: vi.fn(async () => undefined),
  }),
  useInstallRegistryProvider: () => ({
    isPending: mockState.installPending,
    isError: mockState.installError !== null,
    error: mockState.installError,
    mutate: vi.fn(),
  }),
  useUpdateRegistryProvider: () => ({
    isPending: mockState.updatePending,
    isError: mockState.updateError !== null,
    error: mockState.updateError,
    mutate: vi.fn(),
  }),
  useCreateProvider: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
  usePatchProvider: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
  useRemoveProvider: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
  usePools: () => ({ isPending: false, isError: false, data: { pools: [] }, refetch: vi.fn(async () => undefined) }),
  usePool: () => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn(async () => undefined) }),
  useFailoverHistory: () => ({
    isPending: false,
    isError: false,
    data: { events: [], hasMore: false },
    refetch: vi.fn(async () => undefined),
  }),
  useCreatePool: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
  useUpdatePool: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
  useDeletePool: () => ({ isPending: false, isError: false, error: null, mutate: vi.fn() }),
}));

const withAcpPage: ProvidersPage = {
  ...demoProviders,
  descriptors: [
    ...demoProviders.descriptors,
    {
      driver: "acp",
      label: "ACP agent",
      description: "",
      multiInstance: true,
      featured: true,
      env: false,
      modes: [],
      fields: [{ key: "command", title: "Executable", help: "Program path.", control: "path", scope: "device", required: true }],
    },
  ],
  instances: [...demoProviders.instances, demoRegistryInstance],
};

describe("RegistryTrustSheet", () => {
  beforeEach(() => {
    mockState.pressables.clear();
    mockState.installError = null;
    mockState.updateError = null;
  });

  it("renders verified binary provenance, sandbox chips, Proof notice, and enabled Install button", () => {
    const html = renderToStaticMarkup(
      <RegistryTrustSheet
        visible
        mode="install"
        device="Home (PC)"
        agent={demoRegistryAgent}
        sandboxAvailable="bwrap"
        onClose={() => undefined}
        onDone={() => undefined}
      />,
    );
    expect(html).toContain("Amp");
    expect(html).toContain("v0.13.0");
    expect(html).toContain("Sourcegraph");
    expect(html).toContain("Apache-2.0");
    expect(html).toContain("Binary");
    expect(html).toContain(demoRegistryAgent.artifact);
    expect(html).toContain("Verified SHA-256");
    expect(html).toContain(demoRegistryAgent.sha256);
    expect(html).toContain("AMP_API_KEY");
    expect(html).toContain("Auto");
    expect(html).toContain("Linux (bwrap)");
    expect(html).toContain("macOS (sandbox-exec)");
    expect(html).toContain("Off");
    expect(html).toContain("Recorded as an owner-only install_agent approval in Proof.");
    expect(html).toContain("Install on Home (PC)");
    expect(html).toContain("Cancel");
    expect(html).not.toContain("Install without SHA-256 verification");
    expect(html).not.toContain("Allow package manager (--ignore-scripts)");
  });

  it("requires opt-in toggle and disables primary button for unverified binaries and package managers", () => {
    const unverifiedHtml = renderToStaticMarkup(
      <RegistryTrustSheet
        visible
        mode="install"
        device="Home (PC)"
        agent={demoRegistryUnverifiedAgent}
        onClose={() => undefined}
        onDone={() => undefined}
      />,
    );
    expect(unverifiedHtml).toContain("Unverified binary");
    expect(unverifiedHtml).toContain("Install without SHA-256 verification");
    expect(unverifiedHtml).toContain('<button type="button" disabled="">Install on Home (PC)</button>');

    const pkgHtml = renderToStaticMarkup(
      <RegistryTrustSheet
        visible
        mode="install"
        device="Home (PC)"
        agent={demoRegistryPackageAgent}
        onClose={() => undefined}
        onDone={() => undefined}
      />,
    );
    expect(pkgHtml).toContain("Allow package manager (--ignore-scripts)");
    expect(pkgHtml).toContain('<button type="button" disabled="">Install on Home (PC)</button>');
  });

  it("renders version arrow and Update button in update mode", () => {
    const html = renderToStaticMarkup(
      <RegistryTrustSheet
        visible
        mode="update"
        device="Home (PC)"
        agent={demoRegistryAgent}
        instance={demoRegistryInstance}
        onClose={() => undefined}
        onDone={() => undefined}
      />,
    );
    expect(html).toContain("v0.12.0 → v0.13.0");
    expect(html).toContain("Update on Home (PC)");
  });

  it("renders trusted CDN icons via SvgUri and falls back to initials for untrusted hosts", () => {
    const trustedHtml = renderToStaticMarkup(
      <RegistryAgentIcon name="Amp" icon="https://cdn.agentclientprotocol.com/registry/v1/latest/amp-acp.svg" />,
    );
    expect(trustedHtml).toContain('data-svg-uri="https://cdn.agentclientprotocol.com/registry/v1/latest/amp-acp.svg"');

    const untrustedHtml = renderToStaticMarkup(<RegistryAgentIcon name="Amp Code" icon="https://evil.test/amp.svg" />);
    expect(untrustedHtml).not.toContain("data-svg-uri");
    expect(untrustedHtml).toContain("AC");
  });
});

describe("Registry UI integration across Providers screens", () => {
  beforeEach(() => {
    mockState.providersPage = withAcpPage;
    mockState.registryPage = demoRegistryPage;
    mockState.registryPending = false;
    mockState.registryLoading = false;
    mockState.registryError = null;
    mockState.pressables.clear();
  });

  it("renders update badge chips in ProvidersScreen", () => {
    const nav = { navigate: vi.fn() } as unknown as Parameters<typeof ProvidersScreen>[0]["navigation"];
    const route = { key: "Providers", name: "Providers" } as unknown as Parameters<typeof ProvidersScreen>[0]["route"];
    const html = renderToStaticMarkup(<ProvidersScreen navigation={nav} route={route} />);
    expect(html).toContain('data-chip="Update v0.13.0"');
    expect(html).toContain('data-tone="needsYou"');
  });

  it("renders Registry section and Update button in ProviderDetailScreen when registry info is present", () => {
    const nav = { navigate: vi.fn(), goBack: vi.fn() } as unknown as Parameters<typeof ProviderDetailScreen>[0]["navigation"];
    const route = {
      key: "ProviderDetail",
      name: "ProviderDetail",
      params: { device: "Home (PC)", id: "amp-acp", label: "Amp" },
    } as unknown as Parameters<typeof ProviderDetailScreen>[0]["route"];
    const html = renderToStaticMarkup(<ProviderDetailScreen navigation={nav} route={route} />);
    expect(html).toContain("<h2>Registry</h2>");
    expect(html).toContain("amp-acp");
    expect(html).toContain("v0.12.0");
    expect(html).toContain("Binary");
    expect(html).toContain("Verified");
    expect(html).toContain("Auto");
    expect(html).toContain("Update to v0.13.0");

    const plainRoute = {
      key: "ProviderDetail",
      name: "ProviderDetail",
      params: { device: "Home (PC)", id: "personal", label: "Personal Claude" },
    } as unknown as Parameters<typeof ProviderDetailScreen>[0]["route"];
    expect(renderToStaticMarkup(<ProviderDetailScreen navigation={nav} route={plainRoute} />)).not.toContain("<h2>Registry</h2>");
  });

  it("renders Local ACP command button, ACP Registry search, agent cards, external link, and Added state in AddProviderScreen", () => {
    const nav = { replace: vi.fn() } as unknown as Parameters<typeof AddProviderScreen>[0]["navigation"];
    const route = { key: "AddProvider", name: "AddProvider" } as unknown as Parameters<typeof AddProviderScreen>[0]["route"];
    mockState.openUrlSpy.mockClear();
    mockState.inBackgroundSpy.mockClear();
    const html = renderToStaticMarkup(<AddProviderScreen navigation={nav} route={route} />);
    expect(html).toContain("Local ACP command");
    expect(html).toContain('placeholder="Search ACP Registry…"');
    expect(html).toContain("ACP Registry");
    expect(html).toContain("Amp");
    expect(html).toContain("Package Agent");
    expect(html).toContain("Raw Binary Agent");
    expect(html).toContain('<button type="button" disabled="">Added</button>');
    expect(html).toContain('<button type="button">Add</button>');
    mockState.pressables.get("Open Amp website")?.();
    expect(mockState.openUrlSpy).toHaveBeenCalledWith("https://ampcode.com");
    expect(mockState.inBackgroundSpy).toHaveBeenCalledTimes(1);
  });

  it("renders ACP Registry loading, error, and empty states in AddProviderScreen", () => {
    const nav = { replace: vi.fn() } as unknown as Parameters<typeof AddProviderScreen>[0]["navigation"];
    const route = { key: "AddProvider", name: "AddProvider" } as unknown as Parameters<typeof AddProviderScreen>[0]["route"];

    mockState.registryPending = true;
    mockState.registryPage = undefined;
    expect(renderToStaticMarkup(<AddProviderScreen navigation={nav} route={route} />)).toContain("Loading ACP Registry…");

    mockState.registryPending = false;
    mockState.registryError = new Error("Runner offline");
    const errHtml = renderToStaticMarkup(<AddProviderScreen navigation={nav} route={route} />);
    expect(errHtml).toContain("Runner offline");
    expect(errHtml).toContain("Try again");

    mockState.registryError = null;
    mockState.registryPage = { agents: [], total: 0 };
    expect(renderToStaticMarkup(<AddProviderScreen navigation={nav} route={route} />)).toContain(
      "No compatible ACP Registry agents available for this device.",
    );
  });
});
