import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { GroupAvatarFace } from "./groupAvatarModel";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; style?: unknown } & Record<string, unknown>;

const themeState = { scheme: "dark" as "dark" | "light" };

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID, style }: Props) => (
    <div data-testid={testID} data-style={style ? JSON.stringify(style) : undefined}>
      {children}
    </div>
  ),
}));

vi.mock("react-native-svg", () => ({
  default: ({ children, testID, width, height }: Props) => (
    <svg data-testid={testID} width={width as number} height={height as number}>
      {children}
    </svg>
  ),
  Circle: ({ stroke, strokeDasharray, strokeDashoffset }: { stroke?: string; strokeDasharray?: string; strokeDashoffset?: number }) => (
    <circle stroke={stroke} strokeDasharray={strokeDasharray} strokeDashoffset={strokeDashoffset} />
  ),
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: themeState.scheme,
    colors: { textTertiary: themeState.scheme === "dark" ? "#94908A" : "#706659" },
    warm:
      themeState.scheme === "dark"
        ? {
            sun: "#FFB84D",
            okDot: "#5FC48D",
            ringNeeds: "#FFB84D",
            ringMoving: "#5FC48D",
            ringUpNext: "rgba(255, 255, 255, 0.24)",
            ringTrack: "#2A2A2A",
          }
        : {
            sun: "#FFB84D",
            okDot: "#3BA56E",
            ringNeeds: "#FFB84D",
            ringMoving: "#3BA56E",
            ringUpNext: "rgba(40, 28, 12, 0.20)",
            ringTrack: "#E7E1D7",
          },
  }),
}));

vi.mock("./Text", () => ({
  Text: ({ children, testID, style }: Props) => (
    <span data-testid={testID} data-style={style ? JSON.stringify(style) : undefined}>
      {children}
    </span>
  ),
}));

vi.mock("./TeammateAvatar", () => ({
  TeammateAvatar: ({ role, name, size, frame }: { role: string; name: string; size?: number; frame?: string }) => (
    <b data-role={role} data-name={name} data-size={Math.round(size ?? 0)} data-frame={frame} />
  ),
}));

const { GroupAvatar } = await import("./GroupAvatar");

const sampleFaces: readonly GroupAvatarFace[] = [
  { id: "theo", name: "Theo", role: "coder", lookKey: "coder:A2", isLead: true },
  { id: "elena", name: "Elena", role: "scout", lookKey: "scout:C5", isLead: false },
  { id: "sam", name: "Sam", role: "everyday", lookKey: "everyday:B3", isLead: false },
  { id: "noah", name: "Noah", role: "guard", lookKey: "guard:D4", isLead: false },
  { id: "maya", name: "Maya", role: "lead", lookKey: "lead:A1", isLead: false },
];

describe("GroupAvatar component", () => {
  it("renders a # glyph inside the neutral track ring when the group has no agents", () => {
    themeState.scheme = "dark";
    const html = renderToStaticMarkup(<GroupAvatar testID="ga-empty" faces={[]} />);
    expect(html).toContain('data-testid="ga-empty-ring"');
    expect(html).toContain('stroke="#2A2A2A"');
    expect(html).toContain('data-testid="ga-empty-hash"');
    expect(html).toContain(">#<");
    expect(html).not.toContain("data-role=");
  });

  it("renders up to 4 native-framed agent faces inside the ring", () => {
    themeState.scheme = "dark";
    for (const count of [1, 2, 3, 4] as const) {
      const html = renderToStaticMarkup(<GroupAvatar testID={`ga-${count}`} faces={sampleFaces.slice(0, count)} />);
      expect(html).not.toContain("ga-hash");
      expect((html.match(/data-frame="native"/g) ?? []).length).toBe(count);
    }
    const capped = renderToStaticMarkup(<GroupAvatar testID="ga-5" faces={sampleFaces} />);
    expect((capped.match(/data-frame="native"/g) ?? []).length).toBe(4);
    expect(capped).not.toContain('data-name="Maya"');
  });

  it("maps issue ring segments to amber, green, and grey in both dark and light themes", () => {
    const segments = [
      { state: "needs" as const, dashArray: "40 170", dashOffset: -4 },
      { state: "moving" as const, dashArray: "40 170", dashOffset: -46 },
      { state: "waiting" as const, dashArray: "40 170", dashOffset: -88 },
      { state: "paused" as const, dashArray: "40 170", dashOffset: -130 },
    ];

    themeState.scheme = "dark";
    const dark = renderToStaticMarkup(<GroupAvatar testID="ga-dark" faces={sampleFaces.slice(0, 3)} segments={segments} />);
    expect(dark).toContain('stroke="#FFB84D"');
    expect(dark).toContain('stroke="#5FC48D"');
    expect((dark.match(/stroke="rgba\(255, 255, 255, 0\.24\)"/g) ?? []).length).toBe(2);

    themeState.scheme = "light";
    const light = renderToStaticMarkup(<GroupAvatar testID="ga-light" faces={sampleFaces.slice(0, 3)} segments={segments} />);
    expect(light).toContain('stroke="#FFB84D"');
    expect(light).toContain('stroke="#3BA56E"');
    expect((light.match(/stroke="rgba\(40, 28, 12, 0\.20\)"/g) ?? []).length).toBe(2);
  });

  it("omits the ring svg when showRing is false (chat header mode)", () => {
    themeState.scheme = "light";
    const header = renderToStaticMarkup(<GroupAvatar testID="ga-hdr" faces={sampleFaces.slice(0, 2)} size={28} showRing={false} />);
    expect(header).not.toContain("ga-hdr-ring");
    expect(header).not.toContain("<svg");
    expect((header.match(/data-frame="native"/g) ?? []).length).toBe(2);
  });
});
