import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const pressed = vi.hoisted(() => new Map<string, () => void>());

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;
function box({ children, testID, accessibilityLabel, accessibilityState, onPress, style }: Props) {
  if (testID && typeof onPress === "function") pressed.set(testID, onPress as () => void);
  const checked = (accessibilityState as { checked?: boolean } | undefined)?.checked;
  return (
    <div data-testid={testID} aria-label={accessibilityLabel} aria-checked={checked} data-style={style ? JSON.stringify(style) : undefined}>
      {children}
    </div>
  );
}

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: {} },
  View: box,
  Pressable: box,
}));

vi.mock("react-native-svg", () => {
  const shape = (tag: string) =>
    function Shape({ children, fill }: { children?: ReactNode; fill?: string }) {
      return (
        <g data-shape={tag} data-fill={fill}>
          {children}
        </g>
      );
    };
  return {
    default: ({ children }: Props) => <svg>{children}</svg>,
    Circle: shape("circle"),
    Defs: shape("defs"),
    G: shape("g"),
    LinearGradient: shape("linear"),
    Path: shape("path"),
    RadialGradient: shape("radial"),
    Rect: shape("rect"),
    Stop: ({ stopColor }: { stopColor?: string }) => <stop stopColor={stopColor} />,
  };
});

vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));

vi.mock("@/theme", () => ({
  useTheme: () => ({ colors: { textSecondary: "#645B50" }, warm: { sun: "#FFB84D", sunInk: "#1B1712" } }),
}));

vi.mock("@/ui", () => ({
  CRESCENT: "M0 0Z",
  Icon: ({ name, weight }: { name: string; weight?: string }) => <i data-icon={name} data-weight={weight} />,
  TeammateAvatar: ({ role, size }: { role: string; size: number }) => <b data-role={role} data-size={size} />,
  Text: ({ children }: Props) => <span>{children}</span>,
}));

const { DayScene, DaySwitch } = await import("./DayScene");

describe("the Morning/Evening card", () => {
  it("draws a blue Morning sky with two of the cast and no stars", () => {
    const html = renderToStaticMarkup(<DayScene width={356} evening={false} />);
    expect(html).toContain('data-testid="profile-scene-morning"');
    expect(html).toContain('stop-color="#8FD0FB"');
    expect(html).toContain('data-role="lead" data-size="80"');
    expect(html).toContain('data-role="coder" data-size="54"');
    expect(html).not.toContain('data-fill="#FFD27A"');
  });

  it("draws a dusk Evening sky with stars, the moon and a lit window, scaled to the card", () => {
    const html = renderToStaticMarkup(<DayScene width={178} evening />);
    expect(html).toContain('data-testid="profile-scene-evening"');
    expect(html).toContain('stop-color="#1C2154"');
    expect(html).toContain('data-fill="#FFD98C"');
    expect(html).toContain('data-fill="#FFD27A"');
    expect(html).toContain('data-role="lead" data-size="40"');
  });

  it("fills the light showing now with the sun, and a tap on the other picks it", () => {
    const onPick = vi.fn();
    const html = renderToStaticMarkup(<DaySwitch evening={false} onPick={onPick} />);
    expect(html).toContain('data-testid="profile-light-morning" aria-label="Morning" aria-checked="true"');
    expect(html).toContain('data-testid="profile-light-evening" aria-label="Evening" aria-checked="false"');
    expect(html).toContain('data-icon="sunny-outline" data-weight="fill"');
    expect(html).toContain("#FFB84D");
    pressed.get("profile-light-evening")?.();
    expect(onPick).toHaveBeenCalledWith("evening");
    pressed.get("profile-light-morning")?.();
    expect(onPick).toHaveBeenCalledTimes(1);
  });
});
