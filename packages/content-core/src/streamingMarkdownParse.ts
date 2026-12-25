import { matchInlineMathAt } from "./mathDelimiters";

const MATH_FENCE_OPEN_RE = /^ {0,3}(\$\$|\\\[)(.*)$/;

function findClosingDelimiterPos(line: string, kind: "$$" | "\\["): number {
  let j = 0;
  while (j < line.length) {
    if (line[j] === "\\") {
      if (kind === "\\[" && line[j + 1] === "]") return j;
      j += 2;
      continue;
    }
    if (kind === "$$" && line.startsWith("$$", j)) return j;
    j += 1;
  }
  return -1;
}

function opensUnclosedMathFence(rawLine: string): "$$" | "\\[" | null {
  const match = MATH_FENCE_OPEN_RE.exec(rawLine);
  if (!match) return null;
  const kind = match[1] as "$$" | "\\[";
  const rest = match[2] ?? "";
  return findClosingDelimiterPos(rest, kind) === -1 ? kind : null;
}

function closesMathFence(rawLine: string, kind: "$$" | "\\["): boolean {
  const idx = findClosingDelimiterPos(rawLine, kind);
  return idx !== -1 && rawLine.slice(idx + 2).trim() === "";
}

/** Finds the byte index after the last `\n\n` boundary outside any open fenced code or display-math block. */
export function findLastSafeBoundary(slice: string): number | null {
  let fence: "`" | "~" | null = null;
  let mathFence: "$$" | "\\[" | null = null;
  let lastBoundary: number | null = null;
  let pos = 0;
  const lines = slice.split("\n");
  for (let i = 0; i < lines.length; i += 1) {
    const raw = lines[i]!;
    const hasNewline = i < lines.length - 1;
    const marker = raw.trimStart();
    if (fence !== null) {
      if ((fence === "`" && marker.startsWith("```")) || (fence === "~" && marker.startsWith("~~~"))) {
        fence = null;
      }
    } else if (mathFence !== null) {
      if (closesMathFence(raw, mathFence)) {
        mathFence = null;
      }
    } else if (marker.startsWith("```")) {
      fence = "`";
    } else if (marker.startsWith("~~~")) {
      fence = "~";
    } else {
      const openedMath = opensUnclosedMathFence(raw);
      if (openedMath !== null) {
        mathFence = openedMath;
      } else if (marker === "" && hasNewline) {
        lastBoundary = pos + raw.length + 1;
      }
    }
    pos += raw.length + (hasNewline ? 1 : 0);
  }
  return lastBoundary;
}

/** Auto-balances unclosed fenced code blocks, `**`, and `` ` `` in the active streaming tail without auto-closing math delimiters. */
export function balanceStreamingTail(tail: string): string {
  let openFence: "```" | "~~~" | null = null;
  let inMathBlock: "$$" | "\\[" | null = null;
  for (const raw of tail.split("\n")) {
    const marker = raw.trimStart();
    if (openFence === "```" && marker.startsWith("```")) openFence = null;
    else if (openFence === "~~~" && marker.startsWith("~~~")) openFence = null;
    else if (openFence !== null) continue;
    else if (inMathBlock !== null) {
      if (closesMathFence(raw, inMathBlock)) inMathBlock = null;
    } else if (marker.startsWith("```")) openFence = "```";
    else if (marker.startsWith("~~~")) openFence = "~~~";
    else {
      const openedMath = opensUnclosedMathFence(raw);
      if (openedMath !== null) inMathBlock = openedMath;
    }
  }
  if (openFence !== null) {
    return tail.endsWith("\n") ? `${tail}${openFence}` : `${tail}\n${openFence}`;
  }

  let inFence: "`" | "~" | null = null;
  let mathFence: "$$" | "\\[" | null = null;
  let inCode = false;
  let boldOpen = false;
  for (const rawLine of tail.split("\n")) {
    const marker = rawLine.trimStart();
    if (inFence !== null) {
      if ((inFence === "`" && marker.startsWith("```")) || (inFence === "~" && marker.startsWith("~~~"))) {
        inFence = null;
      }
      continue;
    }
    if (mathFence !== null) {
      if (closesMathFence(rawLine, mathFence)) {
        mathFence = null;
      }
      continue;
    }
    if (marker.startsWith("```")) {
      inFence = "`";
      continue;
    }
    if (marker.startsWith("~~~")) {
      inFence = "~";
      continue;
    }
    const openedMath = opensUnclosedMathFence(rawLine);
    if (openedMath !== null) {
      mathFence = openedMath;
      continue;
    }
    for (let i = 0; i < rawLine.length; i += 1) {
      const ch = rawLine[i];
      if (!inCode && (ch === "$" || (ch === "\\" && (rawLine[i + 1] === "(" || rawLine[i + 1] === "[")))) {
        const prev = i > 0 ? rawLine[i - 1]! : "";
        const math = matchInlineMathAt(rawLine, i, prev);
        if (math) {
          i += math.raw.length - 1;
          continue;
        }
      }
      if (ch === "\\" && i + 1 < rawLine.length) {
        i += 1;
        continue;
      }
      if (ch === "`") {
        inCode = !inCode;
        continue;
      }
      if (!inCode && ch === "*" && rawLine[i + 1] === "*") {
        boldOpen = !boldOpen;
        i += 1;
      }
    }
  }
  if (!inCode && !boldOpen) return tail;
  return `${tail}${inCode ? "`" : ""}${boldOpen ? "**" : ""}`;
}
