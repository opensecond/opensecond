import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: {}, hairlineWidth: 0.5 },
  View: ({ children, testID, style }: { children?: ReactNode; testID?: string; style?: unknown }) => (
    <div data-testid={testID} data-style={JSON.stringify([style].flat())}>
      {children}
    </div>
  ),
  Pressable: ({ children, accessibilityLabel, style }: { children?: ReactNode; accessibilityLabel?: string; style: unknown }) => (
    <button
      aria-label={accessibilityLabel}
      data-style={JSON.stringify(Object.assign({}, ...(style as (s: { pressed: boolean }) => object[])({ pressed: false })))}
    >
      {children}
    </button>
  ),
}));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 62, bottom: 34, left: 0, right: 0 }) }));
vi.mock("react-native-svg", () => {
  const Pass = ({ children }: { children?: ReactNode }) => <>{children}</>;
  return {
    default: Pass,
    Defs: Pass,
    LinearGradient: Pass,
    Rect: () => null,
    Stop: ({ stopColor, stopOpacity }: { stopColor: string; stopOpacity: number }) => <i data-stop={`${stopColor} ${stopOpacity}`} />,
  };
});
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    colors: { background: "#F8F6F2", controlFill: "#F3EEE5", surfaceL4: "#EFE7D9", borderDefault: "#E7E1D7" },
    warm: { circle: 44 },
    spacing: { lg: 16 },
  }),
}));
vi.mock("./Text", () => ({ Text: ({ children }: { children?: ReactNode }) => <span>{children}</span> }));

const { FloatingTopBar, floatingBarBottom, floatingTopInset, topVeil } = await import("./FloatingTopBar");
const { SuggestionChips } = await import("./SuggestionChips");

/** How much of the page the veil hides at `y`, read off its gradient. */
function hiddenAt(veil: ReturnType<typeof topVeil>, y: number): number {
  const at = y / veil.height;
  const next = veil.stops.findIndex((s) => s.offset >= at);
  if (next === -1) return 0;
  if (next === 0) return veil.stops[0]!.opacity;
  const [a, b] = [veil.stops[next - 1]!, veil.stops[next]!];
  return a.opacity + ((b.opacity - a.opacity) * (at - a.offset)) / (b.offset - a.offset);
}

describe("the veil under the floating top bar", () => {
  // No safe area (a page sheet), a home-button phone, a notch, the Dynamic Island.
  it.each([12, 20, 47, 62])("hides what passes behind the pills, and is all but gone where a page at rest starts (top %i)", (top) => {
    const veil = topVeil(top);
    const foot = floatingBarBottom(top);
    for (let y = 0; y <= foot; y += 2) expect(hiddenAt(veil, y)).toBeGreaterThanOrEqual(0.94);
    expect(hiddenAt(veil, floatingTopInset(top))).toBeLessThan(0.15);
    expect(hiddenAt(veil, veil.height)).toBeCloseTo(0);
  });

  it("fades one way, with no step in it", () => {
    const { stops } = topVeil(62, 44, 40);
    for (let i = 1; i < stops.length; i++) {
      expect(stops[i]!.offset).toBeGreaterThan(stops[i - 1]!.offset);
      expect(stops[i]!.opacity).toBeLessThan(stops[i - 1]!.opacity);
    }
  });

  it("is solid behind the bars a room pins under it, so no line shows between or beside them", () => {
    const pinned = topVeil(62, 44, 80);
    for (let y = 0; y <= floatingBarBottom(62) + 80; y += 2) expect(hiddenAt(pinned, y)).toBeCloseTo(1);
    expect(pinned.height).toBe(topVeil(62).height + 80);
    expect(topVeil(62, 44, -10)).toEqual(topVeil(62));
  });

  it("is drawn in the page's ground, to the height asked for, from the sheet's own top when it is in one", () => {
    const page = renderToStaticMarkup(<FloatingTopBar testID="bar" ground="#FFFFFF" below={40} />);
    expect(page).toContain(`&quot;height&quot;:${topVeil(62, 44, 40).height}`);
    expect(page).toContain('data-stop="#FFFFFF 1"');
    const sheet = renderToStaticMarkup(<FloatingTopBar insetTop={12} />);
    expect(sheet).toContain(`&quot;height&quot;:${topVeil(12).height}`);
    expect(sheet).toContain("&quot;top&quot;:16");
    expect(sheet).toContain('data-stop="#F8F6F2 1"');
  });
});

describe("the suggestion chips", () => {
  it("keep the same air around words that wrap, and more between chips than a hairline", () => {
    const html = renderToStaticMarkup(<SuggestionChips testID="chips" suggestions={["Short", "Long ".repeat(20)]} onPick={() => {}} />);
    const gap = Number(/data-testid="chips" data-style="[^"]*&quot;gap&quot;:(\d+)/.exec(html)?.[1]);
    expect(gap).toBeGreaterThanOrEqual(8);
    const chips = [...html.matchAll(/<button [^>]*data-style="([^"]*)"/g)].map((m) => JSON.parse(m[1]!.replaceAll("&quot;", '"')));
    expect(chips).toHaveLength(2);
    for (const chip of chips) {
      expect(chip).toMatchObject({ minHeight: 44, maxWidth: "100%" });
      expect(chip.paddingVertical).toBeGreaterThanOrEqual(10);
      expect(chip).not.toHaveProperty("height");
    }
  });
});
