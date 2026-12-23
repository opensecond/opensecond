import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ConnectionView } from "@/api";
import { browseSections } from "./catalog";
import { appName, groupConnections } from "./model";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
function box(tag: "div" | "span") {
  function Box({ children, testID, accessibilityLabel, accessibilityState, style }: Props) {
    const flat = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    const Tag = tag;
    const selected = (accessibilityState as { selected?: boolean; checked?: boolean } | undefined) ?? {};
    return (
      <Tag
        data-testid={testID}
        aria-label={accessibilityLabel}
        aria-selected={selected.selected}
        aria-checked={selected.checked}
        data-style={flat ? JSON.stringify(flat) : undefined}
      >
        {children}
      </Tag>
    );
  }
  return Box;
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: box("div"),
  Pressable: box("div"),
}));

vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: Props) => <svg data-testid={testID}>{children}</svg>,
  Path: ({ stroke, fill }: { stroke?: string; fill?: string }) => <path stroke={stroke} fill={fill} />,
  Rect: ({ fill }: { fill?: string }) => <rect fill={fill} />,
  Stop: ({ stopColor }: { stopColor?: string }) => <stop stopColor={stopColor} />,
  ...Object.fromEntries(
    ["Defs", "G", "LinearGradient", "Mask", "RadialGradient"].map((n) => [n, ({ children }: Props) => <g>{children}</g>]),
  ),
}));

const colors = {
  text: "#1B1712",
  textSecondary: "#645B50",
  textTertiary: "#706659",
  surfaceL2: "#FFFFFF",
  surfaceL3: "#F4F0E9",
  controlEdge: "#E2DBCF",
  borderHeavy: "#D6CEC1",
  statusSuccess: "#1F7A4D",
};
const warm = {
  sun: "#FFB84D",
  waitingInk: "#1B1712",
  okDot: "#3BA56E",
  track: "rgba(40, 28, 12, 0.10)",
  glassEdge: "rgba(40, 28, 12, 0.10)",
  glassShadow: "#3C280A",
  mintBg: "#E9F7F0",
  mintLine: "rgba(31, 122, 77, 0.18)",
  mintInk: "#17603C",
  mintSub: "#3F5A4C",
};

vi.mock("@/theme", () => ({
  useTheme: () => ({ scheme: "light", colors, warm }),
  warmChrome: () => warm,
}));

vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role, name }: { role: string; name: string }) => <b data-role={role} aria-label={name} />,
  Text: box("span"),
}));

vi.mock("@/ui/SettingsCard", () => ({
  SettingsCard: ({ children, testID }: Props) => <section data-testid={testID}>{children}</section>,
  SettingsLabel: ({ children, note }: Props & { note?: string }) => <h2>{[children, note]}</h2>,
  SettingsSwitch: ({ label, value, disabled, testID }: { label: string; value: boolean; disabled?: boolean; testID?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={label} checked={value} disabled={disabled} readOnly />
  ),
}));

const { AppsByApp, BrowseCatalog, PrivacyWall, Segments, SpaceCard, TextTabs } = await import("./AppsParts");

const conn = (id: string, connector: string, account: string, extra: Partial<ConnectionView> = {}): ConnectionView => ({
  id,
  kind: "app",
  connector,
  label: appName(connector),
  account,
  spaces: [1],
  state: "connected",
  auth: "connected",
  actionsThisWeek: 0,
  groups: [],
  ...extra,
});

describe("the Apps page", () => {
  it("raises the picked segment and mutes each count after its name", () => {
    const html = renderToStaticMarkup(
      <Segments
        testID="apps-view"
        accessibilityLabel="Your apps or browse"
        value="yours"
        onChange={() => undefined}
        options={[
          { value: "yours", label: "Yours", count: 9 },
          { value: "browse", label: "Browse" },
        ]}
      />,
    );
    expect(html).toContain('data-testid="apps-view-yours" aria-label="Yours, 9" aria-selected="true"');
    expect(html).toContain('data-testid="apps-view-browse" aria-label="Browse" aria-selected="false"');
    expect(html).toContain(">9<");
  });

  it("underlines the picked text tab in ink", () => {
    const html = renderToStaticMarkup(
      <TextTabs
        accessibilityLabel="Group apps"
        value="app"
        onChange={() => undefined}
        options={[
          { value: "space", label: "By space" },
          { value: "app", label: "By app" },
        ]}
      />,
    );
    expect(html).toContain('data-testid="apps-by-app-underline"');
    expect(html).not.toContain("apps-by-space-underline");
  });

  it("groups an app's accounts under one row with their sand table, and a green dot while they work", () => {
    const sections = groupConnections(
      [conn("gmail:home", "gmail", "Personal"), conn("gmail:work", "gmail", "Northstar"), conn("slack", "slack", "Northstar workspace")],
      null,
      "app",
    );
    const html = renderToStaticMarkup(<AppsByApp sections={sections} />);
    expect(html).toContain("Gmail");
    expect(html).toContain(" · 2 accounts");
    expect(html).toContain("All connected");
    expect(html).toContain("Personal, Connected");
    expect(html).toContain("Northstar, Connected");
    expect(html).toContain("#F4F0E9"); // the inset sand table
    expect(html).toContain("Northstar workspace");
    expect(html).toContain("#3BA56E"); // the green dot
  });

  it("draws the privacy wall in mint with the guard and its shield, Local only and its switch", () => {
    const html = renderToStaticMarkup(
      <PrivacyWall title="WhatsApp / iMessage" localOnly line="Read on your computer only" disabled={false} onChange={() => undefined} />,
    );
    expect(html).toContain('data-testid="apps-privacy-wall"');
    expect(html).toContain("#E9F7F0");
    expect(html).toContain("rgba(31, 122, 77, 0.18)");
    expect(html).toContain('data-role="guard"');
    expect(html).toContain('stroke="#17603C"');
    expect(html).toContain("WhatsApp / iMessage");
    expect(html).toContain("Local only");
    expect(html).toContain('data-testid="apps-local-only"');
  });

  it("heads each app with its own logo and Desktop's name for it", () => {
    const sections = groupConnections([conn("provider:acp", "acp", "Maya", { kind: "ai" }), conn("github", "github", "maya")], null, "app");
    const html = renderToStaticMarkup(<AppsByApp sections={sections} />);
    expect(html).toContain("Antigravity");
    expect(html).not.toContain("Acp");
    expect(html).toContain('data-testid="brand-antigravity"');
    expect(html).toMatch(/data-testid="brand-github"><path fill="#1B1712"/); // one colour: the theme's ink
  });

  it("gives an MCP server named after an app that app's logo", () => {
    const [section] = groupConnections([conn("mcp:linear", "mcp", "Northstar", { kind: "mcp" })], null, "space");
    expect(renderToStaticMarkup(<SpaceCard section={section!} />)).toContain('data-testid="brand-linear"');
  });
});

describe("Browse", () => {
  const browse = (connections: ConnectionView[] | undefined, query = "") =>
    renderToStaticMarkup(<BrowseCatalog sections={browseSections(null, connections)} query={query} onConnect={() => undefined} />);

  it("lists the whole catalog by category: what you have Added in green, the rest there to add", () => {
    const html = browse([conn("google-calendar:1", "google-calendar", "Personal")]);
    expect(html.match(/data-testid="apps-browse-/g)).toHaveLength(25);
    expect(html).toContain("Mail and calendar");
    expect(html).toContain('aria-label="Google Calendar added"');
    expect(html).toContain("#1F7A4D");
    expect(html).not.toContain('aria-label="Add Google Calendar"');
    expect(html).toContain('aria-label="Add Slack"');
    for (const brand of ["gmail", "googlecalendar", "slack", "whatsapp", "github", "figma", "claude", "openai", "antigravity", "chrome"])
      expect(html).toContain(`data-testid="brand-${brand}"`);
  });

  it("offers Connect while an app waits on you, and says why", () => {
    const html = browse([conn("mcp:notion", "mcp", "Northwind", { kind: "mcp", state: "needs_you", auth: "expired" })]);
    expect(html).toContain('data-testid="apps-connect-notion"');
    expect(html).toContain("Sign in again");
  });

  it("marks nothing until your accounts are read", () => {
    const html = browse(undefined);
    expect(html).toContain("Gmail");
    expect(html).not.toContain("Added");
    expect(html).not.toContain('aria-label="Add ');
  });

  it("searches every app, not only yours, and says so when none matches", () => {
    const html = browse([], "calendar");
    expect(html).toContain("Google Calendar");
    expect(html).toContain("Outlook");
    expect(html).not.toContain("Slack");
    expect(browse([], "zebra")).toContain("No app matches “zebra”");
  });
});
