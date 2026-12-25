import { describe, expect, it } from "vitest";
import {
  DEFAULT_TASK_REF_PREFIXES,
  balanceStreamingTail,
  createMarkdownParser,
  findLastSafeBoundary,
  formatInlineMathText,
  layoutLatexToSvg,
  matchInlineMathAt,
  parseBlocks,
  parseInline,
  parseLatex,
  plainText,
  tableCells,
} from "./index";

describe("@opensecond/content-core", () => {
  it("parses markdown blocks, tables, inline spans, and default task refs", () => {
    expect(DEFAULT_TASK_REF_PREFIXES).toEqual(["OT-", "T-"]);
    expect(parseBlocks("# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |")).toEqual([
      { kind: "heading", level: 1, text: "Title" },
      {
        kind: "table",
        rows: [
          ["a", "b"],
          ["1", "2"],
        ],
      },
    ]);
    expect(tableCells("| --- | :---: |")).toEqual([]);
    expect(parseInline("see **bold** and T-42", { taskRefs: true })).toEqual([
      { text: "see " },
      { bold: true, text: "bold" },
      { text: " and " },
      { link: "opensecond://task/42", text: "T-42" },
    ]);
    expect(plainText("hello *world* and $x^2$")).toContain("hello world");
  });

  it("supports custom task-ref prefixes and isolated LRU caches per parser instance", () => {
    const parserA = createMarkdownParser({ taskRefPrefixes: ["WK-", "T-", "OT-"], maxCacheEntries: 2 });
    const parserB = createMarkdownParser({ taskRefPrefixes: ["T-"], maxCacheEntries: 2 });

    expect(parserA.TASK_REF_PREFIXES).toEqual(["WK-", "OT-", "T-"]);
    expect(parserA.parseInline("WK-7 and OT-3", { taskRefs: true }).filter((s) => s.link)).toEqual([
      { link: "opensecond://task/7", text: "WK-7" },
      { link: "opensecond://task/3", text: "OT-3" },
    ]);
    expect(parserB.parseInline("WK-7 and T-9", { taskRefs: true }).filter((s) => s.link)).toEqual([
      { link: "opensecond://task/9", text: "T-9" },
    ]);

    const cache = parserA.createMarkdownCache({ maxEntries: 1 });
    cache.getCachedBlocks("first", "1");
    cache.getCachedBlocks("first", "1");
    cache.getCachedBlocks("second", "2");
    expect(cache.stats().blockHits).toBe(1);
    expect(cache.stats().blockMisses).toBe(2);
    expect(cache.stats().blockSize).toBe(1);
  });

  it("handles streaming boundaries, math delimiters, LaTeX AST, and SVG layout", () => {
    const src = "Done.\n\n**unclosed";
    const boundary = findLastSafeBoundary(src);
    expect(boundary).toBeGreaterThan(0);
    expect(balanceStreamingTail("**open")).toBe("**open**");

    const math = matchInlineMathAt("$a+b$", 0, "");
    expect(math).toEqual({ raw: "$a+b$", text: "a+b", display: false });
    expect(formatInlineMathText("x^2")).toContain("x");
    const ast = parseLatex("\\frac{1}{2}");
    expect(ast.kind).toBe("frac");
    const svg = layoutLatexToSvg("\\frac{1}{2}");
    expect(svg.primitives.length).toBeGreaterThan(0);
  });
});
