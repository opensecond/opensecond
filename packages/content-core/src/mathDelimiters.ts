export interface MathMatch {
  raw: string;
  text: string;
  display: boolean;
}

const ASCII_ALNUM_RE = /[A-Za-z0-9]/;
const DIGIT_RE = /[0-9]/;
const WHITESPACE_RE = /\s/;
const BLOCK_MATH_OPEN_RE = /^ {0,3}(\$\$|\\\[)(.*)$/;

/** Counts consecutive backslashes immediately preceding `index`. */
export function countPrecedingBackslashes(src: string, index: number): number {
  let count = 0;
  for (let i = index - 1; i >= 0 && src[i] === "\\"; i -= 1) {
    count += 1;
  }
  return count;
}

/**
 * Matches inline or embedded display math at `pos` while enforcing strict Pandoc/KaTeX
 * currency boundaries, single-line `$...$` scoping, and unclosed-delimiter streaming safety.
 */
export function matchInlineMathAt(src: string, pos: number, prevChar: string): MathMatch | null {
  if (pos >= src.length) return null;
  if (countPrecedingBackslashes(src, pos) % 2 !== 0) return null;

  // 1. Display math $$...$$
  if (src.startsWith("$$", pos)) {
    let j = pos + 2;
    while (j < src.length) {
      if (src[j] === "\\") {
        j += 2;
        continue;
      }
      if (src.startsWith("$$", j)) {
        const inner = src.slice(pos + 2, j);
        if (inner.trim().length === 0) return null;
        return {
          raw: src.slice(pos, j + 2),
          text: inner.trim(),
          display: true,
        };
      }
      j += 1;
    }
    return null;
  }

  // 2. Display math \[...\]
  if (src.startsWith("\\[", pos)) {
    let j = pos + 2;
    while (j < src.length) {
      if (src[j] === "\\") {
        if (src[j + 1] === "]") {
          const inner = src.slice(pos + 2, j);
          if (inner.trim().length === 0) return null;
          return {
            raw: src.slice(pos, j + 2),
            text: inner.trim(),
            display: true,
          };
        }
        j += 2;
        continue;
      }
      j += 1;
    }
    return null;
  }

  // 3. Inline math \(...\)
  if (src.startsWith("\\(", pos)) {
    let j = pos + 2;
    while (j < src.length) {
      if (src[j] === "\n" && src[j + 1] === "\n") return null;
      if (src[j] === "\\") {
        if (src[j + 1] === ")") {
          const inner = src.slice(pos + 2, j);
          if (inner.trim().length === 0) return null;
          return {
            raw: src.slice(pos, j + 2),
            text: inner,
            display: false,
          };
        }
        j += 2;
        continue;
      }
      j += 1;
    }
    return null;
  }

  // 4. Inline math $...$ with strict currency protection
  if (src[pos] !== "$" || src[pos + 1] === "$" || prevChar === "$") return null;
  if (prevChar !== "" && ASCII_ALNUM_RE.test(prevChar)) return null;

  const afterOpen = src[pos + 1];
  if (afterOpen === undefined || WHITESPACE_RE.test(afterOpen)) return null;

  let j = pos + 1;
  while (j < src.length) {
    const ch = src[j]!;
    if (ch === "\n" || ch === "\r") return null;
    if (ch === "\\") {
      j += 2;
      continue;
    }
    if (ch === "`") {
      return null;
    }
    if (ch === "$") {
      if (src[j + 1] === "$") return null;
      if (j === pos + 1) return null;
      const beforeClose = src[j - 1]!;
      if (WHITESPACE_RE.test(beforeClose)) return null;
      const afterClose = src[j + 1] ?? "";
      if (afterClose !== "" && DIGIT_RE.test(afterClose)) return null;
      const inner = src.slice(pos + 1, j);
      if (inner.trim().length === 0) return null;
      return {
        raw: src.slice(pos, j + 1),
        text: inner,
        display: false,
      };
    }
    j += 1;
  }

  return null;
}

function findUnescapedCloseOnLine(line: string, isBrackets: boolean): number {
  let j = 0;
  while (j < line.length) {
    if (line[j] === "\\") {
      if (isBrackets && line[j + 1] === "]") return j;
      j += 2;
      continue;
    }
    if (!isBrackets && line.startsWith("$$", j)) {
      return j;
    }
    j += 1;
  }
  return -1;
}

/**
 * Matches standalone single-line or multi-line `$$...$$` / `\[...\]` display math blocks.
 * Returns `null` when unclosed (streaming safety) or when non-whitespace text follows the closing delimiter.
 */
export function findBlockMathEnd(lines: readonly string[], startIndex: number): { endIndex: number; text: string } | null {
  const firstLine = lines[startIndex];
  if (firstLine === undefined) return null;
  const openMatch = BLOCK_MATH_OPEN_RE.exec(firstLine);
  if (!openMatch) return null;

  const opener = openMatch[1]!;
  const rest = openMatch[2] ?? "";
  const isBrackets = opener === "\\[";

  const sameLineClose = findUnescapedCloseOnLine(rest, isBrackets);
  if (sameLineClose !== -1) {
    if (rest.slice(sameLineClose + 2).trim() !== "") return null;
    const inner = rest.slice(0, sameLineClose).trim();
    return inner.length > 0 ? { endIndex: startIndex, text: inner } : null;
  }

  const bodyLines: string[] = rest.trim() === "" ? [] : [rest];
  for (let i = startIndex + 1; i < lines.length; i += 1) {
    const line = lines[i]!;
    const closeIdx = findUnescapedCloseOnLine(line, isBrackets);
    if (closeIdx !== -1) {
      if (line.slice(closeIdx + 2).trim() !== "") return null;
      const beforeClose = line.slice(0, closeIdx);
      if (beforeClose.trim() !== "") bodyLines.push(beforeClose);
      const inner = bodyLines.join("\n").trim();
      return inner.length > 0 ? { endIndex: i, text: inner } : null;
    }
    bodyLines.push(line);
  }

  return null;
}
