import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; accessibilityRole?: string; style?: unknown } & Record<
  string,
  unknown
>;
function Box({ children, testID, accessibilityLabel, accessibilityRole, style }: Props) {
  const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
  return (
    <div data-testid={testID} aria-label={accessibilityLabel} role={accessibilityRole} data-style={flat ? JSON.stringify(flat) : undefined}>
      {children}
    </div>
  );
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: Box,
  Pressable: Box,
  Switch: ({ value, accessibilityLabel, trackColor }: { value: boolean; accessibilityLabel: string; trackColor: { true: string } }) => (
    <input type="checkbox" aria-label={accessibilityLabel} checked={value} data-on={trackColor.true} readOnly />
  ),
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "light",
    colors: {
      background: "#F8F6F2",
      surface: "#FFFFFF",
      surfaceL2: "#FFFFFF",
      surfaceL3: "#F4F0E9",
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      borderDefault: "#E7E1D7",
      controlEdge: "#E2DBCF",
    },
    warm: { glassEdge: "rgba(40, 28, 12, 0.10)", okDot: "#3BA56E" },
  }),
}));

vi.mock("./Icon", () => ({ Icon: ({ name }: { name: string }) => <i data-icon={name} /> }));
vi.mock("./Text", () => ({ Text: ({ children }: Props) => <span>{children}</span> }));

const { SettingsCard, SettingsLabel, SettingsRow, SettingsSwitch, sandFill } = await import("./SettingsCard");

describe("grouped settings cards", () => {
  it("fills a search field and an icon tile with sand: the paper by day, the raised charcoal by night", () => {
    const colors = { background: "#F8F6F2", surface: "#181715" };
    expect(sandFill("light", colors)).toBe("#F8F6F2");
    expect(sandFill("dark", colors)).toBe("#181715");
  });

  it("puts a hairline between rows, none before the first, on a white card with a hairline edge", () => {
    const html = renderToStaticMarkup(
      <SettingsCard testID="card" inset={55}>
        <SettingsRow key="a" icon="sparkles-outline" title="Ember" subtitle="Name, busy mode" onPress={() => undefined} />
        <SettingsRow key="b" icon="sunny-outline" title="Appearance" />
      </SettingsCard>,
    );
    expect(html).toContain("#FFFFFF");
    expect(html).toContain("rgba(40, 28, 12, 0.10)");
    expect(html.match(/marginLeft&quot;:55/g)?.length).toBe(1);
  });

  it("draws a row's icon in a sand tile, its line under it, a value and the chevron when it opens a page", () => {
    const html = renderToStaticMarkup(
      <SettingsRow icon="grid-outline" title="Apps" subtitle="Every app account" meta="9" onPress={() => undefined} />,
    );
    expect(html).toContain('role="button"');
    expect(html).toContain('aria-label="Apps, Every app account, 9"');
    expect(html).toContain('data-icon="grid-outline"');
    expect(html).toContain("#F8F6F2");
    expect(html).toContain('data-icon="chevron-forward"');
  });

  it("leaves the chevron off a row that opens nothing, and the tile off a plain row", () => {
    const still = renderToStaticMarkup(<SettingsRow icon="notifications-outline" title="Push notifications" />);
    expect(still).not.toContain("chevron-forward");
    const plain = renderToStaticMarkup(<SettingsRow variant="plain" icon="grid-outline" title="Apps" onPress={() => undefined} />);
    expect(plain).not.toContain("#F8F6F2");
    expect(plain).toContain("chevron-forward");
  });

  it("labels a section with a faint note, and turns a switch green when on", () => {
    expect(renderToStaticMarkup(<SettingsLabel note="2 apps">Active grants</SettingsLabel>)).toContain("2 apps");
    expect(renderToStaticMarkup(<SettingsSwitch label="Local only" value onChange={() => undefined} />)).toContain('data-on="#3BA56E"');
  });
});
