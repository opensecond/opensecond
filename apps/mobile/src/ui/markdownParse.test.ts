import { describe, expect, it } from "vitest";
import { taskKey } from "@/api";
import {
  MARKDOWN_CACHE_MAX_ENTRIES,
  buildMarkdownCacheKey,
  clearMarkdownCache,
  copyText,
  createMarkdownCache,
  getCachedBlocks,
  getCachedInline,
  getMarkdownCacheStats,
  isRightToLeft,
  parseBlocks,
  parseInline,
  plainText,
  tableCells,
} from "./markdownParse";

describe("parseBlocks", () => {
  it("joins a paragraph's lines and splits paragraphs at blank lines", () => {
    expect(parseBlocks("one\ntwo\n\nthree")).toEqual([
      { kind: "para", text: "one two" },
      { kind: "para", text: "three" },
    ]);
  });

  it("keeps each line break of a paragraph when asked, as typed", () => {
    expect(parseBlocks("Hi\nthree things:\nmilk\n\nthanks", { breaks: true })).toEqual([
      { kind: "para", text: "Hi\nthree things:\nmilk" },
      { kind: "para", text: "thanks" },
    ]);
  });

  it("breaks a wall of text every two sentences when asked", () => {
    const text = "First one. Second one! Third one? Fourth.";
    expect(parseBlocks(text, { split: true }).map((b) => (b.kind === "para" ? b.text : ""))).toEqual([
      "First one. Second one!",
      "Third one? Fourth.",
    ]);
    expect(parseBlocks(text)).toHaveLength(1);
  });

  it("reads lists with their markers and depth", () => {
    expect(parseBlocks("- a\n  - b\n2. c")).toEqual([
      { kind: "item", marker: "•", depth: 0, text: "a" },
      { kind: "item", marker: "•", depth: 1, text: "b" },
      { kind: "item", marker: "2.", depth: 0, text: "c" },
    ]);
  });

  it("keeps one quote per run of > lines, a bare > as a blank line inside it", () => {
    expect(parseBlocks("Two drafts:\n\n> Hey Sam,\n>\n> ready.\n\nOr shorter")).toEqual([
      { kind: "para", text: "Two drafts:" },
      { kind: "quote", text: "Hey Sam,\n\nready." },
      { kind: "para", text: "Or shorter" },
    ]);
  });

  it("takes fenced code as it is, an unclosed fence too", () => {
    expect(parseBlocks("```ts\nconst a = 1;\n  b()\n```\nafter")).toEqual([
      { kind: "code", lang: "ts", text: "const a = 1;\n  b()" },
      { kind: "para", text: "after" },
    ]);
    expect(parseBlocks("```\nstill coming")).toEqual([{ kind: "code", lang: "", text: "still coming" }]);
  });

  it("reads tables without their divider row", () => {
    expect(parseBlocks("| | **A** | B |\n|---|:--:|---|\n| x | 1 | 2 \\| 3 |")).toEqual([
      {
        kind: "table",
        rows: [
          ["", "**A**", "B"],
          ["x", "1", "2 | 3"],
        ],
      },
    ]);
  });

  it("reads headings, rules and pictures", () => {
    expect(parseBlocks("## Plan\n---\n![chart](/uploads/a.png)")).toEqual([
      { kind: "heading", level: 2, text: "Plan" },
      { kind: "rule" },
      { kind: "image", alt: "chart", url: "/uploads/a.png" },
    ]);
  });
});

describe("tableCells", () => {
  it("is null for a line that isn't a row and empty for the divider", () => {
    expect(tableCells("plain")).toBeNull();
    expect(tableCells("|---|---|")).toEqual([]);
    expect(tableCells("| a<br>b | c |")).toEqual(["a\nb", "c"]);
  });
});

describe("parseInline", () => {
  it("makes an @mention a chip with chat refs on, never an address or one in code", () => {
    expect(parseInline("ask @Client-Desk now", { taskRefs: true })).toEqual([
      { text: "ask " },
      { text: "@Client-Desk", mention: true },
      { text: " now" },
    ]);
    expect(parseInline("ask @Product Designer and @Theo now", { taskRefs: true, mentionNames: ["Product Designer", "Theo"] })).toEqual([
      { text: "ask " },
      { text: "@Product Designer", mention: true },
      { text: " and " },
      { text: "@Theo", mention: true },
      { text: " now" },
    ]);
    expect(parseInline("ask @Product-Designer", { taskRefs: true, mentionNames: ["Product Designer"] })).toEqual([
      { text: "ask " },
      { text: "@Product-Designer", mention: true },
    ]);
    expect(parseInline("مرحبا \u2068@Product\u00A0Designer\u2069 تمام", { taskRefs: true, mentionNames: ["Product Designer"] })).toEqual([
      { text: "مرحبا " },
      { text: "\u2068@Product\u00A0Designer\u2069", mention: true },
      { text: " تمام" },
    ]);
    expect(parseInline("mail dana@example.com", { taskRefs: true })).toEqual([{ text: "mail dana@example.com" }]);
    expect(parseInline("`@scribe`", { taskRefs: true })).toEqual([{ text: "@scribe", code: true }]);
    expect(parseInline("``@Product Designer``", { taskRefs: true, mentionNames: ["Product Designer"] })).toEqual([
      { text: "@Product Designer", code: true },
    ]);
    expect(parseInline("ask @Product Designers and @unknown", { taskRefs: true, mentionNames: ["Product Designer"] })).toEqual([
      { text: "ask @Product Designers and @unknown" },
    ]);
    expect(parseInline("ask @scribe")).toEqual([{ text: "ask @scribe" }]);
  });

  it("styles bold, italics and code", () => {
    expect(parseInline("a **b** _c_ *d* `e*f`")).toEqual([
      { text: "a " },
      { text: "b", bold: true },
      { text: " " },
      { text: "c", italic: true },
      { text: " " },
      { text: "d", italic: true },
      { text: " " },
      { text: "e*f", code: true },
    ]);
  });

  it("leaves marks inside words and lone stars alone", () => {
    expect(plainText("snake_case_name and 2 * 3 * 4")).toBe("snake_case_name and 2 * 3 * 4");
    expect(parseInline("snake_case_name")).toEqual([{ text: "snake_case_name" }]);
  });

  it("reads links and bare addresses, without the sentence's punctuation", () => {
    expect(parseInline("See [the runbook](https://example.com/run) and https://github.com/x/pull/391.")).toEqual([
      { text: "See " },
      { text: "the runbook", link: "https://example.com/run" },
      { text: " and " },
      { text: "https://github.com/x/pull/391", link: "https://github.com/x/pull/391" },
      { text: "." },
    ]);
    expect(parseInline("(https://en.wikipedia.org/wiki/OpenSecond_(name))")).toEqual([
      { text: "(" },
      { text: "https://en.wikipedia.org/wiki/OpenSecond_(name)", link: "https://en.wikipedia.org/wiki/OpenSecond_(name)" },
      { text: ")" },
    ]);
  });

  it("links task numbers only when asked, and never inside code, links or paths", () => {
    expect(parseInline(`Done on ${taskKey(3744)}.`, { taskRefs: true })).toEqual([
      { text: "Done on " },
      { text: taskKey(3744), link: "opensecond://task/3744" },
      { text: "." },
    ]);
    expect(parseInline(taskKey(12), {})).toEqual([{ text: taskKey(12) }]);
    const kept = parseInline(`\`${taskKey(1)}\` feat/${taskKey(2)} [${taskKey(3)}](https://x.y) ${taskKey(4)}x`, { taskRefs: true });
    expect(kept.filter((s) => s.link?.startsWith("opensecond://"))).toEqual([]);
  });

  it("links the server's keys and older keys whatever this build's own prefix", () => {
    const contract = `${"T-"}42`;
    const older = `${"OT-"}12`;
    expect(parseInline(`Started a check (${contract}). Then ${older}, and **${contract}**.`, { taskRefs: true })).toEqual([
      { text: "Started a check (" },
      { text: contract, link: "opensecond://task/42" },
      { text: "). Then " },
      { text: older, link: "opensecond://task/12" },
      { text: ", and " },
      { text: contract, bold: true, link: "opensecond://task/42" },
      { text: "." },
    ]);
  });

  it("leaves what only looks like a task key alone", () => {
    const links = (text: string) => parseInline(text, { taskRefs: true }).filter((s) => s.link !== undefined);
    expect(links(`N${"OT-"}11 ${"T-"}0 ${"T-"}012 ${"T-"}5x x${"T-"}6 a-${"T-"}7`)).toEqual([]);
    expect(links(`https://example.com/${"T-"}8 \`${"T-"}9\``)).toEqual([
      { text: `https://example.com/${"T-"}8`, link: `https://example.com/${"T-"}8` },
    ]);
    const fenced = parseBlocks(`\`\`\`\n${"T-"}10\n\`\`\``);
    expect(fenced).toEqual([{ kind: "code", lang: "", text: `${"T-"}10` }]);
  });

  it("styles nest: a link in bold", () => {
    expect(parseInline("**see [it](https://a.b)**")).toEqual([
      { text: "see ", bold: true },
      { text: "it", bold: true, link: "https://a.b" },
    ]);
  });
});

describe("helpers", () => {
  it("knows right-to-left text by its first letter", () => {
    expect(isRightToLeft("12 مرحبا")).toBe(true);
    expect(isRightToLeft("Hello مرحبا")).toBe(false);
  });

  it("copies a message for WhatsApp", () => {
    expect(copyText("## Plan\n**Bold** and [the doc](https://d.x) and [https://a.b](https://a.b)")).toBe(
      "Plan\n*Bold* and the doc (https://d.x) and https://a.b",
    );
  });
});

describe("LaTeX math parsing and guards", () => {
  it("parses single-line and multi-line display math blocks and ignores unclosed streaming blocks", () => {
    const formula = String.raw`R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}`;
    expect(parseBlocks(`$$${formula}$$`)).toEqual([{ kind: "math", text: formula }]);
    expect(parseBlocks(`Before\n$$\n${formula}\n$$\nAfter`)).toEqual([
      { kind: "para", text: "Before" },
      { kind: "math", text: formula },
      { kind: "para", text: "After" },
    ]);
    expect(parseBlocks(`\\[\n${formula}\n\\]`)).toEqual([{ kind: "math", text: formula }]);
    expect(parseBlocks(`$$${formula}`)).toEqual([{ kind: "para", text: `$$${formula}` }]);
    expect(parseBlocks(`\\[\n${formula}`)).toEqual([{ kind: "para", text: `\\[ ${formula}` }]);
  });

  it("parses inline math delimiters and avoids breaking code blocks or inline code", () => {
    expect(parseInline(String.raw`Ratio is $\frac{19}{81}$ and \(x_1 * y_2\).`)).toEqual([
      { text: "Ratio is " },
      { text: String.raw`\frac{19}{81}`, math: true },
      { text: " and " },
      { text: "x_1 * y_2", math: true },
      { text: "." },
    ]);
    expect(plainText(String.raw`Ratio is $\frac{19}{81}$`)).toBe("Ratio is ¹⁹⁄₈₁");
    expect(parseInline("`$\\frac{19}{81}$`")).toEqual([{ text: String.raw`$\frac{19}{81}$`, code: true }]);
    expect(parseBlocks("```\n$$x^2$$\n```")).toEqual([{ kind: "code", lang: "", text: "$$x^2$$" }]);
  });

  it("protects currency amounts and leaves task-ref patterns inside math untouched", () => {
    for (const currency of ["$50", "$200 and $50 off", "$8k-$10k", "US$50 and CA$20", "$50 + $100 = $150", "Cost is $50; run `$HOME`"]) {
      expect(
        parseInline(currency).some((s) => s.math),
        currency,
      ).toBe(false);
    }

    expect(parseInline(String.raw`The budget is $50 and the ratio is $\frac{19}{81}$.`)).toEqual([
      { text: "The budget is $50 and the ratio is " },
      { text: String.raw`\frac{19}{81}`, math: true },
      { text: "." },
    ]);

    const taskSpans = parseInline(`Inside math $${taskKey(42)}$; outside ${taskKey(42)}`, { taskRefs: true });
    expect(taskSpans.filter((s) => s.link !== undefined)).toHaveLength(1);
    expect(taskSpans.some((s) => s.math && s.text === taskKey(42))).toBe(true);
  });

  it("does not split sentences on periods inside inline math spans", () => {
    const blocks = parseBlocks(String.raw`Let $x = 1. A$ hold. Second sentence. Third sentence.`, { split: true });
    expect(blocks).toEqual([
      { kind: "para", text: String.raw`Let $x = 1. A$ hold. Second sentence.` },
      { kind: "para", text: "Third sentence." },
    ]);
  });
});

describe("bounded LRU markdown AST cache", () => {
  it("returns cached block and inline AST references, isolates options, and invalidates on text edit", () => {
    clearMarkdownCache();
    const key = buildMarkdownCacheKey(42, "2026-12-24T12:00:00Z");
    expect(key).toBe("42:2026-12-24T12:00:00Z");
    expect(buildMarkdownCacheKey(undefined, "2026-12-24T12:00:00Z")).toBeUndefined();

    const first = getCachedBlocks("First. Second. Third.", key, { split: true });
    const second = getCachedBlocks("First. Second. Third.", key, { split: true });
    expect(second).toBe(first);

    const unsplit = getCachedBlocks("First. Second. Third.", key, { split: false });
    expect(unsplit).not.toBe(first);
    expect(unsplit).toHaveLength(1);

    const edited = getCachedBlocks("Updated text.", key, { split: true });
    expect(edited).not.toBe(first);
    expect(edited).toEqual([{ kind: "para", text: "Updated text." }]);

    const inlinePlain = getCachedInline("ask @coder", key, { taskRefs: false });
    const inlinePlainRepeat = getCachedInline("ask @coder", key, { taskRefs: false });
    const inlineRefs = getCachedInline("ask @coder", key, { taskRefs: true });
    expect(inlinePlainRepeat).toBe(inlinePlain);
    expect(inlineRefs).not.toBe(inlinePlain);

    const stats = getMarkdownCacheStats();
    expect(stats.blockHits).toBe(1);
    expect(stats.inlineHits).toBe(1);
    clearMarkdownCache();
  });

  it("evicts the least-recently-used entry and promotes accessed entries in O(1)", () => {
    let blockParses = 0;
    const cache = createMarkdownCache({
      maxEntries: 3,
      parseBlocksFn: (text, options) => {
        blockParses += 1;
        return parseBlocks(text, options);
      },
    });

    const a = cache.getCachedBlocks("alpha", "1");
    cache.getCachedBlocks("beta", "2");
    cache.getCachedBlocks("gamma", "3");
    // Access "1" so "2" becomes the least recently used entry.
    expect(cache.getCachedBlocks("alpha", "1")).toBe(a);
    // Insert "4", which must evict "2" and retain "1", "3", "4".
    cache.getCachedBlocks("delta", "4");

    expect(cache.stats().blockSize).toBe(3);
    expect(blockParses).toBe(4);
    expect(cache.getCachedBlocks("alpha", "1")).toBe(a);
    expect(blockParses).toBe(4);
    cache.getCachedBlocks("beta", "2");
    expect(blockParses).toBe(5);
  });

  it("caps default cache memory at MARKDOWN_CACHE_MAX_ENTRIES and hashes long content keys safely", () => {
    clearMarkdownCache();
    expect(MARKDOWN_CACHE_MAX_ENTRIES).toBe(500);
    for (let i = 0; i < 600; i += 1) {
      getCachedBlocks(`Message ${i} body`, String(i));
      getCachedInline(`Inline ${i} span`, String(i));
    }
    const stats = getMarkdownCacheStats();
    expect(stats.blockSize).toBe(MARKDOWN_CACHE_MAX_ENTRIES);
    expect(stats.inlineSize).toBe(MARKDOWN_CACHE_MAX_ENTRIES);

    const prefix = "a".repeat(200);
    const suffix = "b".repeat(200);
    const longOne = `${prefix}-one-${suffix}`;
    const longTwo = `${prefix}-two-${suffix}`;
    const b1 = getCachedBlocks(longOne);
    const b1Again = getCachedBlocks(longOne);
    const b2 = getCachedBlocks(longTwo);
    expect(b1Again).toBe(b1);
    expect(b2).not.toBe(b1);
    clearMarkdownCache();
  });
});
