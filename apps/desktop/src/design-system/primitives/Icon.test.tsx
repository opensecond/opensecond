import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { EmptyState } from "./EmptyState.tsx";
import { helperIdentity } from "@/features/chat/agent/agentSurfaces.ts";
import {
  BOLD_WEIGHT_ICONS,
  duotoneOpacityForScheme,
  FILL_WEIGHT_ICONS,
  ICON_MAP,
  Icon,
  IconScope,
  resolveIcon,
  type IconName,
  type IconWeight,
} from "./Icon.tsx";
import { ListRow } from "./ListRow.tsx";

function resolveDesktopSrcRoot(): string {
  const direct = resolve(process.cwd(), "src");
  if (existsSync(join(direct, "design-system/theme/tokens.css"))) return direct;
  return resolve(process.cwd(), "apps/desktop/src");
}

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

describe("Design System Icon (Phosphor migration)", () => {
  it("maps every supported icon name to a valid Phosphor component that renders SVG paths", () => {
    const names = Object.keys(ICON_MAP) as IconName[];
    expect(names.length).toBe(163);

    for (const name of names) {
      const resolved = resolveIcon(name);
      expect(resolved.component).toBeDefined();

      const { container, unmount } = render(<Icon name={name} />);
      const svg = container.querySelector("svg");
      expect(svg, `icon "${name}" should render an <svg>`).not.toBeNull();
      expect(svg).toHaveAttribute("data-icon-name", name);
      expect(svg).toHaveAttribute("data-icon-weight", resolved.weight);
      expect(container.querySelectorAll("path").length, `icon "${name}" should contain vector paths`).toBeGreaterThan(0);
      unmount();
    }
  });

  it("has zero remaining lucide-react imports in desktop runtime source", () => {
    const srcRoot = resolveDesktopSrcRoot();
    const files = listSourceFiles(srcRoot);
    expect(files.length).toBeGreaterThan(50);

    for (const file of files) {
      const content = readFileSync(file, "utf8");
      expect(content, `${file} should not import lucide-react`).not.toMatch(/(?:\bfrom|\brequire\s*\()\s*["']lucide-react/);
    }
  });

  it("resolves optical default weights, explicit overrides, and IconScope hierarchy", () => {
    expect(resolveIcon("settings").weight).toBe("regular");
    expect(resolveIcon("inbox").weight).toBe("regular");
    expect(resolveIcon("check").weight).toBe("bold");
    expect(resolveIcon("more-horizontal").weight).toBe("bold");

    const weights: IconWeight[] = ["regular", "duotone", "fill", "bold"];
    const renderedMarkup = new Set<string>();
    for (const weight of weights) {
      const { container, unmount } = render(<Icon name="inbox" weight={weight} className="h-4 w-4" />);
      const svg = container.querySelector("svg");
      expect(svg).toHaveAttribute("data-icon-weight", weight);
      renderedMarkup.add(container.innerHTML);
      unmount();
    }
    expect(renderedMarkup.size).toBe(weights.length);

    const { container: scoped } = render(
      <IconScope weight="duotone">
        <Icon name="settings" data-testid="scoped-child" />
        <Icon name="pin" weight="fill" data-testid="explicit-child" />
      </IconScope>,
    );
    expect(scoped.querySelector('[data-testid="scoped-child"]')).toHaveAttribute("data-icon-weight", "duotone");
    expect(scoped.querySelector('[data-testid="explicit-child"]')).toHaveAttribute("data-icon-weight", "fill");
  });

  it("applies duotone optical hierarchy to EmptyState and selected ListRow chrome", () => {
    const { container: empty } = render(<EmptyState icon={<Icon name="inbox" />} title="All clear" />);
    expect(empty.querySelector("svg")).toHaveAttribute("data-icon-weight", "duotone");

    const { container: unselected } = render(<ListRow title="Tasks" leading={<Icon name="check-square" />} />);
    expect(unselected.querySelector("svg")).toHaveAttribute("data-icon-weight", "regular");

    const { container: selected } = render(<ListRow title="Tasks" selected leading={<Icon name="check-square" />} />);
    expect(selected.querySelector("svg")).toHaveAttribute("data-icon-weight", "duotone");
  });

  it("refines light/dark duotone opacity and preserves accessibility attributes", () => {
    expect(duotoneOpacityForScheme("light")).toBe(0.16);
    expect(duotoneOpacityForScheme("dark")).toBe(0.24);

    const tokensCss = readFileSync(join(resolveDesktopSrcRoot(), "design-system/theme/tokens.css"), "utf8");
    expect(tokensCss).toContain(':root[data-scheme="light"] svg[data-icon-weight="duotone"]');
    expect(tokensCss).toContain("opacity: 0.16");
    expect(tokensCss).toContain(':root[data-scheme="dark"] svg[data-icon-weight="duotone"]');
    expect(tokensCss).toContain("opacity: 0.24");

    const { container: deco } = render(<Icon name="settings" />);
    const decoSvg = deco.querySelector("svg");
    expect(decoSvg).toHaveAttribute("aria-hidden", "true");
    expect(decoSvg).not.toHaveAttribute("role", "img");

    const { container: labeled } = render(<Icon name="pin" label="Pinned" />);
    const labeledSvg = labeled.querySelector("svg");
    expect(labeledSvg).toHaveAttribute("role", "img");
    expect(labeledSvg).toHaveAttribute("aria-label", "Pinned");
    expect(labeledSvg).not.toHaveAttribute("aria-hidden");

    const { container: ariaLabeled } = render(<Icon name="bell-off" aria-label="Muted" />);
    const ariaSvg = ariaLabeled.querySelector("svg");
    expect(ariaSvg).toHaveAttribute("role", "img");
    expect(ariaSvg).toHaveAttribute("aria-label", "Muted");
    expect(ariaSvg).not.toHaveAttribute("aria-hidden");
  });

  it("lists every icon the app shows in fill or bold, since builds keep those weights for listed icons alone", () => {
    const kept: Record<"fill" | "bold", ReadonlySet<string>> = { fill: new Set(FILL_WEIGHT_ICONS), bold: new Set(BOLD_WEIGHT_ICONS) };

    for (const [name, { defaultWeight: weight }] of Object.entries<{ component: unknown; defaultWeight?: IconWeight }>(ICON_MAP)) {
      if (weight === "fill" || weight === "bold") expect(kept[weight].has(name), `default ${weight} icon "${name}"`).toBe(true);
    }

    const srcRoot = resolveDesktopSrcRoot();
    for (const file of listSourceFiles(srcRoot)) {
      if (file.includes("/gallery/")) continue; // dev-only gallery shows every weight; dev builds keep them all
      const content = readFileSync(file, "utf8");
      expect(content, `${file}: IconScope only scopes regular or duotone`).not.toMatch(/<IconScope\s[^>]*"(?:fill|bold)"/);
      for (const [element] of content.matchAll(/<Icon\s[\s\S]*?\/>/g)) {
        const weights = (["fill", "bold"] as const).filter((w) => new RegExp(`weight=(?:"${w}"|\\{[^}]*"${w}"[^}]*\\})`).test(element));
        if (weights.length === 0) continue;
        const name = /\bname="([\w-]+)"/.exec(element)?.[1];
        if (name === undefined) {
          // The one dynamic case: helper chips draw their glyph in fill.
          expect(file.endsWith("ThreadMarks.tsx") && element.includes("name={glyph}"), `${file}: ${element}`).toBe(true);
          continue;
        }
        for (const w of weights) expect(kept[w].has(name), `${file}: "${name}" in ${w}`).toBe(true);
      }
    }

    const helperGlyphs = new Set(Array.from({ length: 600 }, (_, i) => helperIdentity(`helper-${i}`).glyph));
    for (const glyph of helperGlyphs) expect(kept.fill.has(glyph), `helper glyph "${glyph}" in fill`).toBe(true);
  });
});
