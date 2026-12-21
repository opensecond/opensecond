import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ConnectionView } from "@/api";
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
  default: ({ children }: Props) => <svg>{children}</svg>,
  Path: ({ stroke }: { stroke?: string }) => <path stroke={stroke} />,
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
  SettingsSwitch: ({ label, value, disabled, testID }: { label: string; value: boolean; disabled?: boolean; testID?: string }) => (
    <input type="checkbox" data-testid={testID} aria-label={label} checked={value} disabled={disabled} readOnly />
  ),
}));

const { AppsByApp, BrowseRow, PrivacyWall, Segments, TextTabs } = await import("./AppsParts");

const conn = (id: string, connector: string, account: string, extra: Partial<ConnectionView> = {}): ConnectionView => ({
  id,
  kind: "app",
  connector,
  label: appName(connector),
  account,
  spaces: [1],
  state: "connected",
  auth: "connected",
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

  it("marks an app you have as Added in green, and offers Connect while it waits on you", () => {
    const [added] = groupConnections([conn("gcal", "gcal", "Personal")], null, "app");
    const addedHtml = renderToStaticMarkup(<BrowseRow section={added!} onConnect={() => undefined} />);
    expect(addedHtml).toContain("Added");
    expect(addedHtml).toContain("#1F7A4D");
    expect(addedHtml).not.toContain("Connect");

    const [waiting] = groupConnections([conn("notion", "notion", "Northwind", { state: "needs_you", auth: "expired" })], null, "app");
    const waitingHtml = renderToStaticMarkup(<BrowseRow section={waiting!} onConnect={() => undefined} />);
    expect(waitingHtml).toContain('data-testid="apps-connect-app:notion"');
    expect(waitingHtml).toContain("Connect");
  });
});
