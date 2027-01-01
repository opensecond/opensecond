import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginDescriptor } from "@opensecond/api-types";
import { builtInTheme } from "@/theme/builtIn";
import { themeFor } from "@/theme/ThemeProvider";
import { ExtensionsSection } from "./ExtensionsSection";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const mocks = vi.hoisted(() => ({
  plugins: [] as PluginDescriptor[],
  isPending: false,
  isError: false,
  mutate: vi.fn(),
  toggleHandlers: new Map<string, (next: boolean) => void>(),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios", select: <T,>(s: { ios?: T; default?: T }) => s.ios ?? s.default },
  StyleSheet: { hairlineWidth: 0.5, create: <T extends Record<string, unknown>>(s: T) => s },
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextInput: ({ value, placeholder }: { value?: string; placeholder?: string }) => (
    <input readOnly value={value ?? ""} placeholder={placeholder} />
  ),
  Pressable: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  Switch: ({
    value,
    onValueChange,
    accessibilityLabel,
  }: {
    value: boolean;
    onValueChange: (next: boolean) => void;
    accessibilityLabel?: string;
  }) => {
    if (accessibilityLabel) mocks.toggleHandlers.set(accessibilityLabel, onValueChange);
    return <input type="checkbox" readOnly checked={value} aria-label={accessibilityLabel} />;
  },
}));

vi.mock("@/theme", () => ({
  useTheme: () => themeFor("light", builtInTheme.tokens),
}));

vi.mock("./FloatingPage", () => ({
  SearchField: ({ value, placeholder }: { value: string; placeholder?: string }) => (
    <input readOnly value={value} placeholder={placeholder} />
  ),
}));

vi.mock("@/ui", () => ({
  PickChip: ({ label }: { label: string }) => <button type="button">{label}</button>,
  ListRow: ({ title, subtitle, trailing }: { title: string; subtitle?: string; trailing?: ReactNode }) => (
    <div>
      <span>{title}</span>
      {subtitle ? <span>{subtitle}</span> : null}
      {trailing}
    </div>
  ),
  Section: ({ title, children }: { title?: string; children?: ReactNode }) => (
    <section>
      {title ? <h3>{title}</h3> : null}
      {children}
    </section>
  ),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Toggle: ({ value, onChange, label }: { value: boolean; onChange: (next: boolean) => void; label: string }) => {
    mocks.toggleHandlers.set(label, onChange);
    return <input type="checkbox" readOnly checked={value} aria-label={label} />;
  },
}));

vi.mock("@/state/queries", () => ({
  usePlugins: () => ({
    data: { plugins: mocks.plugins },
    isPending: mocks.isPending,
    isError: mocks.isError,
    error: new Error("failed"),
  }),
  useSetBuiltinPluginEnabled: () => ({
    mutate: mocks.mutate,
    isPending: false,
    isError: false,
    variables: undefined,
    error: null,
  }),
}));

function makePlugin(id: string, name: string, enabled: boolean): PluginDescriptor {
  return {
    id,
    name,
    version: "0.1.0",
    description: `${name} description`,
    source: "builtin",
    enabled,
    defaultEnabled: enabled,
    capabilities: [],
    hooks: [],
    migrations: [],
    uiSlots: [],
    routePrefix: enabled ? `/api/${id}` : null,
    settingsSchema: null,
    health: { status: enabled ? "healthy" : "disabled", consecutiveFailures: 0, totalFailures: 0 },
  };
}

describe("ExtensionsSection (Mobile)", () => {
  beforeEach(() => {
    mocks.toggleHandlers.clear();
    mocks.mutate.mockReset();
    mocks.isPending = false;
    mocks.isError = false;
    mocks.plugins = [makePlugin("memory", "Memory", true), makePlugin("tasks", "Tasks", false)];
  });

  it("renders grouped built-in extensions with enabled counts and triggers live toggle mutation", () => {
    const html = renderToStaticMarkup(<ExtensionsSection />);
    expect(html).toContain("All (2)");
    expect(html).toContain("Enabled (1)");
    expect(html).toContain("Productivity &amp; Work");
    expect(html).toContain("Assistant &amp; Cognition");
    expect(html).toContain("Tasks");
    expect(html).toContain("Memory");
    expect(html).toContain("Essential");

    const toggleTasks = mocks.toggleHandlers.get("Toggle Tasks");
    expect(toggleTasks).toBeDefined();
    toggleTasks?.(true);
    expect(mocks.mutate).toHaveBeenCalledWith({ id: "tasks", enabled: true });
  });
});
