import { formatInlineMathText, parseLatex, type AccentKind, type MathNode, type MathStyle } from "./latexAst";

export type MathSvgPrimitive =
  | {
      kind: "text";
      x: number;
      y: number;
      text: string;
      fontSize: number;
      italic?: boolean;
      bold?: boolean;
      mono?: boolean;
      anchor?: "start" | "middle";
    }
  | {
      kind: "line";
      x1: number;
      y1: number;
      x2: number;
      y2: number;
      strokeWidth: number;
    }
  | {
      kind: "path";
      d: string;
      strokeWidth: number;
      fill?: boolean;
    };

export interface MathSvgLayout {
  width: number;
  height: number;
  baselineY: number;
  primitives: readonly MathSvgPrimitive[];
  accessibleText: string;
}

interface LayoutBox {
  width: number;
  ascent: number;
  descent: number;
  emit: (x: number, baselineY: number, out: MathSvgPrimitive[]) => void;
}

const MIN_FONT_SIZE = 9.5;
const PAD_X = 8;
const PAD_Y = 6;

const NARROW_CHARS = new Set(["i", "l", "I", "j", ".", ",", ":", ";", "|", "'", "!", "ı", "ȷ", "′"]);
const PUNCT_CHARS = new Set(["(", ")", "[", "]", "{", "}", "/"]);
const WIDE_CHARS = new Set(["m", "w", "M", "W", "∑", "∏", "⋃", "⋂", "⨆", "⨁", "⨂", "∞", "Ω", "Φ", "Ψ", "Θ", "Δ", "…", "⋯"]);
const OP_CHARS = new Set([
  "+",
  "−",
  "-",
  "=",
  "<",
  ">",
  "×",
  "·",
  "÷",
  "±",
  "∓",
  "≈",
  "≤",
  "≥",
  "≠",
  "≡",
  "→",
  "←",
  "↔",
  "⇒",
  "⇔",
  "↦",
  "∈",
  "∉",
  "⊂",
  "⊆",
  "∪",
  "∩",
]);

function r2(n: number): number {
  return Math.round(n * 100) / 100;
}

function charWidthFactor(ch: string, style: MathStyle): number {
  if (ch === " ") return 0.3;
  if (style === "mono") return 0.6;
  if (NARROW_CHARS.has(ch)) return 0.34;
  if (PUNCT_CHARS.has(ch)) return 0.42;
  if (/[0-9]/.test(ch)) return 0.56;
  if (OP_CHARS.has(ch)) return 0.72;
  if (WIDE_CHARS.has(ch)) return 0.86;
  if (/[A-ZΓΔΘΛΞΠΣΥΦΨΩ]/.test(ch)) return 0.7;
  if (/[a-zα-ω]/.test(ch)) return 0.56;
  return 0.62;
}

function estimateTextWidth(text: string, fontSize: number, style: MathStyle): number {
  let sum = 0;
  for (const ch of text) {
    sum += charWidthFactor(ch, style) * fontSize;
  }
  const slopeExtra = style === "italic" && text.length > 0 ? fontSize * 0.08 : 0;
  return sum * 1.04 + slopeExtra;
}

function isUnaryMinusNode(node: MathNode, prevKind: "start" | "op" | "rel" | "punct" | "atom"): boolean {
  return (
    node.kind === "text" &&
    node.style === "op" &&
    node.value === "−" &&
    (prevKind === "start" || prevKind === "op" || prevKind === "rel" || prevKind === "punct")
  );
}

function spacingAfter(node: MathNode, kind: "start" | "op" | "rel" | "punct" | "atom", fontSize: number): number {
  if (kind === "rel") return 0.25 * fontSize;
  if (kind === "op") return 0.18 * fontSize;
  if (node.kind === "text" && node.style === "punct" && (node.value === "," || node.value === ";")) {
    return 0.16 * fontSize;
  }
  return 0;
}

function spacingBefore(node: MathNode, prevKind: "start" | "op" | "rel" | "punct" | "atom", fontSize: number): number {
  if (prevKind === "start") return 0;
  if (node.kind === "text") {
    if (node.style === "rel") return 0.25 * fontSize;
    if (node.style === "op") {
      return isUnaryMinusNode(node, prevKind) ? 0 : 0.18 * fontSize;
    }
  }
  return 0;
}

function nodeClassification(node: MathNode): "op" | "rel" | "punct" | "atom" {
  if (node.kind !== "text") return "atom";
  if (node.style === "rel") return "rel";
  if (node.style === "op") return "op";
  if (node.style === "punct" && (node.value === "(" || node.value === "[")) return "punct";
  return "atom";
}

function layoutText(value: string, style: MathStyle, fontSize: number): LayoutBox {
  const width = estimateTextWidth(value, fontSize, style);
  const ascent = 0.78 * fontSize;
  const descent = 0.24 * fontSize;
  return {
    width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      if (value === "") return;
      out.push({
        kind: "text",
        x: r2(x),
        y: r2(baselineY),
        text: value,
        fontSize: r2(fontSize),
        ...(style === "italic" ? { italic: true } : {}),
        ...(style === "bold" ? { bold: true } : {}),
        ...(style === "mono" ? { mono: true } : {}),
      });
    },
  };
}

function layoutRow(items: readonly MathNode[], fontSize: number): LayoutBox {
  if (items.length === 0) {
    return { width: 0, ascent: 0.72 * fontSize, descent: 0.2 * fontSize, emit: () => undefined };
  }

  const placed: { box: LayoutBox; xOffset: number }[] = [];
  let cursor = 0;
  let maxAscent = 0.72 * fontSize;
  let maxDescent = 0.2 * fontSize;
  let prevKind: "start" | "op" | "rel" | "punct" | "atom" = "start";
  let prevNode: MathNode | null = null;
  let prevWasUnaryMinus = false;

  for (let i = 0; i < items.length; i += 1) {
    const item = items[i]!;
    if (item.kind === "space") {
      cursor = Math.max(0, cursor + item.width * fontSize);
      continue;
    }

    const unary = isUnaryMinusNode(item, prevKind);
    if (prevNode && prevKind !== "start") {
      const afterPrev = prevWasUnaryMinus ? 0 : spacingAfter(prevNode, prevKind, fontSize);
      const beforeCur = unary ? 0 : spacingBefore(item, prevKind, fontSize);
      cursor += Math.max(afterPrev, beforeCur);
    }

    const box = layoutNode(item, fontSize);
    placed.push({ box, xOffset: cursor });
    cursor += box.width;
    maxAscent = Math.max(maxAscent, box.ascent);
    maxDescent = Math.max(maxDescent, box.descent);

    prevKind = unary ? "op" : nodeClassification(item);
    prevNode = item;
    prevWasUnaryMinus = unary;
  }

  return {
    width: cursor,
    ascent: maxAscent,
    descent: maxDescent,
    emit(x, baselineY, out) {
      for (const entry of placed) {
        entry.box.emit(x + entry.xOffset, baselineY, out);
      }
    },
  };
}

function layoutFrac(num: MathNode, den: MathNode, bar: boolean, fontSize: number): LayoutBox {
  const childSize = Math.max(fontSize * 0.8, MIN_FONT_SIZE);
  const numBox = layoutNode(num, childSize);
  const denBox = layoutNode(den, childSize);
  const innerWidth = Math.max(numBox.width, denBox.width);
  const sidePad = bar ? 0.16 * fontSize : 0.1 * fontSize;
  const width = innerWidth + sidePad * 2;

  const axisOffset = 0.28 * fontSize;
  const gap = bar ? 0.16 * fontSize : 0.12 * fontSize;
  const numAscentAboveAxis = gap + numBox.descent + numBox.ascent;
  const denDescentBelowAxis = gap + denBox.ascent + denBox.descent;

  const ascent = axisOffset + numAscentAboveAxis;
  const descent = Math.max(0.2 * fontSize, denDescentBelowAxis - axisOffset);
  const strokeWidth = Math.max(1.1, 0.065 * fontSize);

  return {
    width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      const axisY = baselineY - axisOffset;
      const numX = x + (width - numBox.width) / 2;
      const numBaseline = axisY - gap - numBox.descent;
      numBox.emit(numX, numBaseline, out);

      if (bar) {
        const lineMargin = 0.04 * fontSize;
        out.push({
          kind: "line",
          x1: r2(x + lineMargin),
          y1: r2(axisY),
          x2: r2(x + width - lineMargin),
          y2: r2(axisY),
          strokeWidth: r2(strokeWidth),
        });
      }

      const denX = x + (width - denBox.width) / 2;
      const denBaseline = axisY + gap + denBox.ascent;
      denBox.emit(denX, denBaseline, out);
    },
  };
}

function layoutSqrt(body: MathNode, index: MathNode | undefined, fontSize: number): LayoutBox {
  const bodyBox = layoutNode(body, fontSize);
  const indexSize = Math.max(fontSize * 0.58, MIN_FONT_SIZE - 1);
  const indexBox = index ? layoutNode(index, indexSize) : null;

  const baseHookW = 0.52 * fontSize;
  const indexW = indexBox ? Math.max(0, indexBox.width - 0.1 * fontSize) : 0;
  const leftW = Math.max(baseHookW, indexW + 0.35 * fontSize);
  const rightPad = 0.16 * fontSize;
  const topGap = 0.14 * fontSize;
  const overbarAscent = bodyBox.ascent + topGap;
  const extraIndexAscent = indexBox ? Math.max(0, indexBox.ascent + indexBox.descent - 0.45 * fontSize) : 0;
  const ascent = overbarAscent + 0.08 * fontSize + extraIndexAscent;
  const descent = Math.max(bodyBox.descent, 0.24 * fontSize);
  const width = leftW + bodyBox.width + rightPad;
  const strokeWidth = Math.max(1.2, 0.065 * fontSize);

  return {
    width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      const barY = baselineY - overbarAscent;
      const bottomY = baselineY + bodyBox.descent * 0.7;
      const midY = (barY + bottomY) * 0.52;
      const hookStart = x + leftW - baseHookW;
      const dipX = hookStart + baseHookW * 0.22;
      const valleyX = hookStart + baseHookW * 0.48;
      const joinX = x + leftW;

      out.push({
        kind: "path",
        d: `M ${r2(hookStart)} ${r2(midY)} L ${r2(dipX)} ${r2(midY - 0.08 * fontSize)} L ${r2(valleyX)} ${r2(bottomY)} L ${r2(joinX)} ${r2(barY)} L ${r2(x + width - 0.04 * fontSize)} ${r2(barY)}`,
        strokeWidth: r2(strokeWidth),
      });

      if (indexBox) {
        indexBox.emit(x + 0.05 * fontSize, midY - 0.2 * fontSize, out);
      }

      bodyBox.emit(joinX + 0.06 * fontSize, baselineY, out);
    },
  };
}

function buildTallDelimPath(delim: string, x: number, y0: number, y1: number, width: number): MathSvgPrimitive[] {
  const h = y1 - y0;
  const ym = (y0 + y1) / 2;
  const strokeWidth = Math.max(1.3, Math.min(2.2, h * 0.045));

  switch (delim) {
    case "(": {
      const rx = x + width * 0.85;
      const cx = x + width * 0.12;
      return [
        {
          kind: "path",
          d: `M ${r2(rx)} ${r2(y0)} C ${r2(cx)} ${r2(y0 + h * 0.2)}, ${r2(cx)} ${r2(y1 - h * 0.2)}, ${r2(rx)} ${r2(y1)}`,
          strokeWidth,
        },
      ];
    }
    case ")": {
      const lx = x + width * 0.15;
      const cx = x + width * 0.88;
      return [
        {
          kind: "path",
          d: `M ${r2(lx)} ${r2(y0)} C ${r2(cx)} ${r2(y0 + h * 0.2)}, ${r2(cx)} ${r2(y1 - h * 0.2)}, ${r2(lx)} ${r2(y1)}`,
          strokeWidth,
        },
      ];
    }
    case "[": {
      const lx = x + width * 0.25;
      const rx = x + width * 0.85;
      return [{ kind: "path", d: `M ${r2(rx)} ${r2(y0)} L ${r2(lx)} ${r2(y0)} L ${r2(lx)} ${r2(y1)} L ${r2(rx)} ${r2(y1)}`, strokeWidth }];
    }
    case "]": {
      const lx = x + width * 0.15;
      const rx = x + width * 0.75;
      return [{ kind: "path", d: `M ${r2(lx)} ${r2(y0)} L ${r2(rx)} ${r2(y0)} L ${r2(rx)} ${r2(y1)} L ${r2(lx)} ${r2(y1)}`, strokeWidth }];
    }
    case "{": {
      const rx = x + width * 0.85;
      const mx = x + width * 0.5;
      const tipX = x + width * 0.12;
      return [
        {
          kind: "path",
          d: `M ${r2(rx)} ${r2(y0)} Q ${r2(mx)} ${r2(y0)}, ${r2(mx)} ${r2(y0 + h * 0.25)} L ${r2(mx)} ${r2(ym - h * 0.08)} Q ${r2(mx)} ${r2(ym)}, ${r2(tipX)} ${r2(ym)} Q ${r2(mx)} ${r2(ym)}, ${r2(mx)} ${r2(ym + h * 0.08)} L ${r2(mx)} ${r2(y1 - h * 0.25)} Q ${r2(mx)} ${r2(y1)}, ${r2(rx)} ${r2(y1)}`,
          strokeWidth,
        },
      ];
    }
    case "}": {
      const lx = x + width * 0.15;
      const mx = x + width * 0.5;
      const tipX = x + width * 0.88;
      return [
        {
          kind: "path",
          d: `M ${r2(lx)} ${r2(y0)} Q ${r2(mx)} ${r2(y0)}, ${r2(mx)} ${r2(y0 + h * 0.25)} L ${r2(mx)} ${r2(ym - h * 0.08)} Q ${r2(mx)} ${r2(ym)}, ${r2(tipX)} ${r2(ym)} Q ${r2(mx)} ${r2(ym)}, ${r2(mx)} ${r2(ym + h * 0.08)} L ${r2(mx)} ${r2(y1 - h * 0.25)} Q ${r2(mx)} ${r2(y1)}, ${r2(lx)} ${r2(y1)}`,
          strokeWidth,
        },
      ];
    }
    case "|": {
      const cx = x + width * 0.5;
      return [{ kind: "line", x1: r2(cx), y1: r2(y0), x2: r2(cx), y2: r2(y1), strokeWidth }];
    }
    case "‖": {
      const x1 = x + width * 0.34;
      const x2 = x + width * 0.66;
      return [
        { kind: "line", x1: r2(x1), y1: r2(y0), x2: r2(x1), y2: r2(y1), strokeWidth },
        { kind: "line", x1: r2(x2), y1: r2(y0), x2: r2(x2), y2: r2(y1), strokeWidth },
      ];
    }
    case "⟨": {
      const rx = x + width * 0.85;
      const lx = x + width * 0.15;
      return [{ kind: "path", d: `M ${r2(rx)} ${r2(y0)} L ${r2(lx)} ${r2(ym)} L ${r2(rx)} ${r2(y1)}`, strokeWidth }];
    }
    case "⟩": {
      const lx = x + width * 0.15;
      const rx = x + width * 0.85;
      return [{ kind: "path", d: `M ${r2(lx)} ${r2(y0)} L ${r2(rx)} ${r2(ym)} L ${r2(lx)} ${r2(y1)}`, strokeWidth }];
    }
    case "⌊": {
      const lx = x + width * 0.25;
      const rx = x + width * 0.85;
      return [{ kind: "path", d: `M ${r2(lx)} ${r2(y0)} L ${r2(lx)} ${r2(y1)} L ${r2(rx)} ${r2(y1)}`, strokeWidth }];
    }
    case "⌋": {
      const lx = x + width * 0.15;
      const rx = x + width * 0.75;
      return [{ kind: "path", d: `M ${r2(rx)} ${r2(y0)} L ${r2(rx)} ${r2(y1)} L ${r2(lx)} ${r2(y1)}`, strokeWidth }];
    }
    case "⌈": {
      const lx = x + width * 0.25;
      const rx = x + width * 0.85;
      return [{ kind: "path", d: `M ${r2(rx)} ${r2(y0)} L ${r2(lx)} ${r2(y0)} L ${r2(lx)} ${r2(y1)}`, strokeWidth }];
    }
    case "⌉": {
      const lx = x + width * 0.15;
      const rx = x + width * 0.75;
      return [{ kind: "path", d: `M ${r2(lx)} ${r2(y0)} L ${r2(rx)} ${r2(y0)} L ${r2(rx)} ${r2(y1)}`, strokeWidth }];
    }
    default: {
      return [{ kind: "text", x: r2(x), y: r2(ym + h * 0.18), text: delim, fontSize: r2(h * 0.65) }];
    }
  }
}

function layoutDelim(left: string, right: string, body: MathNode, fontSize: number): LayoutBox {
  const bodyBox = layoutNode(body, fontSize);
  const top = bodyBox.ascent + 0.06 * fontSize;
  const bottom = bodyBox.descent + 0.06 * fontSize;
  const totalHeight = top + bottom;
  const stretchy = totalHeight > 1.5 * fontSize;

  const leftBox = left ? (stretchy ? null : layoutText(left, "punct", fontSize)) : null;
  const rightBox = right ? (stretchy ? null : layoutText(right, "punct", fontSize)) : null;

  const delimW = stretchy ? Math.min(0.68 * fontSize, Math.max(0.38 * fontSize, 0.24 * fontSize + totalHeight * 0.08)) : 0;
  const leftW = left ? (leftBox ? leftBox.width : delimW) : 0;
  const rightW = right ? (rightBox ? rightBox.width : delimW) : 0;
  const gap = stretchy ? 0.06 * fontSize : 0.02 * fontSize;
  const width = leftW + (left ? gap : 0) + bodyBox.width + (right ? gap : 0) + rightW;

  return {
    width,
    ascent: top,
    descent: bottom,
    emit(x, baselineY, out) {
      let curX = x;
      if (left) {
        if (leftBox) {
          leftBox.emit(curX, baselineY, out);
        } else {
          out.push(...buildTallDelimPath(left, curX, baselineY - top, baselineY + bottom, leftW));
        }
        curX += leftW + gap;
      }
      bodyBox.emit(curX, baselineY, out);
      curX += bodyBox.width;
      if (right) {
        curX += gap;
        if (rightBox) {
          rightBox.emit(curX, baselineY, out);
        } else {
          out.push(...buildTallDelimPath(right, curX, baselineY - top, baselineY + bottom, rightW));
        }
      }
    },
  };
}

function layoutScript(base: MathNode, sup: MathNode | undefined, sub: MathNode | undefined, fontSize: number): LayoutBox {
  const baseBox = layoutNode(base, fontSize);
  const scriptSize = Math.max(fontSize * 0.68, MIN_FONT_SIZE);
  const supBox = sup ? layoutNode(sup, scriptSize) : null;
  const subBox = sub ? layoutNode(sub, scriptSize) : null;

  let supOffset = supBox ? Math.max(baseBox.ascent - 0.34 * fontSize, 0.42 * fontSize) : 0;
  let subOffset = subBox ? Math.max(baseBox.descent + 0.12 * fontSize, 0.24 * fontSize) : 0;

  if (supBox && subBox) {
    const minSep = supBox.descent + subBox.ascent + 0.08 * fontSize;
    if (supOffset + subOffset < minSep) {
      const delta = (minSep - (supOffset + subOffset)) / 2;
      supOffset += delta;
      subOffset += delta;
    }
  }

  const scriptW = Math.max(supBox?.width ?? 0, subBox?.width ?? 0);
  const scriptGap = 0.04 * fontSize;
  const width = baseBox.width + (scriptW > 0 ? scriptGap + scriptW : 0);
  const ascent = Math.max(baseBox.ascent, supBox ? supOffset + supBox.ascent : 0);
  const descent = Math.max(baseBox.descent, subBox ? subOffset + subBox.descent : 0);

  return {
    width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      baseBox.emit(x, baselineY, out);
      const sx = x + baseBox.width + scriptGap;
      if (supBox) supBox.emit(sx, baselineY - supOffset, out);
      if (subBox) subBox.emit(sx, baselineY + subOffset, out);
    },
  };
}

function layoutBigop(
  symbol: string,
  sub: MathNode | undefined,
  sup: MathNode | undefined,
  limitsAboveBelow: boolean,
  fontSize: number,
): LayoutBox {
  const isWord = /^[a-z ]+$/.test(symbol);
  const opSize = isWord ? fontSize : fontSize * 1.32;
  const opBox = layoutText(symbol, "normal", opSize);
  const limitSize = Math.max(fontSize * 0.68, MIN_FONT_SIZE);
  const subBox = sub ? layoutNode(sub, limitSize) : null;
  const supBox = sup ? layoutNode(sup, limitSize) : null;

  if (!limitsAboveBelow) {
    const supOffset = supBox ? Math.max(opBox.ascent - 0.25 * fontSize, 0.55 * fontSize) : 0;
    const subOffset = subBox ? Math.max(opBox.descent + 0.1 * fontSize, 0.28 * fontSize) : 0;
    const scriptW = Math.max(supBox?.width ?? 0, subBox?.width ?? 0);
    const width = opBox.width + (scriptW > 0 ? 0.06 * fontSize + scriptW : 0) + 0.14 * fontSize;
    const ascent = Math.max(opBox.ascent, supBox ? supOffset + supBox.ascent : 0);
    const descent = Math.max(opBox.descent, subBox ? subOffset + subBox.descent : 0);
    return {
      width,
      ascent,
      descent,
      emit(x, baselineY, out) {
        opBox.emit(x, baselineY, out);
        const sx = x + opBox.width + 0.06 * fontSize;
        if (supBox) supBox.emit(sx, baselineY - supOffset, out);
        if (subBox) subBox.emit(sx, baselineY + subOffset, out);
      },
    };
  }

  const gap = 0.12 * fontSize;
  const innerWidth = Math.max(opBox.width, subBox?.width ?? 0, supBox?.width ?? 0);
  const width = innerWidth + 0.22 * fontSize;
  const ascent = opBox.ascent + (supBox ? gap + supBox.descent + supBox.ascent : 0);
  const descent = opBox.descent + (subBox ? gap + subBox.ascent + subBox.descent : 0);

  return {
    width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      const opX = x + (innerWidth - opBox.width) / 2;
      opBox.emit(opX, baselineY, out);
      if (supBox) {
        supBox.emit(x + (innerWidth - supBox.width) / 2, baselineY - opBox.ascent - gap - supBox.descent, out);
      }
      if (subBox) {
        subBox.emit(x + (innerWidth - subBox.width) / 2, baselineY + opBox.descent + gap + subBox.ascent, out);
      }
    },
  };
}

function layoutAccent(mark: AccentKind, body: MathNode, fontSize: number): LayoutBox {
  const bodyBox = layoutNode(body, fontSize);
  const strokeWidth = Math.max(1.1, 0.055 * fontSize);
  const markOffset = 0.16 * fontSize;
  const markHeight = mark === "underline" ? 0 : 0.22 * fontSize;
  const ascent = bodyBox.ascent + (mark === "underline" ? 0 : markOffset + markHeight);
  const descent = mark === "underline" ? bodyBox.descent + markOffset + 0.1 * fontSize : bodyBox.descent;

  return {
    width: bodyBox.width,
    ascent,
    descent,
    emit(x, baselineY, out) {
      bodyBox.emit(x, baselineY, out);
      const topY = baselineY - bodyBox.ascent - markOffset;
      const midX = x + bodyBox.width / 2;
      switch (mark) {
        case "bar":
        case "overline":
          out.push({ kind: "line", x1: r2(x), y1: r2(topY), x2: r2(x + bodyBox.width), y2: r2(topY), strokeWidth: r2(strokeWidth) });
          break;
        case "underline": {
          const botY = baselineY + bodyBox.descent + markOffset * 0.6;
          out.push({ kind: "line", x1: r2(x), y1: r2(botY), x2: r2(x + bodyBox.width), y2: r2(botY), strokeWidth: r2(strokeWidth) });
          break;
        }
        case "hat": {
          const halfW = Math.min(bodyBox.width * 0.48, 0.35 * fontSize);
          out.push({
            kind: "path",
            d: `M ${r2(midX - halfW)} ${r2(topY)} L ${r2(midX)} ${r2(topY - 0.16 * fontSize)} L ${r2(midX + halfW)} ${r2(topY)}`,
            strokeWidth: r2(strokeWidth),
          });
          break;
        }
        case "vec": {
          const xStart = x + 0.04 * fontSize;
          const xEnd = x + Math.max(bodyBox.width - 0.04 * fontSize, 0.35 * fontSize);
          const ay = topY - 0.06 * fontSize;
          const head = 0.12 * fontSize;
          out.push({
            kind: "path",
            d: `M ${r2(xStart)} ${r2(ay)} L ${r2(xEnd)} ${r2(ay)} M ${r2(xEnd - head)} ${r2(ay - head * 0.6)} L ${r2(xEnd)} ${r2(ay)} L ${r2(xEnd - head)} ${r2(ay + head * 0.6)}`,
            strokeWidth: r2(strokeWidth),
          });
          break;
        }
        case "tilde": {
          const halfW = Math.min(bodyBox.width * 0.48, 0.36 * fontSize);
          const y = topY - 0.04 * fontSize;
          out.push({
            kind: "path",
            d: `M ${r2(midX - halfW)} ${r2(y)} Q ${r2(midX - halfW * 0.5)} ${r2(y - 0.14 * fontSize)}, ${r2(midX)} ${r2(y)} T ${r2(midX + halfW)} ${r2(y)}`,
            strokeWidth: r2(strokeWidth),
          });
          break;
        }
        case "dot":
          out.push({
            kind: "text",
            x: r2(midX),
            y: r2(topY + 0.05 * fontSize),
            text: "•",
            fontSize: r2(fontSize * 0.65),
            anchor: "middle",
          });
          break;
        case "ddot":
          out.push({
            kind: "text",
            x: r2(midX),
            y: r2(topY + 0.05 * fontSize),
            text: "••",
            fontSize: r2(fontSize * 0.6),
            anchor: "middle",
          });
          break;
      }
    },
  };
}

function layoutMatrix(rows: readonly (readonly MathNode[])[], align: "center" | "left", fontSize: number): LayoutBox {
  if (rows.length === 0) {
    return { width: 0, ascent: 0.72 * fontSize, descent: 0.2 * fontSize, emit: () => undefined };
  }

  const cellSize = Math.max(fontSize * 0.9, MIN_FONT_SIZE);
  const cellBoxes = rows.map((row) => row.map((cell) => layoutNode(cell, cellSize)));
  const colCount = Math.max(0, ...cellBoxes.map((r) => r.length));
  const colWidths = Array<number>(colCount).fill(0);
  const rowMetrics = cellBoxes.map((row) => {
    let asc = 0.72 * cellSize;
    let desc = 0.24 * cellSize;
    row.forEach((box, colIdx) => {
      colWidths[colIdx] = Math.max(colWidths[colIdx]!, box.width);
      asc = Math.max(asc, box.ascent);
      desc = Math.max(desc, box.descent);
    });
    return { asc, desc };
  });

  const colGap = 0.65 * fontSize;
  const rowGap = 0.35 * fontSize;
  const totalWidth = colWidths.reduce((sum, w) => sum + w, 0) + Math.max(0, colCount - 1) * colGap;
  const totalHeight = rowMetrics.reduce((sum, m) => sum + m.asc + m.desc, 0) + Math.max(0, rows.length - 1) * rowGap;

  const axisOffset = 0.28 * fontSize;
  const halfH = totalHeight / 2;
  const ascent = halfH + axisOffset;
  const descent = Math.max(0.2 * fontSize, halfH - axisOffset);

  return {
    width: totalWidth,
    ascent,
    descent,
    emit(x, baselineY, out) {
      let topY = baselineY - axisOffset - halfH;
      cellBoxes.forEach((row, rIdx) => {
        const rm = rowMetrics[rIdx]!;
        const rowBaseline = topY + rm.asc;
        let colX = x;
        for (let cIdx = 0; cIdx < colCount; cIdx += 1) {
          const cellBox = row[cIdx];
          const colW = colWidths[cIdx]!;
          if (cellBox) {
            const dx = align === "center" ? (colW - cellBox.width) / 2 : 0;
            cellBox.emit(colX + dx, rowBaseline, out);
          }
          colX += colW + colGap;
        }
        topY += rm.asc + rm.desc + rowGap;
      });
    },
  };
}

function layoutNode(node: MathNode, fontSize: number): LayoutBox {
  switch (node.kind) {
    case "text":
      return layoutText(node.value, node.style, fontSize);
    case "space":
      return { width: Math.max(0, node.width * fontSize), ascent: 0, descent: 0, emit: () => undefined };
    case "row":
      return layoutRow(node.items, fontSize);
    case "frac":
      return layoutFrac(node.num, node.den, node.bar, fontSize);
    case "sqrt":
      return layoutSqrt(node.body, node.index, fontSize);
    case "script":
      return layoutScript(node.base, node.sup, node.sub, fontSize);
    case "delim":
      return layoutDelim(node.left, node.right, node.body, fontSize);
    case "bigop":
      return layoutBigop(node.symbol, node.sub, node.sup, node.limitsAboveBelow, fontSize);
    case "accent":
      return layoutAccent(node.mark, node.body, fontSize);
    case "matrix":
      return layoutMatrix(node.rows, node.align, fontSize);
  }
}

/**
 * Computes a 2D TeX box-model layout of SVG text, line, and path primitives for a display LaTeX expression.
 */
export function layoutLatexToSvg(latex: string, fontSize = 18): MathSvgLayout {
  const ast = parseLatex(latex);
  const box = layoutNode(ast, fontSize);
  const width = Math.max(24, r2(box.width + PAD_X * 2));
  const baselineY = r2(PAD_Y + box.ascent);
  const height = Math.max(24, r2(PAD_Y * 2 + box.ascent + box.descent));
  const primitives: MathSvgPrimitive[] = [];
  box.emit(PAD_X, baselineY, primitives);

  return {
    width,
    height,
    baselineY,
    primitives,
    accessibleText: formatInlineMathText(latex) || latex.trim(),
  };
}
