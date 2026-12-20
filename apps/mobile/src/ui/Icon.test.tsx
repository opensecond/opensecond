import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { duotoneOpacityForScheme, ICON_MAP, Icon, resolveIcon, type IconName, type IconWeight } from "./Icon";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const themeState = vi.hoisted(() => ({
  scheme: "light" as "light" | "dark",
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: themeState.scheme,
  }),
}));

vi.mock("react-native", () => ({
  StyleSheet: {
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  View: ({
    children,
    accessible,
    accessibilityLabel,
    accessibilityRole,
    accessibilityElementsHidden,
    importantForAccessibility,
  }: {
    children?: ReactNode;
    accessible?: boolean;
    accessibilityLabel?: string;
    accessibilityRole?: string;
    accessibilityElementsHidden?: boolean;
    importantForAccessibility?: string;
    style?: unknown;
  }) => (
    <div
      data-accessible={String(Boolean(accessible))}
      data-a11y-hidden={String(Boolean(accessibilityElementsHidden))}
      data-important-for-a11y={importantForAccessibility}
      data-a11y-role={accessibilityRole}
      role={accessibilityRole === "image" ? "img" : undefined}
      aria-label={accessibilityLabel}
    >
      {children}
    </div>
  ),
}));

vi.mock("react-native-svg", () => {
  const Svg = ({
    children,
    testID,
    className,
    width,
    height,
    viewBox,
    color,
    fill,
  }: {
    children?: ReactNode;
    testID?: string;
    className?: string;
    width?: string | number;
    height?: string | number;
    viewBox?: string;
    color?: string;
    fill?: string;
  }) => (
    <svg data-testid={testID} className={className} width={width} height={height} viewBox={viewBox} color={color} fill={fill}>
      {children}
    </svg>
  );

  const G = ({ children, fill }: { children?: ReactNode; fill?: string }) => <g fill={fill}>{children}</g>;

  const Path = ({ d, fill, opacity }: { d?: string; fill?: string; opacity?: number }) => <path d={d} fill={fill} opacity={opacity} />;

  const makeShape = (tag: "circle" | "rect" | "line" | "polygon" | "polyline" | "ellipse") => {
    function Shape(props: Record<string, string | number | undefined>) {
      return React.createElement(tag, props);
    }
    Shape.displayName = tag;
    return Shape;
  };

  return {
    default: Svg,
    Svg,
    G,
    Path,
    Circle: makeShape("circle"),
    Rect: makeShape("rect"),
    Line: makeShape("line"),
    Polygon: makeShape("polygon"),
    Polyline: makeShape("polyline"),
    Ellipse: makeShape("ellipse"),
  };
});

function listSourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...listSourceFiles(full));
    } else if (/\.(ts|tsx)$/.test(entry.name) && !/\.test\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

describe("Icon (Phosphor migration)", () => {
  beforeEach(() => {
    themeState.scheme = "light";
  });

  it("maps every supported icon name to a valid Phosphor component that renders SVG vector geometry", () => {
    const names = Object.keys(ICON_MAP) as IconName[];
    expect(names.length).toBe(179);

    for (const name of names) {
      const resolved = resolveIcon(name);
      expect(resolved.component).toBeDefined();
      expect(["function", "object"]).toContain(typeof resolved.component);

      const html = renderToStaticMarkup(<Icon name={name} color="#E0501E" />);
      expect(html, `icon "${name}" should render an <svg> root`).toContain("<svg");
      expect(html, `icon "${name}" should render vector paths`).toContain("<path");
      expect(html, `icon "${name}" should honor default 22px dimensions`).toContain('width="22"');
      expect(html, `icon "${name}" should honor default 22px dimensions`).toContain('height="22"');
    }
  });

  it("has zero remaining @expo/vector-icons or Ionicons imports in mobile runtime source", () => {
    const srcRoot = fileURLToPath(new URL("..", import.meta.url));
    const files = listSourceFiles(srcRoot);
    expect(files.length).toBeGreaterThan(50);

    for (const file of files) {
      const content = readFileSync(file, "utf8");
      expect(content, `${file} should not import @expo/vector-icons`).not.toMatch(/(?:\bfrom|\brequire\s*\()\s*["']@expo\/vector-icons/);
      expect(content, `${file} should not import Ionicons`).not.toMatch(/(?:\bfrom|\brequire\s*\()\s*["'][^"']*Ionicons["']/);
    }
  });

  it("resolves optical default weights and allows explicit weight overrides", () => {
    expect(resolveIcon("notifications-outline").weight).toBe("regular");
    expect(resolveIcon("terminal-outline").weight).toBe("regular");
    expect(resolveIcon("chevron-forward").weight).toBe("regular");
    expect(resolveIcon("add").weight).toBe("regular");

    expect(resolveIcon("checkmark-circle").weight).toBe("fill");
    expect(resolveIcon("alert-circle").weight).toBe("fill");
    expect(resolveIcon("pin").weight).toBe("fill");
    expect(resolveIcon("stop").weight).toBe("fill");
    expect(resolveIcon("hand-left").weight).toBe("fill");
    expect(resolveIcon("lock-closed").weight).toBe("fill");
    expect(resolveIcon("ellipse").weight).toBe("fill");

    expect(resolveIcon("desktop").weight).toBe("duotone");
    expect(resolveIcon("phone-portrait").weight).toBe("duotone");
    expect(resolveIcon("key").weight).toBe("duotone");
    expect(resolveIcon("people").weight).toBe("duotone");
    expect(resolveIcon("home").weight).toBe("duotone");

    expect(resolveIcon("checkmark").weight).toBe("bold");
    expect(resolveIcon("ellipsis-horizontal").weight).toBe("bold");

    const weights: IconWeight[] = ["regular", "duotone", "fill", "bold"];
    const renderedByWeight = new Set<string>();
    for (const weight of weights) {
      expect(resolveIcon("terminal-outline", weight).weight).toBe(weight);
      const html = renderToStaticMarkup(<Icon name="terminal-outline" color="#2563EB" weight={weight} size={24} />);
      expect(html).toContain(`data-testid="phosphor-react-native-terminal-window-${weight}"`);
      renderedByWeight.add(html);
    }
    expect(renderedByWeight.size).toBe(weights.length);
  });

  it("tunes duotone inner tint opacity cleanly for light and dark schemes", () => {
    expect(duotoneOpacityForScheme("light")).toBe(0.16);
    expect(duotoneOpacityForScheme("dark")).toBe(0.24);

    themeState.scheme = "light";
    const lightHtml = renderToStaticMarkup(<Icon name="cloud-outline" color="#E0501E" weight="duotone" size={28} />);
    expect(lightHtml).toContain('data-testid="phosphor-react-native-cloud-duotone"');
    expect(lightHtml).toContain('opacity="0.16"');
    expect(lightHtml).toContain('fill="#E0501E"');

    themeState.scheme = "dark";
    const darkHtml = renderToStaticMarkup(<Icon name="cloud-outline" color="#E0501E" weight="duotone" size={28} />);
    expect(darkHtml).toContain('data-testid="phosphor-react-native-cloud-duotone"');
    expect(darkHtml).toContain('opacity="0.24"');
    expect(darkHtml).toContain('fill="#E0501E"');

    const regularHtml = renderToStaticMarkup(<Icon name="cloud-outline" color="#E0501E" weight="regular" size={28} />);
    expect(regularHtml).toContain('data-testid="phosphor-react-native-cloud-regular"');
    expect(regularHtml).not.toContain('opacity="0.24"');
    expect(regularHtml).not.toContain('opacity="0.16"');
  });

  it("preserves accessibility behavior for decorative and labeled icons", () => {
    const decorative = renderToStaticMarkup(<Icon name="chevron-forward" color="#94A3B8" size={16} />);
    expect(decorative).toContain('data-accessible="false"');
    expect(decorative).toContain('data-a11y-hidden="true"');
    expect(decorative).toContain('data-important-for-a11y="no-hide-descendants"');
    expect(decorative).not.toContain("aria-label=");
    expect(decorative).not.toContain('role="img"');

    const meaningful = renderToStaticMarkup(<Icon name="pin" color="#E0501E" size={13} accessibilityLabel="Always pinned" />);
    expect(meaningful).toContain('data-accessible="true"');
    expect(meaningful).toContain('data-a11y-hidden="false"');
    expect(meaningful).toContain('data-important-for-a11y="yes"');
    expect(meaningful).toContain('data-a11y-role="image"');
    expect(meaningful).toContain('role="img"');
    expect(meaningful).toContain('aria-label="Always pinned"');
  });
});
