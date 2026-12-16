const HEX_RE = /^#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$/;

/** Validates and expands `#RGB` or `#RRGGBB` to uppercase `#RRGGBB`; returns `null` if invalid. */
export function normalizeHex(input: string): string | null {
  const trimmed = input.trim();
  const match = HEX_RE.exec(trimmed);
  if (!match) return null;
  const digits = match[1]!;
  if (digits.length === 3) {
    return `#${digits
      .split("")
      .map((ch) => `${ch}${ch}`)
      .join("")
      .toUpperCase()}`;
  }
  return `#${digits.toUpperCase()}`;
}

function rgbChannels(hex: string): [number, number, number] {
  const norm = normalizeHex(hex) ?? "#808080";
  return [parseInt(norm.slice(1, 3), 16), parseInt(norm.slice(3, 5), 16), parseInt(norm.slice(5, 7), 16)];
}

/** WCAG 2.1 relative luminance in `[0, 1]`. */
export function relativeLuminance(hex: string): number {
  const [r, g, b] = rgbChannels(hex).map((c) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return r! * 0.2126 + g! * 0.7152 + b! * 0.0722;
}

/** WCAG 2.1 contrast ratio in `[1, 21]`. */
export function contrastRatio(a: string, b: string): number {
  const lumA = relativeLuminance(a);
  const lumB = relativeLuminance(b);
  return (Math.max(lumA, lumB) + 0.05) / (Math.min(lumA, lumB) + 0.05);
}

const DARK_INK = "#0B0D10";
const WHITE_INK = "#FFFFFF";

/** Picks white or near-black ink for highest readability over `fill`. */
export function readableOn(fill: string): string {
  return contrastRatio(WHITE_INK, fill) >= contrastRatio(DARK_INK, fill) ? WHITE_INK : DARK_INK;
}
